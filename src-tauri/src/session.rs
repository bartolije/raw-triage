//! État d'une session de tri et application des verdicts.
//!
//! Le tri est volontairement non destructif : garder une photo ne la touche
//! pas, la rejeter la déplace dans un sous-dossier. Sur un même volume c'est
//! un simple renommage — instantané quelle que soit la taille du RAW, et
//! réversible tant que le dossier n'a pas été vidé.

use crate::afpoint::AfPoint;
use crate::extract::PreviewRef;
use crate::metadata::Metadata;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Nombre de lecteurs lancés de front au recensement.
///
/// Un lecteur attend le disque, il ne calcule pas : la borne utile est le
/// nombre de requêtes qu'on laisse en vol, non le nombre de cœurs. Le plafond
/// évite seulement de noyer un lecteur de carte mémoire.
const MAX_LECTEURS: usize = 16;

/// Écart au-delà duquel deux prises n'appartiennent plus à la même rafale,
/// en centièmes de seconde.
///
/// Mesuré sur des séries réelles : au sein d'une rafale les écarts ne dépassent
/// pas un tiers de seconde, tandis que deux rafales sont séparées d'au moins
/// une seconde et huit dixièmes. Une seconde laisse donc trois fois la marge
/// d'un côté sans risquer de fondre deux séries de l'autre. À cadence élevée
/// les écarts internes tombent vers deux centièmes, ce qui élargit encore
/// l'intervalle.
const SEUIL_RAFALE: i64 = 100;

/// Sous-dossier où atterrissent les photos écartées.
pub const REJECT_DIR: &str = "_rejet";

/// Sous-dossier où les photos retenues pour publication sont rassemblées.
///
/// Elles n'y vont qu'à la demande, une fois le tri fini : pendant le tri, une
/// sélection ne bouge pas plus qu'une photo gardée.
pub const SELECTION_DIR: &str = "_selection";

/// Journal des verdicts, qui permet de reprendre un tri interrompu.
///
/// Une ligne par décision, ajoutée à la fin. Réécrire l'état complet à chaque
/// touche coûterait un temps proportionnel au nombre de photos, sur un geste
/// répété des milliers de fois par session. Le fichier est condensé une seule
/// fois, à l'ouverture du dossier.
const JOURNAL_FILE: &str = ".raw-triage.jsonl";

/// Extensions reconnues comme fichiers RAW.
const RAW_EXTENSIONS: &[&str] = &[
    "cr3", "cr2", "crw", "arw", "sr2", "srf", "nef", "nrw", "dng", "raf", "orf", "rw2", "pef",
    "srw", "raw", "3fr", "iiq", "mos", "mrw", "x3f",
];

/// Fichiers qui accompagnent un RAW et doivent suivre ses déplacements : sans
/// ça, un rejet laisserait derrière lui un `.dop` de DxO ou un JPEG jumeau
/// orphelin.
const COMPANION_EXTENSIONS: &[&str] = &["xmp", "jpg", "jpeg", "dop", "pp3", "arp", "aae", "thm"];

/// En deçà de cette taille, un fichier ne peut pas être une photo.
///
/// Deux nuisibles passent par là. Les volumes exFAT — le format des cartes
/// mémoire — reçoivent de macOS une souche `._NOM.CR3` de quelques dizaines
/// d'octets par fichier, qui serait recensée comme une photo à part entière.
/// Et un fichier encore en cours de copie apparaît tronqué : le trier
/// reviendrait à juger une image incomplète.
const TAILLE_MINIMALE: u64 = 64 * 1024;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Pas encore jugée.
    #[default]
    Pending,
    Keep,
    /// Retenue pour publication.
    ///
    /// Une sélection est gardée — c'est un choix parmi les gardées, pas un
    /// verdict concurrent. Elle reste sur place jusqu'au regroupement final.
    Pick,
    Reject,
}

/// Place d'une photo dans sa rafale.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Burst {
    /// Numéro du groupe, qui permet de reconnaître deux images d'une même
    /// salve sans comparer leurs instants.
    pub id: usize,
    /// Rang dans le groupe, à partir de un.
    pub rank: usize,
    /// Nombre d'images du groupe. Vaut un pour une photo isolée.
    pub size: usize,
}

/// Une photo telle que l'interface la voit.
#[derive(Serialize, Clone)]
pub struct Photo {
    pub name: String,
    pub verdict: Verdict,
    pub burst: Burst,
    /// Ce que le boîtier a consigné : instant, exposition, objectif.
    ///
    /// La fiche voyage avec la liste plutôt que d'être redemandée photo par
    /// photo. Elle est déjà en mémoire, lue au recensement, et quelques
    /// centaines d'octets par image restent négligeables là où la moindre
    /// attente au changement d'image se verrait.
    pub shot: Metadata,
}

/// Ce qu'une photo a déjà livré, et qu'on ne relira pas.
///
/// Une case par information : parcourir un dossier sans jamais agrandir ne
/// paie pas la lecture du collimateur. Rien ici ne contient de pixels —
/// seulement des positions et des nombres, quelques centaines d'octets par
/// photo.
#[derive(Default)]
pub struct PhotoCache {
    pub previews: OnceLock<Vec<PreviewRef>>,
    pub af_points: OnceLock<Vec<AfPoint>>,
}

/// De quoi lire une photo une fois le verrou de la session relâché.
pub struct PhotoHandle {
    pub path: PathBuf,
    pub cache: Arc<PhotoCache>,
}

/// Remplit une case du cache, sans y graver un échec.
///
/// Un fichier qu'un verdict vient de déplacer, ou qu'une copie depuis la carte
/// n'a pas fini d'écrire, doit rester relisible : y inscrire une liste vide le
/// condamnerait pour toute la session, alors qu'une nouvelle tentative ne coûte
/// que quelques microsecondes sur des pages déjà projetées.
pub fn en_cache<T>(case: &OnceLock<T>, lire: impl FnOnce() -> Option<T>) -> Option<&T> {
    if let Some(valeur) = case.get() {
        return Some(valeur);
    }
    let _ = case.set(lire()?);
    case.get()
}

