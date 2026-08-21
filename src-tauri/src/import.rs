//! Importation d'une carte mémoire vers le disque.
//!
//! Trier depuis la carte reviendrait à manipuler l'unique exemplaire des
//! photos pendant toute la durée du tri, et laisserait la carte pleine — donc
//! impossible à reformater le soir même. Copier d'abord coûte quelques
//! minutes ; c'est le prix d'une carte qui repart vide et de photos qui
//! existent à deux endroits.
//!
//! Ce module fait la copie, la vérifie, puis laisse le tri s'ouvrir sur le
//! dossier obtenu.

use crate::metadata::Metadata;
use std::path::{Path, PathBuf};

/// Dossier que tout appareil photo crée à la racine de sa carte.
///
/// C'est le marqueur le plus sûr pour reconnaître une carte parmi les volumes
/// montés : il est imposé par la norme et ne dépend ni de la marque, ni du
/// format du système de fichiers.
const DCIM: &str = "DCIM";

/// Emplacement où macOS monte les volumes amovibles.
const VOLUMES: &str = "/Volumes";

/// Une carte mémoire montée, prête à être importée.
#[derive(serde::Serialize, Clone)]
pub struct Carte {
    pub chemin: String,
    /// Nom du volume, tel qu'il apparaît dans le Finder.
    pub nom: String,
    /// Nombre de fichiers qui seront copiés.
    pub fichiers: usize,
    pub octets: u64,
}

/// Ce qu'une importation a produit.
#[derive(serde::Serialize, Clone)]
pub struct Import {
    /// Dossier créé, sur lequel le tri va s'ouvrir.
    pub dossier: String,
    pub copies: usize,
    pub octets: u64,
    /// Fichiers dont la copie ne correspond pas à l'original.
    ///
    /// Vides dans le cas normal. Leur présence interdit de reformater la carte.
    pub echecs: Vec<String>,
}

/// Progression, transmise à l'interface pendant la copie.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Avancement {
    pub faits: usize,
    pub total: usize,
    pub octets_faits: u64,
    pub octets_total: u64,
    /// Nom du fichier en cours, pour que l'attente reste lisible.
    pub fichier: String,
}

/// Les cartes mémoire actuellement montées.
pub fn cartes_disponibles() -> Vec<Carte> {
    let Ok(volumes) = std::fs::read_dir(VOLUMES) else {
        return Vec::new();
    };

    let mut trouvees = Vec::new();
    for volume in volumes.filter_map(|v| v.ok()) {
        let racine = volume.path();
        if !racine.join(DCIM).is_dir() {
            continue;
        }
        let fichiers = fichiers_a_importer(&racine);
        if fichiers.is_empty() {
            continue;
        }
        trouvees.push(Carte {
            nom: volume.file_name().to_string_lossy().into_owned(),
            chemin: racine.display().to_string(),
            fichiers: fichiers.len(),
            octets: fichiers.iter().map(|(_, taille)| taille).sum(),
        });
    }
    trouvees
}

/// Tous les fichiers d'une carte, avec leur taille.
///
/// Le contenu est repris en entier, sans trier sur l'extension : une vidéo ou
/// un fichier qu'on ne saurait pas nommer serait perdu au reformatage. Le tri,
/// lui, ne montrera que les RAW.
pub fn fichiers_a_importer(racine: &Path) -> Vec<(PathBuf, u64)> {
    fn descendre(dossier: &Path, trouves: &mut Vec<(PathBuf, u64)>, profondeur: u32) {
        // Les cartes rangent leurs images sous `DCIM/100CANON` : deux niveaux
        // suffisent, et la borne protège d'une arborescence inattendue.
        if profondeur > 4 {
            return;
        }
        let Ok(entrees) = std::fs::read_dir(dossier) else {
            return;
        };
        for entree in entrees.filter_map(|e| e.ok()) {
            let chemin = entree.path();
            let nom = entree.file_name();
            let nom = nom.to_string_lossy();
            // Les fichiers de service que macOS sème sur les volumes exFAT
            // n'ont aucune raison d'être recopiés.
            if nom.starts_with('.') {
                continue;
            }
            let Ok(infos) = entree.metadata() else {
                continue;
            };
            if infos.is_dir() {
                descendre(&chemin, trouves, profondeur + 1);
            } else if infos.is_file() && infos.len() > 0 {
                trouves.push((chemin, infos.len()));
            }
        }
    }

    let mut trouves = Vec::new();
    descendre(&racine.join(DCIM), &mut trouves, 0);
    // L'ordre des noms rend la copie prévisible, et la reprise lisible.
    trouves.sort_by(|a, b| a.0.cmp(&b.0));
    trouves
}

