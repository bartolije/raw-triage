//! Application de tri rapide de fichiers RAW.
//!
//! Le principe : ne jamais dématricer. Les boîtiers écrivent déjà dans le RAW
//! des JPEG développés (vignette, aperçu écran, et pleine résolution sur les
//! modèles récents). On les sert tels quels au WebView, qui les décode en
//! natif. Afficher une photo revient donc à lire quelques mégaoctets, pas à
//! reconstruire 24 millions de pixels.

mod afpoint;
mod blocs;
mod conteneur;
#[cfg(test)]
mod echantillons;
mod extract;
mod import;
mod maj;
mod metadata;
mod session;

use session::{en_cache, Session, Verdict};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::http::{Response, StatusCode};
use tauri::{Emitter, Manager, State};

#[derive(Default)]
struct AppState {
    session: Mutex<Session>,
    /// Numéro du dossier ouvert, renouvelé à chaque ouverture.
    ///
    /// Les URL d'images le portent : sans lui, le moteur de rendu resservirait
    /// depuis son cache l'image d'un dossier précédent pour le même rang — on
    /// jugerait alors une photo qui n'est pas celle qu'on écarte.
    epoch: AtomicU64,
}

/// Prend le verrou de la session, y compris après un incident.
///
/// Un panic survenu sous ce verrou l'empoisonnerait, et chaque tentative
/// suivante paniquerait à son tour : plus une image servie, plus un verdict
/// enregistré, sans le moindre message. L'état protégé n'est qu'une liste de
/// champs affectés un par un, jamais un invariant reconstruit en plusieurs
/// temps : le reprendre après incident est sans danger.
fn verrouiller(session: &Mutex<Session>) -> std::sync::MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(|empoisonne| empoisonne.into_inner())
}

#[derive(serde::Serialize)]
struct Opened {
    root: String,
    /// Nom du dossier, pour l'afficher sans encombrer.
    folder: String,
    epoch: u64,
    photos: Vec<session::Photo>,
    progress: session::Progress,
}

/// Recense les RAW d'un dossier et démarre une session de tri.
#[tauri::command]
fn open_folder(state: State<'_, AppState>, path: String) -> Result<Opened, String> {
    let root = PathBuf::from(&path);
    let opened = Session::open(&root).map_err(|e| format!("Dossier illisible : {e}"))?;

    let response = Opened {
        root: opened.root().display().to_string(),
        folder: opened
            .root()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| opened.root().display().to_string()),
        epoch: state.epoch.fetch_add(1, Ordering::Relaxed) + 1,
        photos: opened.photos(),
        progress: opened.progress(),
    };
    *verrouiller(&state.session) = opened;
    Ok(response)
}

/// Enregistre un verdict.
///
/// Garder et retenir laissent la photo en place ; seul un rejet la déplace.
#[tauri::command]
fn decide(
    state: State<'_, AppState>,
    index: usize,
    verdict: Verdict,
) -> Result<session::Progress, String> {
    let mut session = verrouiller(&state.session);
    session
        .decide(index, verdict)
        .map_err(|e| format!("Déplacement impossible : {e}"))?;
    Ok(session.progress())
}

#[derive(serde::Serialize)]
struct Grouped {
    /// Rangs des photos rassemblées.
    moved: Vec<usize>,
    progress: session::Progress,
}

/// Rassemble les photos retenues pour publication dans leur sous-dossier.
#[tauri::command]
fn group_selection(state: State<'_, AppState>) -> Result<Grouped, String> {
    let mut session = verrouiller(&state.session);
    let moved = session
        .group_selection()
        .map_err(|e| format!("Regroupement impossible : {e}"))?;
    Ok(Grouped {
        moved,
        progress: session.progress(),
    })
}

#[derive(serde::Serialize)]
struct Undone {
    index: Option<usize>,
    /// Verdict rétabli sur cette photo.
    verdict: Option<session::Verdict>,
    progress: session::Progress,
}

#[derive(serde::Serialize)]
struct KeptOnly {
    /// Rangs des photos écartées, pour que l'interface les marque sans relire
    /// la liste entière.
    rejected: Vec<usize>,
    progress: session::Progress,
}

/// Retient une photo et écarte le reste de sa rafale.
#[tauri::command]
fn keep_only(state: State<'_, AppState>, index: usize) -> Result<KeptOnly, String> {
    let mut session = verrouiller(&state.session);
    let rejected = session
        .keep_only(index)
        .map_err(|e| format!("Déplacement impossible : {e}"))?;
    Ok(KeptOnly {
        rejected,
        progress: session.progress(),
    })
}