/// Une photo et l'emplacement de son fichier.
struct Entry {
    name: String,
    path: PathBuf,
    /// Taille du fichier, relevée au recensement. Elle distingue deux photos
    /// de même nom venues de cartes différentes.
    bytes: u64,
    verdict: Verdict,
    /// Lue une seule fois, au recensement.
    meta: Metadata,
    /// Partagé avec le fil qui sert les images.
    cache: Arc<PhotoCache>,
    /// Renseignée après le classement, quand les voisines sont connues.
    burst: Burst,
}

/// Un déplacement effectué, conservé pour pouvoir revenir en arrière.
struct Applied {
    /// Geste auquel ce déplacement appartient.
    ///
    /// Écarter le reste d'une rafale touche des dizaines de fichiers d'un seul
    /// mouvement : les annuler un par un serait absurde, et l'annulation défait
    /// donc tout ce qui porte le même numéro.
    geste: u64,
    index: usize,
    previous: Verdict,
    /// Couples (destination, origine) à rejouer en sens inverse.
    moves: Vec<(PathBuf, PathBuf)>,
}

#[derive(Serialize)]
pub struct Progress {
    pub total: usize,
    pub kept: usize,
    pub picked: usize,
    pub rejected: usize,
    pub pending: usize,
}

/// Une ligne du journal.
#[derive(Serialize, Deserialize)]
struct Decision {
    name: String,
    verdict: Verdict,
    /// Taille du fichier jugé.
    ///
    /// Les compteurs des boîtiers rebouclent : deux cartes rapportent des
    /// homonymes. Sans ce repère, le verdict de la première photo serait
    /// appliqué à la seconde, qui entrerait dans la sélection sans avoir été
    /// regardée. Absent des journaux écrits avant cette précaution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bytes: Option<u64>,
}

#[derive(Default)]
pub struct Session {
    root: PathBuf,
    entries: Vec<Entry>,
    history: Vec<Applied>,
    /// Numéro du dernier geste enregistré.
    geste: u64,
}

impl Session {
    /// Recense les RAW d'un dossier, sans descendre dans les sous-dossiers :
    /// les photos déjà écartées sont donc hors du lot à trier.
    ///
    /// Seules les métadonnées du système de fichiers sont lues, jamais le
    /// contenu — l'ouverture reste immédiate sur plusieurs milliers d'images.
    pub fn open(root: &Path) -> std::io::Result<Self> {
        let mut trouves = Vec::new();

        for item in std::fs::read_dir(root)? {
            let item = item?;
            let path = item.path();
            if !is_raw(&path) {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // Un nom commençant par un point désigne un fichier de service, à
            // commencer par les souches que macOS sème sur les volumes exFAT.
            if name.starts_with('.') {
                continue;
            }
            // Une seule interrogation du système pour le type et la taille.
            let Ok(infos) = item.metadata() else {
                continue;
            };
            if !infos.is_file() || infos.len() < TAILLE_MINIMALE {
                continue;
            }
            trouves.push((name.to_owned(), path, infos.len()));
        }

        // L'ordre des noms précède la chronologie : au sein d'un boîtier ils
        // sont séquentiels, ce qui départage proprement deux photos prises
        // dans la même fraction de seconde et range celles dont la date est
        // illisible.
        trouves.sort_by(|a, b| a.0.cmp(&b.0));

        let fiches = lire_les_fiches(&trouves);
        let mut entries: Vec<Entry> = trouves
            .into_iter()
            .zip(fiches)
            .map(|((name, path, bytes), meta)| Entry {
                name,
                path,
                bytes,
                verdict: Verdict::Pending,
                meta,
                cache: Arc::new(PhotoCache::default()),
                burst: Burst { id: 0, rank: 1, size: 1 },
            })
            .collect();

        // Puis la chronologie, en tri stable : le nom reste l'arbitre des
        // égalités. Les photos dont la date manque ferment la liste — les
        // laisser remonter en tête ferait de la première image affichée une
        // image qu'on n'a justement pas su lire.
        entries.sort_by_key(|e| (e.meta.instant.is_none(), e.meta.instant));

        grouper_en_rafales(&mut entries);

        let mut session = Session {
            root: root.to_owned(),
            entries,
            history: Vec::new(),
            geste: 0,
        };
        session.restore_verdicts();
        Ok(session)
    }

    /// Tout ce qu'il faut pour lire une photo, relevé en une prise de verrou.
    ///
    /// Le chemin est copié et le cache partagé : la lecture du fichier se fait
    /// ensuite verrou relâché. Une lecture disque lente ne peut donc pas figer
    /// les verdicts, qui attendent le même verrou.
    pub fn handle(&self, index: usize) -> Option<PhotoHandle> {
        let entry = self.entries.get(index)?;
        Some(PhotoHandle {
            path: entry.path.clone(),
            cache: Arc::clone(&entry.cache),
        })
    }

    /// Réapplique les verdicts d'une session précédente, puis condense le
    /// journal pour qu'il ne grossisse pas d'une session à l'autre.
    fn restore_verdicts(&mut self) {
        let path = self.root.join(JOURNAL_FILE);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };

        // Les lignes se rejouent dans l'ordre : pour une même photo, la
        // dernière décision est celle qui vaut. Une ligne tronquée par un arrêt
        // brutal est ignorée sans invalider les précédentes.
        let mut latest: HashMap<String, Decision> = HashMap::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(decision) = serde_json::from_str::<Decision>(line) {
                latest.insert(decision.name.clone(), decision);
            }
        }

