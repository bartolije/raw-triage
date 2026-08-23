//! Vérification et téléchargement des mises à jour.
//!
//! Tout ici est facultatif : l'application se destine au tri hors connexion,
//! et un échec — pas de réseau, dépôt injoignable, réponse inattendue — ne
//! produit rien, pas même un message. Le réseau n'est sollicité qu'en
//! arrière-plan, jamais sur le chemin du tri.
//!
//! Le téléchargement est fait par l'application, pas par le navigateur. La
//! différence n'est pas cosmétique : un navigateur marque ses téléchargements
//! de l'attribut de quarantaine, et Gatekeeper refuse alors d'ouvrir une
//! application qui n'est pas signée par Apple — il faudrait retirer la marque
//! à la main (`xattr -dr com.apple.quarantine`). Téléchargé ici, le DMG en
//! est exempt : l'installation se résume à le glisser dans Applications.

use std::process::Command;
use tauri::{AppHandle, Emitter, Manager};

/// Dépôt GitHub où les versions sont publiées.
const DEPOT: &str = "bartolije/raw-triage";

/// Délai maximal de la vérification, en secondes.
///
/// Court à dessein : elle ne porte que quelques centaines d'octets, et
/// au-delà c'est qu'il n'y a pas de réseau utilisable.
const DELAI_VERIFICATION: &str = "4";

/// Compare à la dernière version publiée et annonce `maj:disponible`.
///
/// La commande rend la main aussitôt ; sans version plus récente — ou sans
/// réseau — aucun événement n'est émis et l'interface n'affiche rien.
pub fn verifier(app: AppHandle) {
    std::thread::spawn(move || {
        let Some(publiee) = version_publiee() else {
            return;
        };
        let installee = &app.package_info().version;
        let installee = (installee.major, installee.minor, installee.patch);
        if composantes(&publiee).is_some_and(|v| v > installee) {
            let _ = app.emit("maj:disponible", publiee);
        }
    });
}

/// Télécharge le DMG d'une version dans le dossier Téléchargements.
///
/// Annonce `maj:telechargee` avec le chemin du fichier, ou `maj:erreur`.
/// Un fichier laissé incomplet par une coupure est retiré : mieux vaut pas de
/// DMG qu'un DMG tronqué qui semblerait prêt à installer.
pub fn telecharger(app: AppHandle, version: String) {
    std::thread::spawn(move || {
        let Ok(dossier) = app.path().download_dir() else {
            let _ = app.emit("maj:erreur", ());
            return;
        };
        let fichier = format!("RawTriage_{version}_aarch64.dmg");
        let destination = dossier.join(&fichier);
        let url = format!("https://github.com/{DEPOT}/releases/download/v{version}/{fichier}");

        let recupere = Command::new("/usr/bin/curl")
            .args(["--silent", "--location", "--fail"])
            .args(["--connect-timeout", "10", "--max-time", "300"])
            .arg("--output")
            .arg(&destination)
            .arg(&url)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if recupere {
            let _ = app.emit("maj:telechargee", destination.display().to_string());
        } else {
            let _ = std::fs::remove_file(&destination);
            let _ = app.emit("maj:erreur", ());
        }
    });
}

/// Numéro de la dernière version publiée, sans son `v` de tête.
///
/// GitHub répond à `releases/latest` par une redirection vers
/// `releases/tag/v0.4.0` : le numéro se lit dans l'adresse, sans jeton ni
/// quota d'API. `curl` est utilisé plutôt qu'un client HTTP embarqué — il
/// fait partie de macOS, seule plateforme visée, et épargne un arbre de
/// dépendances pour une requête au lancement.
fn version_publiee() -> Option<String> {
    let sortie = Command::new("/usr/bin/curl")
        .args(["--silent", "--max-time", DELAI_VERIFICATION])
        .args(["--output", "/dev/null", "--write-out", "%{redirect_url}"])
        .arg(format!("https://github.com/{DEPOT}/releases/latest"))
        .output()
        .ok()?;
    let adresse = String::from_utf8(sortie.stdout).ok()?;
    let etiquette = adresse.rsplit("/tag/").next().filter(|_| adresse.contains("/tag/"))?;
    let version = etiquette.trim().trim_start_matches('v');
    composantes(version).is_some().then(|| version.to_owned())
}

/// Décompose `majeure.mineure.correctif` pour une comparaison numérique.
///
/// Comparer les chaînes trierait `0.10.0` avant `0.9.0` ; les composantes,
/// non. Toute forme inattendue est écartée plutôt qu'interprétée.
fn composantes(version: &str) -> Option<(u64, u64, u64)> {
    let mut nombres = version.split('.').map(|n| n.parse::<u64>().ok());
    let majeure = nombres.next()??;
    let mineure = nombres.next()??;
    let correctif = nombres.next()??;
    nombres.next().is_none().then_some((majeure, mineure, correctif))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_composantes() {
        assert_eq!(composantes("0.4.0"), Some((0, 4, 0)));
        assert_eq!(composantes("1.12.3"), Some((1, 12, 3)));
    }

    #[test]
    fn ecarte_les_formes_inattendues() {
        assert_eq!(composantes(""), None);
        assert_eq!(composantes("0.4"), None);
        assert_eq!(composantes("0.4.0.1"), None);
        assert_eq!(composantes("abc"), None);
        assert_eq!(composantes("0.4.0-beta"), None);
    }

    #[test]
    fn compare_numeriquement_et_non_par_chaine() {
        assert!(composantes("0.10.0") > composantes("0.9.0"));
        assert!(composantes("1.0.0") > composantes("0.99.99"));
        assert_eq!(composantes("0.4.0"), composantes("0.4.0"));
    }

    /// Interroge réellement GitHub — à lancer à la main : `cargo test -- --ignored`.
    #[test]
    #[ignore = "réseau"]
    fn interroge_le_depot() {
        let version = version_publiee().expect("le dépôt doit annoncer une version");
        assert!(composantes(&version).is_some(), "version illisible : {version}");
    }
}