/// Copie une carte dans un sous-dossier daté de `parent`, puis vérifie.
///
/// `progression` est appelée à chaque fichier : la copie dure plusieurs
/// minutes, et une interface muette pendant ce temps passerait pour figée.
pub fn importer(
    racine: &Path,
    parent: &Path,
    progression: impl Fn(Avancement),
) -> std::io::Result<Import> {
    let fichiers = fichiers_a_importer(racine);
    if fichiers.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "aucun fichier à importer",
        ));
    }

    let dossier = dossier_datee(parent, &fichiers);
    std::fs::create_dir_all(&dossier)?;

    let octets_total = fichiers.iter().map(|(_, taille)| taille).sum();
    let mut copies = 0;
    let mut octets_faits = 0;
    let mut echecs = Vec::new();

    for (index, (source, taille)) in fichiers.iter().enumerate() {
        let nom = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        progression(Avancement {
            faits: index,
            total: fichiers.len(),
            octets_faits,
            octets_total,
            fichier: nom.clone(),
        });

        // Les cartes numérotent par dossier : deux d'entre eux peuvent porter
        // le même nom de fichier, qu'on ne doit pas écraser en aplatissant.
        let cible = destination_libre(&dossier, source);
        match std::fs::copy(source, &cible) {
            // Une copie tronquée ne lève pas toujours d'erreur : comparer les
            // tailles est ce qui autorise à reformater la carte l'esprit
            // tranquille.
            Ok(_) if std::fs::metadata(&cible).map(|m| m.len()) .ok() == Some(*taille) => {
                copies += 1;
                octets_faits += taille;
            }
            _ => echecs.push(nom),
        }
    }

    progression(Avancement {
        faits: fichiers.len(),
        total: fichiers.len(),
        octets_faits,
        octets_total,
        fichier: String::new(),
    });

    Ok(Import {
        dossier: dossier.display().to_string(),
        copies,
        octets: octets_faits,
        echecs,
    })
}

/// Nomme le dossier d'après le jour de la prise de vue, non celui de
/// l'importation : une carte vidée après minuit appartient à la veille.
fn dossier_datee(parent: &Path, fichiers: &[(PathBuf, u64)]) -> PathBuf {
    let jour = fichiers
        .iter()
        .find_map(|(chemin, _)| Metadata::lire_fichier(chemin).horodatage)
        .and_then(|h| h.get(..10).map(str::to_owned))
        .unwrap_or_else(|| "sans-date".to_owned());

    let mut candidat = parent.join(&jour);
    // Deux cartes rapportées du même jour occupent deux dossiers voisins.
    for suffixe in 2..100 {
        if !candidat.exists() {
            break;
        }
        candidat = parent.join(format!("{jour}-{suffixe}"));
    }
    candidat
}