        for entry in &mut self.entries {
            let Some(decision) = latest.get(&entry.name) else {
                continue;
            };
            // Un « rejet » mémorisé désigne un fichier déjà déplacé, donc
            // absent de ce dossier : seuls « gardé » et « retenu » ont du sens.
            if !matches!(decision.verdict, Verdict::Keep | Verdict::Pick) {
                continue;
            }
            // Une taille qui ne concorde pas trahit un homonyme venu d'une
            // autre carte : la photo doit être jugée, pas héritée d'un verdict
            // qui ne la concerne pas.
            if decision.bytes.is_some_and(|bytes| bytes != entry.bytes) {
                continue;
            }
            entry.verdict = decision.verdict;
        }
        self.compact_journal(&latest);
    }

    /// Réécrit le journal condensé : un verdict par photo.
    ///
    /// Les lignes portant un nom absent du recensement sont reconduites telles
    /// quelles. Les écarter reviendrait à effacer le travail fait sur une photo
    /// que ce recensement-ci n'a pas su lire — disque qui bafouille, copie en
    /// cours — alors qu'elle réapparaîtra à la prochaine ouverture.
    fn compact_journal(&self, connues: &HashMap<String, Decision>) {
        let mut lines = String::new();
        let mut ajouter = |decision: &Decision| {
            if let Ok(line) = serde_json::to_string(decision) {
                lines.push_str(&line);
                lines.push('\n');
            }
        };

        for entry in self.entries.iter().filter(|e| e.verdict != Verdict::Pending) {
            ajouter(&Decision {
                name: entry.name.clone(),
                verdict: entry.verdict,
                bytes: Some(entry.bytes),
            });
        }
        for (nom, decision) in connues {
            if !self.entries.iter().any(|e| &e.name == nom) {
                ajouter(decision);
            }
        }

        let _ = std::fs::write(self.root.join(JOURNAL_FILE), lines);
    }

    /// Ajoute une décision à la fin du journal.
    ///
    /// Un échec d'écriture ne doit pas interrompre le tri : seule la reprise de
    /// session en souffrirait.
    fn record(&self, name: &str, verdict: Verdict, bytes: u64) {
        use std::io::Write;
        let Ok(line) = serde_json::to_string(&Decision {
            name: name.to_owned(),
            verdict,
            bytes: Some(bytes),
        }) else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join(JOURNAL_FILE))
        {
            let _ = writeln!(file, "{line}");
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn photos(&self) -> Vec<Photo> {
        self.entries
            .iter()
            .map(|e| Photo {
                name: e.name.clone(),
                verdict: e.verdict,
                burst: e.burst,
                shot: e.meta.clone(),
            })
            .collect()
    }

    pub fn path_at(&self, index: usize) -> Option<&Path> {
        self.entries.get(index).map(|e| e.path.as_path())
    }

    pub fn progress(&self) -> Progress {
        let kept = self.count(Verdict::Keep);
        let picked = self.count(Verdict::Pick);
        let rejected = self.count(Verdict::Reject);
        Progress {
            total: self.entries.len(),
            kept,
            picked,
            rejected,
            pending: self.entries.len() - kept - picked - rejected,
        }
    }

    /// Rassemble les photos retenues pour publication dans leur sous-dossier.
    ///
    /// Renvoie leurs rangs. Comme pour un rejet, les fichiers compagnons
    /// suivent, et tout se défait d'une seule annulation.
    pub fn group_selection(&mut self) -> std::io::Result<Vec<usize>> {
        let choisies: Vec<usize> = (0..self.entries.len())
            .filter(|&i| self.entries[i].verdict == Verdict::Pick)
            .collect();
        if choisies.is_empty() {
            return Ok(Vec::new());
        }

        let cible = self.root.join(SELECTION_DIR);
        std::fs::create_dir_all(&cible)?;

        let geste = self.prochain_geste();
        let mut rassemblees = Vec::new();
        for index in choisies {
            let moves = self.relocate(index, &cible)?;
            self.history.push(Applied {
                geste,
                index,
                // Le verdict ne change pas : seule la place du fichier bouge.
                previous: Verdict::Pick,
                moves,
            });
            rassemblees.push(index);
        }
        Ok(rassemblees)
    }

    fn count(&self, verdict: Verdict) -> usize {
        self.entries.iter().filter(|e| e.verdict == verdict).count()
    }

    /// Enregistre un verdict et applique son effet sur le disque.
    ///
    /// Garder ne déplace rien : la photo reste où elle est, et seul le fichier
    /// d'état la note comme jugée.
    pub fn decide(&mut self, index: usize, verdict: Verdict) -> std::io::Result<()> {
        let geste = self.prochain_geste();
        self.decider_dans(geste, index, verdict)
    }

    /// Retient une photo et écarte le reste de sa rafale.
    ///
    /// Renvoie les rangs des images écartées. Tout se défait d'une seule
    /// annulation : c'est un geste, pas une suite de verdicts.
    pub fn keep_only(&mut self, index: usize) -> std::io::Result<Vec<usize>> {
        let Some(rafale) = self.entries.get(index).map(|e| e.burst.id) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "photo inconnue",
            ));
        };
        let autres: Vec<usize> = (0..self.entries.len())
            .filter(|&i| i != index && self.entries[i].burst.id == rafale)
            .collect();

        let geste = self.prochain_geste();
        // La retenue d'abord : si un déplacement échoue ensuite, la photo
        // choisie porte déjà son verdict.
        self.decider_dans(geste, index, Verdict::Keep)?;
        let mut ecartees = Vec::new();
        for i in autres {
            self.decider_dans(geste, i, Verdict::Reject)?;
            ecartees.push(i);
        }
        Ok(ecartees)
    }

    fn prochain_geste(&mut self) -> u64 {
        self.geste += 1;
        self.geste
    }

    fn decider_dans(&mut self, geste: u64, index: usize, verdict: Verdict) -> std::io::Result<()> {
        let Some(entry) = self.entries.get(index) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "photo inconnue",
            ));
        };
        let previous = entry.verdict;
        if previous == verdict {
            return Ok(());
        }

        let mut moves = Vec::new();

        // Un rejet sort la photo du dossier ; revenir à un autre verdict la
        // ramène. Les deux transitions passent par le même mécanisme.
        match (previous, verdict) {
            (_, Verdict::Reject) => {
                let target = self.root.join(REJECT_DIR);
                std::fs::create_dir_all(&target)?;
                moves = self.relocate(index, &target)?;
            }
            (Verdict::Reject, _) => {
                let root = self.root.clone();
                moves = self.relocate(index, &root)?;
            }
            _ => {}
        }

        self.entries[index].verdict = verdict;
        let name = self.entries[index].name.clone();
        let bytes = self.entries[index].bytes;
        self.history.push(Applied {
            geste,
            index,
            previous,
            moves,
        });
        self.record(&name, verdict, bytes);
        Ok(())
    }

    /// Défait le dernier verdict, en remettant les fichiers à leur place.
    ///
    /// Renvoie la photo concernée et le verdict rétabli : l'interface se met
    /// ainsi à jour sans relire toute la liste, ce qui serait hors de
    /// proportion avec l'annulation d'un seul geste.
    pub fn undo(&mut self) -> Option<(usize, Verdict)> {
        // Tout ce qui porte le même numéro se défait ensemble : écarter le
        // reste d'une rafale est un seul mouvement pour qui l'a fait.
        let geste = self.history.last()?.geste;
        let mut retour = None;

        while self.history.last().is_some_and(|a| a.geste == geste) {
            let Some(last) = self.history.pop() else {
                break;
            };

            for (from, to) in last.moves.iter().rev() {
                // Le renommage inverse peut échouer si le fichier a bougé entre
                // temps ; on remet malgré tout le verdict, l'état affiché
                // resterait sinon désynchronisé du disque.
                if let Some(parent) = to.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = move_file(from, to);
            }

            let mut touched = None;
            if let Some(entry) = self.entries.get_mut(last.index) {
                entry.verdict = last.previous;
                // Le fichier est revenu à l'emplacement d'origine du couple.
                if let Some((_, origin)) = last.moves.first() {
                    entry.path = origin.clone();
                }
                touched = Some((entry.name.clone(), entry.bytes));
            }
            if let Some((name, bytes)) = touched {
                self.record(&name, last.previous, bytes);
            }
            // Le dernier dépilé est le premier qui avait été appliqué : c'est
            // sur cette photo que l'interface doit revenir.
            retour = Some((last.index, last.previous));
        }
        retour
    }

    /// Déplace le RAW et ses fichiers compagnons vers `target`.
    ///
    /// Renvoie les couples (nouvel emplacement, ancien emplacement) dans
    /// l'ordre où ils ont été appliqués.
    fn relocate(&mut self, index: usize, target: &Path) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
        let source = self.entries[index].path.clone();
        let mut moves = Vec::new();

        // Le RAW en premier : si son déplacement échoue, rien n'a bougé.
        let destination = free_path(target, &source);
        move_file(&source, &destination)?;
        moves.push((destination.clone(), source.clone()));
        self.entries[index].path = destination;

        for companion in companions(&source) {
            let destination = free_path(target, &companion);
            if move_file(&companion, &destination).is_ok() {
                moves.push((destination, companion));
            }
        }
        Ok(moves)
    }

}

