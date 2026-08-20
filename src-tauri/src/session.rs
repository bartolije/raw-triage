//! État d'une session de tri et application des verdicts.
//!
//! Le tri est volontairement non destructif : garder une photo ne la touche
//! pas, la rejeter la déplace dans un sous-dossier. Sur un même volume c'est
//! un simple renommage — instantané quelle que soit la taille du RAW, et
//! réversible tant que le dossier n'a pas été vidé.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Sous-dossier où atterrissent les photos écartées.
pub const REJECT_DIR: &str = "_rejet";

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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Pas encore jugée.
    #[default]
    Pending,
    Keep,
    Reject,
}

/// Une photo telle que l'interface la voit.
#[derive(Serialize, Clone)]
pub struct Photo {
    pub name: String,
    pub verdict: Verdict,
}

/// Une photo et l'emplacement de son fichier.
struct Entry {
    name: String,
    path: PathBuf,
    verdict: Verdict,
}

/// Un déplacement effectué, conservé pour pouvoir revenir en arrière.
struct Applied {
    index: usize,
    previous: Verdict,
    /// Couples (destination, origine) à rejouer en sens inverse.
    moves: Vec<(PathBuf, PathBuf)>,
}

#[derive(Serialize)]
pub struct Progress {
    pub total: usize,
    pub kept: usize,
    pub rejected: usize,
    pub pending: usize,
}

/// Une ligne du journal.
#[derive(Serialize, Deserialize)]
struct Decision {
    name: String,
    verdict: Verdict,
}

#[derive(Default)]
pub struct Session {
    root: PathBuf,
    entries: Vec<Entry>,
    history: Vec<Applied>,
}

impl Session {
    /// Recense les RAW d'un dossier, sans descendre dans les sous-dossiers :
    /// les photos déjà écartées sont donc hors du lot à trier.
    ///
    /// Seules les métadonnées du système de fichiers sont lues, jamais le
    /// contenu — l'ouverture reste immédiate sur plusieurs milliers d'images.
    pub fn open(root: &Path) -> std::io::Result<Self> {
        let mut entries = Vec::new();

        for item in std::fs::read_dir(root)? {
            let item = item?;
            let path = item.path();
            if !path.is_file() || !is_raw(&path) {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            entries.push(Entry {
                name: name.to_owned(),
                path: path.clone(),
                verdict: Verdict::Pending,
            });
        }

        // Les noms de fichiers d'un boîtier sont séquentiels : l'ordre
        // alphabétique restitue l'ordre de prise de vue.
        entries.sort_by(|a, b| a.name.cmp(&b.name));

        let mut session = Session {
            root: root.to_owned(),
            entries,
            history: Vec::new(),
        };
        session.restore_verdicts();
        Ok(session)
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
        let mut latest: HashMap<String, Verdict> = HashMap::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(decision) = serde_json::from_str::<Decision>(line) {
                latest.insert(decision.name, decision.verdict);
            }
        }

        for entry in &mut self.entries {
            if let Some(&verdict) = latest.get(&entry.name) {
                // Un « rejet » mémorisé désigne un fichier déjà déplacé, donc
                // absent de ce dossier : seul « gardé » a du sens ici.
                if verdict == Verdict::Keep {
                    entry.verdict = Verdict::Keep;
                }
            }
        }
        self.compact_journal();
    }

    /// Réécrit le journal réduit aux verdicts en vigueur.
    fn compact_journal(&self) {
        let mut lines = String::new();
        for entry in self.entries.iter().filter(|e| e.verdict != Verdict::Pending) {
            if let Ok(line) = serde_json::to_string(&Decision {
                name: entry.name.clone(),
                verdict: entry.verdict,
            }) {
                lines.push_str(&line);
                lines.push('\n');
            }
        }
        let _ = std::fs::write(self.root.join(JOURNAL_FILE), lines);
    }

    /// Ajoute une décision à la fin du journal.
    ///
    /// Un échec d'écriture ne doit pas interrompre le tri : seule la reprise de
    /// session en souffrirait.
    fn record(&self, name: &str, verdict: Verdict) {
        use std::io::Write;
        let Ok(line) = serde_json::to_string(&Decision {
            name: name.to_owned(),
            verdict,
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
            })
            .collect()
    }

    pub fn path_at(&self, index: usize) -> Option<&Path> {
        self.entries.get(index).map(|e| e.path.as_path())
    }

    pub fn progress(&self) -> Progress {
        let kept = self.count(Verdict::Keep);
        let rejected = self.count(Verdict::Reject);
        Progress {
            total: self.entries.len(),
            kept,
            rejected,
            pending: self.entries.len() - kept - rejected,
        }
    }

    fn count(&self, verdict: Verdict) -> usize {
        self.entries.iter().filter(|e| e.verdict == verdict).count()
    }

    /// Enregistre un verdict et applique son effet sur le disque.
    ///
    /// Garder ne déplace rien : la photo reste où elle est, et seul le fichier
    /// d'état la note comme jugée.
    pub fn decide(&mut self, index: usize, verdict: Verdict) -> std::io::Result<()> {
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
        self.history.push(Applied {
            index,
            previous,
            moves,
        });
        self.record(&name, verdict);
        Ok(())
    }

    /// Défait le dernier verdict, en remettant les fichiers à leur place.
    ///
    /// Renvoie la photo concernée et le verdict rétabli : l'interface se met
    /// ainsi à jour sans relire toute la liste, ce qui serait hors de
    /// proportion avec l'annulation d'un seul geste.
    pub fn undo(&mut self) -> Option<(usize, Verdict)> {
        let last = self.history.pop()?;

        for (from, to) in last.moves.iter().rev() {
            // Le renommage inverse peut échouer si le fichier a bougé entre
            // temps ; on remet malgré tout le verdict, l'état affiché resterait
            // sinon désynchronisé du disque.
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
            touched = Some(entry.name.clone());
        }
        if let Some(name) = touched {
            self.record(&name, last.previous);
        }
        Some((last.index, last.previous))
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

        /// Crée un fichier au contenu quelconque : le tri ne lit pas les pixels.
        fn touch(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, b"contenu").expect("ecriture");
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