/// Défait le dernier verdict et indique la photo à réafficher.
///
/// Seule la photo touchée est décrite : relire la liste entière ferait, sur
/// plusieurs milliers d'images, un travail hors de proportion avec l'annulation
/// d'un seul geste.
#[tauri::command]
fn undo(state: State<'_, AppState>) -> Undone {
    let mut session = verrouiller(&state.session);
    let undone = session.undo();
    Undone {
        index: undone.map(|(index, _)| index),
        verdict: undone.map(|(_, verdict)| verdict),
        progress: session.progress(),
    }
}

/// Chemin complet d'une photo, pour la révéler dans le Finder.
#[tauri::command]
fn photo_path(state: State<'_, AppState>, index: usize) -> Option<String> {
    let session = verrouiller(&state.session);
    session.path_at(index).map(|p| p.display().to_string())
}

/// Projette une photo en mémoire et lui applique `read`.
///
/// La projection ne charge que les pages consultées, ce qui évite de lire des
/// dizaines de mégaoctets pour n'en exploiter que quelques-uns.
///
/// Sûreté : une modification du fichier par un autre programme pendant la
/// lecture invaliderait la projection. Le tri opère sur des fichiers que
/// l'utilisateur vient de copier et que lui seul manipule.
fn with_mapped<T>(path: &std::path::Path, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
    let file = std::fs::File::open(path).ok()?;
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some(read(&map))
}

/// Zones autofocus relevées par le boîtier sur cette photo.
///
/// Renvoie une liste vide quand le fichier n'en contient pas : l'interface se
/// contente alors de ne rien afficher.
#[tauri::command]
fn af_points(state: State<'_, AppState>, index: usize) -> Vec<afpoint::AfPoint> {
    let Some(photo) = ({
        let session = verrouiller(&state.session);
        session.handle(index)
    }) else {
        return Vec::new();
    };
    // Le verrou est relâché : la lecture du fichier ne retient plus les
    // verdicts, et le résultat sert aux affichages suivants de la même photo.
    en_cache(&photo.cache.af_points, || {
        with_mapped(&photo.path, |data| afpoint::af_points(data))
    })
    .cloned()
    .unwrap_or_default()
}

/// Les cartes mémoire actuellement montées.
#[tauri::command]
fn cards() -> Vec<import::Carte> {
    import::cartes_disponibles()
}

/// Copie une carte vers un dossier daté, en annonçant son avancement.
///
/// La commande rend la main aussitôt et le travail se poursuit à côté : une
/// copie de plusieurs minutes ne peut pas retenir l'interface, qui doit
/// justement en afficher la progression. Rien n'entre ici en concurrence avec
/// le tri en cours — la copie n'écrit que dans un dossier neuf.
#[tauri::command]
fn import_card(app: tauri::AppHandle, source: String, destination: String) {
    std::thread::spawn(move || {
        let bilan = import::importer(
            std::path::Path::new(&source),
            std::path::Path::new(&destination),
            |avancement| {
                let _ = app.emit("import:avancement", avancement);
            },
        );
        match bilan {
            Ok(import) => {
                let _ = app.emit("import:termine", import);
            }
            Err(erreur) => {
                let _ = app.emit("import:erreur", format!("Importation impossible : {erreur}"));
            }
        }
    });
}

/// Cherche une version plus récente, sans jamais retenir l'interface.
///
/// Le résultat arrive par l'événement `maj:disponible` — ou n'arrive pas :
/// hors connexion, la vérification s'éteint en silence.
#[tauri::command]
fn check_update(app: tauri::AppHandle) {
    maj::verifier(app);
}

/// Télécharge le DMG d'une version dans le dossier Téléchargements.
#[tauri::command]
fn download_update(app: tauri::AppHandle, version: String) {
    maj::telecharger(app, version);
}

/// Dossier indiqué au lancement, s'il y en a un.
///
/// Permet d'ouvrir un tri sans passer par le sélecteur : glisser un dossier sur
/// l'icône de l'application, ou l'appeler depuis le terminal.
#[tauri::command]
fn initial_folder() -> Option<String> {
    std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with('-'))
        .or_else(|| std::env::var("RAW_TRIAGE_FOLDER").ok())
        .filter(|path| PathBuf::from(path).is_dir())
}