/// Découpe la liste classée en rafales.
///
/// Ce découpage annote, il ne réordonne pas : les rangs restent ceux du
/// classement chronologique.
fn grouper_en_rafales(entries: &mut [Entry]) {
    let mut id = 0;
    for i in 0..entries.len() {
        if i > 0 && !meme_rafale(&entries[i - 1], &entries[i]) {
            id += 1;
        }
        entries[i].burst = Burst { id, rank: 1, size: 1 };
    }

    // Le rang et la taille ne se connaissent qu'une fois le groupe complet.
    let mut tailles = vec![0usize; id + 1];
    for entry in entries.iter() {
        tailles[entry.burst.id] += 1;
    }
    let mut vus = vec![0usize; id + 1];
    for entry in entries.iter_mut() {
        let groupe = entry.burst.id;
        vus[groupe] += 1;
        entry.burst.rank = vus[groupe];
        entry.burst.size = tailles[groupe];
    }
}

/// Deux prises consécutives appartiennent-elles à la même salve ?
fn meme_rafale(avant: &Entry, apres: &Entry) -> bool {
    // Une photo dont l'instant manque ne se rattache à rien : rien ne permet
    // d'affirmer qu'elle appartient à la série voisine.
    let (Some(debut), Some(fin)) = (avant.meta.instant, apres.meta.instant) else {
        return false;
    };
    if fin - debut > SEUIL_RAFALE {
        return false;
    }
    // Deux boîtiers suivant la même scène produisent des prises rapprochées qui
    // n'ont rien d'une rafale : les cadrages et les focales diffèrent, et les
    // réunir donnerait une série incohérente à parcourir. Le numéro de série
    // les distingue là où le modèle seul ne suffirait pas.
    (&avant.meta.serie, &avant.meta.boitier) == (&apres.meta.serie, &apres.meta.boitier)
}

/// Lit la fiche de chaque photo, plusieurs fichiers de front.
///
/// Chaque fil écrit dans sa propre tranche du résultat, aux mêmes rangs que sa
/// tranche d'entrée : l'ordre est celui de l'entrée, sans recollement, donc
/// sans occasion d'intervertir deux photos. C'est ce qui compte le plus ici —
/// l'interface désigne les photos par leur rang, et un ordre qui changerait
/// d'une ouverture à l'autre déplacerait le point de reprise.
///
/// Sur un disque interne la lecture d'une fiche coûte quelques centaines de
/// microsecondes ; sur un disque externe ou une carte, c'est l'attente qui
/// domine, et plusieurs milliers d'ouvertures se compteraient en secondes.
fn lire_les_fiches(trouves: &[(String, PathBuf, u64)]) -> Vec<Metadata> {
    if trouves.is_empty() {
        return Vec::new();
    }

    let mut fiches = vec![Metadata::default(); trouves.len()];
    let lecteurs = trouves.len().min(MAX_LECTEURS);
    if lecteurs <= 1 {
        for ((_, path, _), place) in trouves.iter().zip(fiches.iter_mut()) {
            *place = Metadata::lire_fichier(path);
        }
        return fiches;
    }

    let tranche = trouves.len().div_ceil(lecteurs).max(1);
    std::thread::scope(|portee| {
        for (entrees, places) in trouves.chunks(tranche).zip(fiches.chunks_mut(tranche)) {
            portee.spawn(move || {
                for ((_, path, _), place) in entrees.iter().zip(places.iter_mut()) {
                    *place = Metadata::lire_fichier(path);
                }
            });
        }
    });
    fiches
}

