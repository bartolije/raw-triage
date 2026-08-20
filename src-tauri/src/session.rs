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

/// Fichier mémorisant les verdicts, pour reprendre un tri interrompu.
const STATE_FILE: &str = ".raw-triage.json";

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
    pub bytes: u64,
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

#[derive(Serialize, Default, Deserialize)]
struct StateFile {
    verdicts: HashMap<String, Verdict>,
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

    /// Réapplique les verdicts d'une session précédente, s'il y en a.
    fn restore_verdicts(&mut self) {
        let path = self.root.join(STATE_FILE);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };
        let Ok(state) = serde_json::from_str::<StateFile>(&raw) else {
            return; // fichier illisible : on repart d'un tri vierge
        };
        for entry in &mut self.entries {
            if let Some(&verdict) = state.verdicts.get(&entry.name) {
                // Un « rejet » mémorisé désigne un fichier déjà déplacé, donc
                // absent de ce dossier : seul « gardé » a du sens ici.
                if verdict == Verdict::Keep {
                    entry.verdict = Verdict::Keep;
                }
            }
        }
    }

    fn persist_verdicts(&self) {
        let verdicts = self
            .entries
            .iter()
            .filter(|e| e.verdict != Verdict::Pending)
            .map(|e| (e.name.clone(), e.verdict))
            .collect();
        let state = StateFile { verdicts };
        if let Ok(json) = serde_json::to_string_pretty(&state) {
            // Un échec d'écriture ne doit pas interrompre le tri : on perdrait
            // seulement la reprise de session.
            let _ = std::fs::write(self.root.join(STATE_FILE), json);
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
                bytes: std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0),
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
        self.history.push(Applied {
            index,
            previous,
            moves,
        });
        self.persist_verdicts();
        Ok(())
    }

    /// Défait le dernier verdict, en remettant les fichiers à leur place.
    ///
    /// Renvoie l'index concerné pour que l'interface y revienne.
    pub fn undo(&mut self) -> Option<usize> {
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

        if let Some(entry) = self.entries.get_mut(last.index) {
            entry.verdict = last.previous;
            // Le fichier est revenu à l'emplacement d'origine du couple.
            if let Some((_, origin)) = last.moves.first() {
                entry.path = origin.clone();
            }
        }
        self.persist_verdicts();
        Some(last.index)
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

    /// Ramène toutes les photos écartées dans le dossier de départ.
    ///
    /// Renvoie le nombre de fichiers restaurés.
    pub fn restore_all(&mut self) -> std::io::Result<usize> {
        let rejected = self.root.join(REJECT_DIR);
        if !rejected.is_dir() {
            return Ok(0);
        }
        let mut restored = 0;
        for item in std::fs::read_dir(&rejected)? {
            let path = item?.path();
            if !path.is_file() {
                continue;
            }
            let destination = free_path(&self.root, &path);
            if move_file(&path, &destination).is_ok() {
                restored += 1;
            }
        }
        self.history.clear();
        Ok(restored)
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