/// Chemin libre pour un fichier, en numérotant plutôt qu'en écrasant.
fn destination_libre(dossier: &Path, source: &Path) -> PathBuf {
    let nom = source.file_name().unwrap_or_default();
    let candidat = dossier.join(nom);
    if !candidat.exists() {
        return candidat;
    }

    let racine = source.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let extension = source.extension().and_then(|e| e.to_str()).unwrap_or("");
    for suffixe in 1..1000 {
        let nom = if extension.is_empty() {
            format!("{racine}-{suffixe}")
        } else {
            format!("{racine}-{suffixe}.{extension}")
        };
        let candidat = dossier.join(nom);
        if !candidat.exists() {
            return candidat;
        }
    }
    candidat
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::echantillons::cr3_date;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COMPTEUR: AtomicU32 = AtomicU32::new(0);

    /// Une fausse carte mémoire, avec l'arborescence qu'impose la norme.
    struct Carte(PathBuf);

    impl Carte {
        fn neuve() -> Self {
            let unique = COMPTEUR.fetch_add(1, Ordering::Relaxed);
            let racine = std::env::temp_dir()
                .join(format!("raw-triage-carte-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(racine.join(DCIM)).expect("carte");
            Carte(racine)
        }

        fn photo(&self, dossier: &str, nom: &str, date: &str) {
            let cible = self.0.join(DCIM).join(dossier);
            std::fs::create_dir_all(&cible).expect("dossier");
            std::fs::write(cible.join(nom), cr3_date(date, "00")).expect("photo");
        }

        fn fichier(&self, dossier: &str, nom: &str, contenu: &[u8]) {
            let cible = self.0.join(DCIM).join(dossier);
            std::fs::create_dir_all(&cible).expect("dossier");
            std::fs::write(cible.join(nom), contenu).expect("fichier");
        }

        fn destination(&self) -> PathBuf {
            let cible = self.0.join("copie");
            std::fs::create_dir_all(&cible).expect("destination");
            cible
        }
    }

    impl Drop for Carte {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn importer_sans_suivi(carte: &Carte) -> Import {
        importer(&carte.0, &carte.destination(), |_| {}).expect("importation")
    }

    #[test]
    fn tout_le_contenu_est_repris_pas_seulement_les_raw() {
        let carte = Carte::neuve();
        carte.photo("100CANON", "IMG_0001.CR3", "2026:08:20 13:00:00");
        // Une vidéo qu'on ne saurait pas trier serait perdue au reformatage.
        carte.fichier("100CANON", "MVI_0002.MP4", b"video");
        carte.fichier("100CANON", "IMG_0001.JPG", b"jumeau");

        let bilan = importer_sans_suivi(&carte);
        assert_eq!(bilan.copies, 3, "rien ne doit rester sur la carte");
        assert!(bilan.echecs.is_empty());
    }

    #[test]
    fn les_dossiers_de_la_carte_sont_aplatis() {
        let carte = Carte::neuve();
        carte.photo("100CANON", "A.CR3", "2026:08:20 13:00:00");
        carte.photo("101CANON", "B.CR3", "2026:08:20 14:00:00");

        let bilan = importer_sans_suivi(&carte);
        let dossier = PathBuf::from(&bilan.dossier);
        assert!(dossier.join("A.CR3").is_file());
        assert!(dossier.join("B.CR3").is_file(), "le second dossier aussi");
        assert!(!dossier.join("100CANON").exists(), "sans reproduire l'arborescence");
    }

    #[test]
    fn deux_homonymes_de_dossiers_differents_survivent() {
        let carte = Carte::neuve();
        // Le compteur du boîtier reboucle d'un dossier à l'autre.
        carte.photo("100CANON", "IMG_0001.CR3", "2026:08:20 13:00:00");
        carte.fichier("101CANON", "IMG_0001.CR3", b"un autre fichier, meme nom");

        let bilan = importer_sans_suivi(&carte);
        let dossier = PathBuf::from(&bilan.dossier);
        assert_eq!(bilan.copies, 2);
        assert!(dossier.join("IMG_0001.CR3").is_file());
        assert!(dossier.join("IMG_0001-1.CR3").is_file(), "le second est numéroté");
    }

    #[test]
    fn les_fichiers_de_service_restent_sur_la_carte() {
        let carte = Carte::neuve();
        carte.photo("100CANON", "A.CR3", "2026:08:20 13:00:00");
        carte.fichier("100CANON", "._A.CR3", b"souche exFAT");
        carte.fichier("100CANON", ".DS_Store", b"finder");

        let bilan = importer_sans_suivi(&carte);
        assert_eq!(bilan.copies, 1, "seule la photo est reprise");
    }

    #[test]
    fn le_dossier_porte_le_jour_de_la_prise_de_vue() {
        let carte = Carte::neuve();
        carte.photo("100CANON", "A.CR3", "2026:08:20 23:47:00");

        let bilan = importer_sans_suivi(&carte);
        assert!(
            bilan.dossier.ends_with("2026-08-20"),
            "le jour des photos, non celui de l'importation : {}",
            bilan.dossier
        );
    }

    #[test]
    fn deux_cartes_du_meme_jour_occupent_deux_dossiers() {
        let carte = Carte::neuve();
        carte.photo("100CANON", "A.CR3", "2026:08:20 13:00:00");
        let parent = carte.destination();

        let premier = importer(&carte.0, &parent, |_| {}).expect("première");
        let second = importer(&carte.0, &parent, |_| {}).expect("seconde");
        assert_ne!(premier.dossier, second.dossier);
        assert!(second.dossier.ends_with("2026-08-20-2"));
    }

    #[test]
    fn la_progression_est_annoncee_pour_chaque_fichier() {
        let carte = Carte::neuve();
        for i in 0..3 {
            carte.photo("100CANON", &format!("IMG_000{i}.CR3"), "2026:08:20 13:00:00");
        }

        let vus = std::sync::Mutex::new(Vec::new());
        importer(&carte.0, &carte.destination(), |a| {
            vus.lock().unwrap().push((a.faits, a.total));
        })
        .expect("importation");

        let vus = vus.into_inner().unwrap();
        assert_eq!(vus.first(), Some(&(0, 3)), "annoncée avant le premier");
        assert_eq!(vus.last(), Some(&(3, 3)), "et une fois terminée");
    }

    #[test]
    fn une_carte_sans_photo_ne_produit_pas_de_dossier() {
        let carte = Carte::neuve();
        let erreur = importer(&carte.0, &carte.destination(), |_| {});
        assert!(erreur.is_err(), "rien à importer doit se dire");
    }
}

#[cfg(test)]
mod essai_carte_reelle {
    use super::*;

    /// Importation depuis une carte réellement montée. Lancée à la demande.
    #[test]
    #[ignore]
    fn importer_une_carte_montee() {
        let Ok(source) = std::env::var("RAW_TRIAGE_CARTE") else {
            return;
        };
        let destination = std::env::var("RAW_TRIAGE_DESTINATION").expect("destination");

        println!("cartes vues : {}", cartes_disponibles().len());
        for carte in cartes_disponibles() {
            println!("  « {} » : {} fichiers, {} Mo", carte.nom, carte.fichiers, carte.octets / 1_000_000);
        }

        let depart = std::time::Instant::now();
        let bilan = importer(
            std::path::Path::new(&source),
            std::path::Path::new(&destination),
            |a| {
                if a.faits % 3 == 0 {
                    println!("  {} / {} fichiers", a.faits, a.total);
                }
            },
        )
        .expect("importation");

        println!("dossier créé : {}", bilan.dossier);
        println!("copiés : {} fichiers, {} Mo", bilan.copies, bilan.octets / 1_000_000);
        println!("échecs : {:?}", bilan.echecs);
        println!("durée : {:?}", depart.elapsed());
    }
}