fn is_raw(path: &Path) -> bool {
    has_extension(path, RAW_EXTENSIONS)
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let lower = e.to_ascii_lowercase();
            list.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Fichiers portant le même nom de base que `raw`, dans le même dossier.
fn companions(raw: &Path) -> Vec<PathBuf> {
    let Some(stem) = raw.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let Some(parent) = raw.parent() else {
        return Vec::new();
    };
    let Ok(listing) = std::fs::read_dir(parent) else {
        return Vec::new();
    };

    listing
        .filter_map(|item| item.ok().map(|i| i.path()))
        .filter(|path| path != raw && path.is_file())
        .filter(|path| has_extension(path, COMPANION_EXTENSIONS))
        .filter(|path| {
            // `IMG_1234.CR3` doit emmener `IMG_1234.xmp` et `IMG_1234.CR3.xmp`,
            // sans toucher à `IMG_12345.xmp`.
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s == stem || s == raw.file_name().and_then(|n| n.to_str()).unwrap_or(""))
                .unwrap_or(false)
        })
        .collect()
}

/// Chemin libre dans `directory` pour le fichier `source`.
///
/// Un tri repris plusieurs fois peut ramener deux fichiers de même nom : plutôt
/// que d'en écraser un, on numérote.
fn free_path(directory: &Path, source: &Path) -> PathBuf {
    let name = source.file_name().unwrap_or_default();
    let candidate = directory.join(name);
    if !candidate.exists() {
        return candidate;
    }

    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("fichier");
    let extension = source.extension().and_then(|e| e.to_str()).unwrap_or("");

    for suffix in 1..1000 {
        let name = if extension.is_empty() {
            format!("{stem}-{suffix}")
        } else {
            format!("{stem}-{suffix}.{extension}")
        };
        let candidate = directory.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    candidate
}

/// Déplace un fichier, en repassant par une copie si les deux emplacements ne
/// sont pas sur le même volume — le cas d'un tri fait directement depuis une
/// carte mémoire.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// Dossier de travail jetable, supprimé à la fin du test.
    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new() -> Self {
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("raw-triage-test-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).expect("dossier de test");
            Sandbox(path)
        }

        /// Crée un fichier assez gros pour être pris pour une photo : le tri
        /// ne lit pas les pixels, mais il écarte ce qui est trop petit.
        fn touch(&self, name: &str) -> PathBuf {
            self.remplir(name, TAILLE_MINIMALE as usize + 1)
        }

        /// Crée un fichier d'une taille voulue, pour éprouver les filtres.
        fn remplir(&self, name: &str, taille: usize) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, vec![b'x'; taille]).expect("ecriture");
            path
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn seuls_les_raw_sont_recenses() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");
        box_.touch("B.cr2");
        box_.touch("notes.txt");
        box_.touch("A.xmp"); // compagnon, pas une photo à trier

        let session = Session::open(&box_.0).expect("ouverture");
        let names: Vec<_> = session.photos().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["A.CR3", "B.cr2"]);
    }

    /// Écrit un CR3 minimal daté, complété pour atteindre la taille qu'exige
    /// le recensement.
    fn photo_datee(box_: &Sandbox, nom: &str, date: &str, fraction: &str) -> PathBuf {
        let mut octets = crate::echantillons::cr3_date(date, fraction);
        octets.resize(TAILLE_MINIMALE as usize + 1, 0);
        let chemin = box_.0.join(nom);
        std::fs::write(&chemin, octets).expect("ecriture");
        chemin
    }

    fn noms(session: &Session) -> Vec<String> {
        session.photos().into_iter().map(|p| p.name).collect()
    }

    /// Écrit un CR3 daté, attribué à un boîtier donné.
    fn photo_du_boitier(
        box_: &Sandbox,
        nom: &str,
        date: &str,
        fraction: &str,
        serie: &str,
    ) -> PathBuf {
        let mut octets = crate::echantillons::cr3_date_boitier(date, fraction, Some(serie));
        octets.resize(TAILLE_MINIMALE as usize + 1, 0);
        let chemin = box_.0.join(nom);
        std::fs::write(&chemin, octets).expect("ecriture");
        chemin
    }

    fn rafales(session: &Session) -> Vec<(usize, usize, usize)> {
        session
            .photos()
            .into_iter()
            .map(|p| (p.burst.id, p.burst.rank, p.burst.size))
            .collect()
    }

    #[test]
    fn une_selection_ne_deplace_rien_pendant_le_tri() {
        let box_ = Sandbox::new();
        let raw = box_.touch("A.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Pick).expect("retenir");

        assert!(raw.exists(), "une sélection reste sur place");
        assert!(!box_.0.join(SELECTION_DIR).exists(), "rien à créer avant la fin");
        let avancement = session.progress();
        assert_eq!(avancement.picked, 1);
        assert_eq!(avancement.pending, 0);
    }

    #[test]
    fn le_regroupement_rassemble_les_selections_et_leurs_compagnons() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");
        box_.touch("A.JPG");
        box_.touch("B.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        // A et B se distinguent par leur verdict, pas par leur place.
        session.decide(0, Verdict::Pick).expect("retenir A");
        session.decide(1, Verdict::Keep).expect("garder B");
        let rassemblees = session.group_selection().expect("regroupement");

        assert_eq!(rassemblees, vec![0]);
        let cible = box_.0.join(SELECTION_DIR);
        assert!(cible.join("A.CR3").exists());
        assert!(cible.join("A.JPG").exists(), "le JPEG jumeau suit");
        assert!(box_.0.join("B.CR3").exists(), "une gardée ne bouge pas");
    }

    #[test]
    fn une_selection_est_retrouvee_a_la_reouverture() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Pick).expect("retenir");
        drop(session);

        let rouverte = Session::open(&box_.0).expect("réouverture");
        assert_eq!(rouverte.photos()[0].verdict, Verdict::Pick);
    }

    #[test]
    fn le_regroupement_se_defait_dune_seule_annulation() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");
        box_.touch("B.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Pick).expect("retenir A");
        session.decide(1, Verdict::Pick).expect("retenir B");
        session.group_selection().expect("regroupement");
        session.undo().expect("annulation");

        for nom in ["A.CR3", "B.CR3"] {
            assert!(box_.0.join(nom).exists(), "{nom} doit être revenu");
        }
        assert_eq!(session.progress().picked, 2, "les verdicts sont conservés");
    }

    #[test]
    fn des_prises_rapprochees_forment_une_rafale() {
        let box_ = Sandbox::new();
        photo_datee(&box_, "A.CR3", "2026:08:20 13:00:00", "00");
        photo_datee(&box_, "B.CR3", "2026:08:20 13:00:00", "33");
        photo_datee(&box_, "C.CR3", "2026:08:20 13:00:00", "66");

        let session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(rafales(&session), vec![(0, 1, 3), (0, 2, 3), (0, 3, 3)]);
    }

    #[test]
    fn un_ecart_plus_long_que_le_seuil_ouvre_une_rafale() {
        let box_ = Sandbox::new();
        photo_datee(&box_, "A.CR3", "2026:08:20 13:00:00", "00");
        photo_datee(&box_, "B.CR3", "2026:08:20 13:00:00", "33");
        // Presque deux secondes plus tard : une autre salve.
        photo_datee(&box_, "C.CR3", "2026:08:20 13:00:02", "20");

        let session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(rafales(&session), vec![(0, 1, 2), (0, 2, 2), (1, 1, 1)]);
    }

    #[test]
    fn le_seuil_se_mesure_a_la_fraction_de_seconde_pres() {
        let box_ = Sandbox::new();
        // Exactement une seconde : encore la même rafale.
        photo_datee(&box_, "A.CR3", "2026:08:20 13:00:00", "00");
        photo_datee(&box_, "B.CR3", "2026:08:20 13:00:01", "00");
        // Un centième de plus : la salve est rompue.
        photo_datee(&box_, "C.CR3", "2026:08:20 13:00:02", "01");

        let session = Session::open(&box_.0).expect("ouverture");
        let ids: Vec<usize> = session.photos().into_iter().map(|p| p.burst.id).collect();
        assert_eq!(ids, vec![0, 0, 1]);
    }

    #[test]
    fn deux_boitiers_ne_se_melangent_pas_dans_une_rafale() {
        let box_ = Sandbox::new();
        // Deux appareils suivant la même scène : les prises se croisent dans le
        // temps, mais les cadrages n'ont rien d'une salve continue.
        photo_du_boitier(&box_, "A.CR3", "2026:08:20 13:00:00", "00", "BOITIER-1");
        photo_du_boitier(&box_, "B.CR3", "2026:08:20 13:00:00", "20", "BOITIER-2");
        photo_du_boitier(&box_, "C.CR3", "2026:08:20 13:00:00", "40", "BOITIER-1");

        let session = Session::open(&box_.0).expect("ouverture");
        let ids: Vec<usize> = session.photos().into_iter().map(|p| p.burst.id).collect();
        assert_eq!(ids, vec![0, 1, 2], "chaque changement d'appareil rompt la salve");
    }

    #[test]
    fn une_photo_sans_instant_ne_rejoint_aucune_rafale() {
        let box_ = Sandbox::new();
        photo_datee(&box_, "A.CR3", "2026:08:20 13:00:00", "00");
        photo_datee(&box_, "B.CR3", "2026:08:20 13:00:00", "33");
        box_.touch("Z_illisible.CR3");

        let session = Session::open(&box_.0).expect("ouverture");
        let derniere = session.photos().pop().expect("une photo");
        assert_eq!(derniere.name, "Z_illisible.CR3");
        assert_eq!(derniere.burst.size, 1, "seule dans son groupe");
    }

    #[test]
    fn retenir_une_photo_ecarte_le_reste_de_sa_rafale() {
        let box_ = Sandbox::new();
        for (nom, fraction) in [("A.CR3", "00"), ("B.CR3", "30"), ("C.CR3", "60")] {
            photo_datee(&box_, nom, "2026:08:20 13:00:00", fraction);
        }
        // Une autre salve, qui ne doit pas être touchée.
        photo_datee(&box_, "D.CR3", "2026:08:20 13:00:05", "00");

        let mut session = Session::open(&box_.0).expect("ouverture");
        let ecartees = session.keep_only(1).expect("retenir B");

        assert_eq!(ecartees, vec![0, 2]);
        let verdicts: Vec<Verdict> = session.photos().into_iter().map(|p| p.verdict).collect();
        assert_eq!(
            verdicts,
            vec![Verdict::Reject, Verdict::Keep, Verdict::Reject, Verdict::Pending]
        );
        assert!(box_.0.join(REJECT_DIR).join("A.CR3").exists());
        assert!(box_.0.join("B.CR3").exists(), "la retenue ne bouge pas");
        assert!(box_.0.join("D.CR3").exists(), "l'autre salve est intacte");
    }

    #[test]
    fn une_seule_annulation_defait_toute_la_rafale() {
        let box_ = Sandbox::new();
        for (nom, fraction) in [("A.CR3", "00"), ("B.CR3", "30"), ("C.CR3", "60")] {
            photo_datee(&box_, nom, "2026:08:20 13:00:00", fraction);
        }

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.keep_only(1).expect("retenir B");
        let (index, _) = session.undo().expect("annulation");

        assert_eq!(index, 1, "on revient sur la photo qu'on avait retenue");
        let verdicts: Vec<Verdict> = session.photos().into_iter().map(|p| p.verdict).collect();
        assert_eq!(verdicts, vec![Verdict::Pending; 3], "un seul geste, une seule annulation");
        for nom in ["A.CR3", "B.CR3", "C.CR3"] {
            assert!(box_.0.join(nom).exists(), "{nom} doit être revenu");
        }
    }

    #[test]
    fn les_photos_sont_classees_par_prise_de_vue_et_non_par_nom() {
        let box_ = Sandbox::new();
        // Deux boîtiers aux préfixes différents : l'ordre des noms entrelace
        // les séries et n'a aucun rapport avec la chronologie.
        photo_datee(&box_, "3U2A0001.CR3", "2026:08:20 14:00:00", "00");
        photo_datee(&box_, "3G0A9999.CR3", "2026:08:20 13:00:00", "00");
        photo_datee(&box_, "3U2A0002.CR3", "2026:08:20 15:00:00", "00");

        let session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(
            noms(&session),
            vec!["3G0A9999.CR3", "3U2A0001.CR3", "3U2A0002.CR3"]
        );
    }

    #[test]
    fn la_fraction_de_seconde_departage_une_rafale() {
        let box_ = Sandbox::new();
        photo_datee(&box_, "C.CR3", "2026:08:20 13:00:01", "34");
        photo_datee(&box_, "A.CR3", "2026:08:20 13:00:01", "00");
        photo_datee(&box_, "B.CR3", "2026:08:20 13:00:01", "29");

        let session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(noms(&session), vec!["A.CR3", "B.CR3", "C.CR3"]);
    }

    #[test]
    fn une_photo_sans_date_lisible_ferme_la_liste() {
        let box_ = Sandbox::new();
        // Un fichier assez gros pour être recensé, mais dont rien ne se lit.
        box_.touch("AAA_illisible.CR3");
        photo_datee(&box_, "ZZZ_datee.CR3", "2026:08:20 13:00:00", "00");

        let session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(
            noms(&session),
            vec!["ZZZ_datee.CR3", "AAA_illisible.CR3"],
            "une photo qu'on n'a pas su lire ne doit pas ouvrir la session"
        );
    }

    #[test]
    fn des_instants_identiques_gardent_lordre_des_noms() {
        let box_ = Sandbox::new();
        for nom in ["C.CR3", "A.CR3", "B.CR3"] {
            photo_datee(&box_, nom, "2026:08:20 13:00:00", "50");
        }
        let session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(noms(&session), vec!["A.CR3", "B.CR3", "C.CR3"]);
    }

    #[test]
    fn un_verdict_suit_sa_photo_malgre_le_reordonnancement() {
        let box_ = Sandbox::new();
        // Le nom et la date sont en ordre inverse : un verdict rejoué par rang
        // se poserait sur l'autre photo.
        photo_datee(&box_, "AAA.CR3", "2026:08:20 15:00:00", "00");
        photo_datee(&box_, "ZZZ.CR3", "2026:08:20 13:00:00", "00");

        let mut session = Session::open(&box_.0).expect("ouverture");
        assert_eq!(noms(&session), vec!["ZZZ.CR3", "AAA.CR3"]);
        session.decide(0, Verdict::Keep).expect("garder ZZZ");
        drop(session);

        let rouverte = Session::open(&box_.0).expect("réouverture");
        let photos = rouverte.photos();
        assert_eq!(photos[0].name, "ZZZ.CR3");
        assert_eq!(photos[0].verdict, Verdict::Keep, "le verdict suit le nom");
        assert_eq!(photos[1].verdict, Verdict::Pending);
    }

    #[test]
    fn le_recensement_rend_toujours_le_meme_ordre() {
        let box_ = Sandbox::new();
        // Assez de fichiers pour que plusieurs lecteurs travaillent de front.
        for i in 0..40 {
            photo_datee(
                &box_,
                &format!("IMG_{i:04}.CR3"),
                "2026:08:20 13:00:00",
                &format!("{:02}", i % 100),
            );
        }
        let reference = noms(&Session::open(&box_.0).expect("ouverture"));
        for _ in 0..5 {
            assert_eq!(
                noms(&Session::open(&box_.0).expect("ouverture")),
                reference,
                "la lecture en parallèle ne doit pas changer l'ordre"
            );
        }
    }

    #[test]
    fn les_fichiers_de_service_ne_sont_pas_recenses() {
        let box_ = Sandbox::new();
        box_.touch("VRAIE.CR3");
        // Souche semée par macOS sur les volumes exFAT, donc sur toute carte.
        box_.remplir("._VRAIE.CR3", 18);
        box_.remplir(".cachee.CR3", 1);
        box_.remplir("VIDE.CR3", 0);
        // Fichier encore en cours de copie depuis la carte.
        box_.remplir("PARTIELLE.CR3", 4096);

        let session = Session::open(&box_.0).expect("ouverture");
        let names: Vec<_> = session.photos().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["VRAIE.CR3"], "une seule vraie photo à trier");
    }

    #[test]
    fn un_homonyme_dune_autre_carte_nherite_pas_du_verdict() {
        let box_ = Sandbox::new();
        box_.touch("IMG_0001.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Keep).expect("garder");
        drop(session);

        // Le compteur du boîtier a rebouclé : une autre carte rapporte un
        // fichier de même nom, que personne n'a encore regardé.
        std::fs::remove_file(box_.0.join("IMG_0001.CR3")).expect("retrait");
        box_.remplir("IMG_0001.CR3", TAILLE_MINIMALE as usize + 12345);

        let reopened = Session::open(&box_.0).expect("réouverture");
        assert_eq!(
            reopened.photos()[0].verdict,
            Verdict::Pending,
            "un homonyme doit être jugé, pas hériter"
        );
    }

    #[test]
    fn le_journal_garde_les_verdicts_des_photos_absentes() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");
        box_.touch("B.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Keep).expect("garder A");
        session.decide(1, Verdict::Keep).expect("garder B");
        drop(session);

        // B devient illisible le temps d'un recensement : disque qui bafouille,
        // fichier verrouillé par un import. Son verdict ne doit pas s'évaporer.
        let ecarte = box_.0.join("B.CR3");
        let contenu = std::fs::read(&ecarte).expect("lecture");
        std::fs::remove_file(&ecarte).expect("retrait");
        drop(Session::open(&box_.0).expect("réouverture sans B"));
        std::fs::write(&ecarte, contenu).expect("retour de B");

        let revenu = Session::open(&box_.0).expect("réouverture avec B");
        let verdicts: Vec<_> = revenu.photos().into_iter().map(|p| p.verdict).collect();
        assert_eq!(
            verdicts,
            vec![Verdict::Keep, Verdict::Keep],
            "le verdict de B devait survivre à son absence"
        );
    }

    #[test]
    fn garder_ne_deplace_rien() {
        let box_ = Sandbox::new();
        let raw = box_.touch("A.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Keep).expect("verdict");

        assert!(raw.exists(), "la photo gardée doit rester en place");
        assert!(!box_.0.join(REJECT_DIR).exists(), "aucun dossier à créer");
        assert_eq!(session.progress().kept, 1);
    }

    #[test]
    fn ecarter_emmene_les_fichiers_compagnons() {
        let box_ = Sandbox::new();
        let raw = box_.touch("A.CR3");
        let sidecar = box_.touch("A.xmp");
        let recipe = box_.touch("A.dop"); // fichier de développement DxO
        let twin = box_.touch("A.JPG");
        let other = box_.touch("A2.xmp"); // nom voisin : ne doit pas suivre

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Reject).expect("verdict");

        let rejected = box_.0.join(REJECT_DIR);
        for name in ["A.CR3", "A.xmp", "A.dop", "A.JPG"] {
            assert!(rejected.join(name).exists(), "{name} devrait être écarté");
        }
        for left in [&raw, &sidecar, &recipe, &twin] {
            assert!(!left.exists(), "{left:?} ne devrait plus être à sa place");
        }
        assert!(other.exists(), "un nom voisin ne doit pas être emporté");
    }

    #[test]
    fn annuler_remet_tout_en_place() {
        let box_ = Sandbox::new();
        let raw = box_.touch("A.CR3");
        let sidecar = box_.touch("A.xmp");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Reject).expect("verdict");
        let undone = session.undo().expect("annulation");

        assert_eq!(undone, (0, Verdict::Pending));
        assert!(raw.exists(), "le RAW doit revenir");
        assert!(sidecar.exists(), "le compagnon doit revenir");
        assert_eq!(session.progress().pending, 1);
    }

    #[test]
    fn le_journal_restitue_les_verdicts_a_la_reouverture() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");
        box_.touch("B.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Keep).expect("verdict");
        drop(session);

        let reopened = Session::open(&box_.0).expect("réouverture");
        let photos = reopened.photos();
        assert_eq!(photos[0].verdict, Verdict::Keep, "verdict à retrouver");
        assert_eq!(photos[1].verdict, Verdict::Pending);
    }

    #[test]
    fn la_derniere_decision_ecrase_les_precedentes() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Keep).expect("garder");
        session.decide(0, Verdict::Reject).expect("écarter");
        session.undo().expect("annulation");
        drop(session);

        // Le fichier est revenu, donc de nouveau recensé, et son verdict est
        // celui d'avant le rejet.
        let reopened = Session::open(&box_.0).expect("réouverture");
        assert_eq!(reopened.photos()[0].verdict, Verdict::Keep);
    }

    #[test]
    fn le_journal_est_condense_a_l_ouverture() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");

        let mut session = Session::open(&box_.0).expect("ouverture");
        for _ in 0..5 {
            session.decide(0, Verdict::Keep).expect("garder");
            session.decide(0, Verdict::Pending).expect("remettre en attente");
        }
        session.decide(0, Verdict::Keep).expect("garder");
        drop(session);

        // Réouvrir condense le journal : une seule ligne pour cette photo.
        let _ = Session::open(&box_.0).expect("réouverture");
        let journal = std::fs::read_to_string(box_.0.join(JOURNAL_FILE)).expect("journal");
        assert_eq!(journal.lines().count(), 1, "journal à condenser");
    }

    #[test]
    fn un_fichier_deja_present_dans_le_rejet_nest_pas_ecrase() {
        let box_ = Sandbox::new();
        box_.touch("A.CR3");
        let rejected = box_.0.join(REJECT_DIR);
        std::fs::create_dir_all(&rejected).expect("dossier");
        std::fs::write(rejected.join("A.CR3"), b"un homonyme deja trie").expect("ecriture");

        let mut session = Session::open(&box_.0).expect("ouverture");
        session.decide(0, Verdict::Reject).expect("verdict");

        assert_eq!(
            std::fs::read(rejected.join("A.CR3")).expect("lecture"),
            b"un homonyme deja trie",
            "l'homonyme déjà présent doit être intact"
        );
        assert!(rejected.join("A-1.CR3").exists(), "le nouveau doit être numéroté");
    }
}

#[cfg(test)]
mod charge {
    use super::*;

    /// Mesure du recensement sur un volume réel. Lancée à la demande.
    #[test]
    #[ignore]
    fn mesurer_le_recensement() {
        let Ok(chemin) = std::env::var("RAW_TRIAGE_DOSSIER") else {
            return;
        };
        let depart = std::time::Instant::now();
        let session = Session::open(Path::new(&chemin)).expect("ouverture");
        let recensement = depart.elapsed();

        let depart = std::time::Instant::now();
        let photos = session.photos();
        let copie = depart.elapsed();

        let depart = std::time::Instant::now();
        let json = serde_json::to_string(&photos).expect("sérialisation");
        let serialisation = depart.elapsed();

        let datees = photos.iter().filter(|p| p.shot.instant.is_some()).count();
        let salves = photos.iter().map(|p| p.burst.id).max().map_or(0, |m| m + 1);

        println!("photos recensées     : {}", photos.len());
        println!("  dont datées        : {datees}");
        println!("  salves             : {salves}");
        println!("recensement          : {recensement:?}");
        println!("copie de la liste    : {copie:?}");
        println!("sérialisation        : {serialisation:?}");
        println!("poids du JSON        : {} Ko", json.len() / 1024);
    }
}