/// Niveau de détail demandé par l'interface.
enum Level {
    /// Le plus grand aperçu disponible : ce qu'il faut pour juger la netteté.
    Full,
    /// Un aperçu léger, affiché immédiatement en attendant le précédent.
    Screen,
}

impl Level {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "full" => Some(Level::Full),
            "screen" => Some(Level::Screen),
            _ => None,
        }
    }

    /// Choisit un aperçu dans la liste, triée du plus grand au plus petit.
    fn pick(&self, previews: &[extract::PreviewRef]) -> Option<extract::PreviewRef> {
        match self {
            Level::Full => previews.first().copied(),
            // Le plus grand aperçu qui reste léger à décoder ; à défaut, la
            // pleine résolution, qu'on affichera un peu plus tard.
            Level::Screen => previews
                .iter()
                .find(|p| p.width <= 2048)
                .or_else(|| previews.first())
                .copied(),
        }
    }
}

fn error(status: StatusCode, message: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Access-Control-Allow-Origin", "*")
        .body(message.as_bytes().to_vec())
        .unwrap()
}

/// Sert un aperçu à partir de l'URL `raw://localhost/<epoch>/<niveau>/<index>`.
fn serve(app: &tauri::AppHandle, uri_path: &str) -> Response<Vec<u8>> {
    let mut parts = uri_path.trim_start_matches('/').split('/');
    let Some(epoch) = parts.next().and_then(|e| e.parse::<u64>().ok()) else {
        return error(StatusCode::BAD_REQUEST, "session invalide");
    };
    let Some(level) = parts.next().and_then(Level::parse) else {
        return error(StatusCode::BAD_REQUEST, "niveau inconnu");
    };
    let Some(index) = parts.next().and_then(|i| i.parse::<usize>().ok()) else {
        return error(StatusCode::BAD_REQUEST, "index invalide");
    };

    // Une requête émise pour un dossier précédent ne doit rien renvoyer :
    // son rang ne désigne plus la même photo.
    if epoch != app.state::<AppState>().epoch.load(Ordering::Relaxed) {
        return error(StatusCode::GONE, "dossier refermé");
    }

    // Le verrou n'est tenu que le temps de relever le chemin et de partager le
    // cache : la lecture du fichier, elle, ne doit pas bloquer les verdicts.
    let photo = {
        let state = app.state::<AppState>();
        let session = verrouiller(&state.session);
        match session.handle(index) {
            Some(photo) => photo,
            None => return error(StatusCode::NOT_FOUND, "photo inconnue"),
        }
    };

    // L'aperçu est copié pendant que le fichier est projeté : la réponse doit
    // posséder ses octets.
    let found = with_mapped(&photo.path, |data| {
        // Le repérage des aperçus ne dépend pas du niveau demandé : il sert
        // aussi bien à l'aperçu léger qu'à la pleine résolution, et les deux
        // sont demandés pour chaque photo.
        let previews = en_cache(&photo.cache.previews, || Some(extract::previews(data)))?;
        level
            .pick(previews)
            .and_then(|chosen| chosen.slice(data).map(|bytes| (chosen, bytes.to_vec())))
    });

    let Some(picked) = found else {
        return error(StatusCode::NOT_FOUND, "fichier illisible");
    };
    let Some((chosen, bytes)) = picked else {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "aucun aperçu dans ce RAW");
    };

    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "image/jpeg")
        // L'interface réaffiche souvent les mêmes images en naviguant d'avant
        // en arrière : laisser le WebView les garder évite de relire le disque.
        .header("Cache-Control", "private, max-age=600")
        // Autorise la relecture des pixels depuis un canvas — la détection des
        // hautes lumières brûlées en dépend : sans cet en-tête, une image
        // chargée en mode CORS « souille » le canvas et getImageData refuse.
        .header("Access-Control-Allow-Origin", "*")
        .header("X-Preview-Width", chosen.width.to_string())
        .header("X-Preview-Height", chosen.height.to_string())
        .body(bytes)
        .unwrap()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            open_folder,
            decide,
            keep_only,
            group_selection,
            undo,
            photo_path,
            initial_folder,
            af_points,
            cards,
            import_card,
            check_update,
            download_update
        ])
        .register_asynchronous_uri_scheme_protocol("raw", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_owned();
            // Servir depuis un thread dédié : une lecture disque lente ne doit
            // jamais figer l'interface.
            std::thread::spawn(move || {
                responder.respond(serve(&app, &path));
            });
        })
        .run(tauri::generate_context!())
        .expect("démarrage de l'application");
}
