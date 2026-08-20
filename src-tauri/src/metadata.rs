//! Données de prise de vue lues dans les blocs de métadonnées d'un CR3.
//!
//! Un CR3 range ses métadonnées dans quatre boîtes voisines, chacune étant un
//! fichier TIFF complet et indépendant : `CMT1` (l'IFD0 : boîtier, orientation),
//! `CMT2` (l'IFD Exif : date, exposition, objectif), `CMT3` (les notes Canon,
//! lues par `afpoint`) et `CMT4` (l'IFD GPS). Il faut donc ouvrir trois blocs
//! pour reconstituer une fiche, et non un seul.
//!
//! **Les fuseaux ne sont pas appliqués.** Le boîtier déclare bien un décalage,
//! mais rien dans le fichier ne dit s'il est juste : sur les photos d'essai il
//! annonce +01:00 un 20 août à Paris, où l'heure légale est +02:00. Convertir
//! en temps universel avec un décalage faux déplacerait la photo d'une heure et
//! entrelacerait deux boîtiers réglés sur la même heure murale. L'horloge lue
//! est donc conservée telle quelle, et le décalage n'est qu'affiché.
//!
//! Tous les champs sont facultatifs. Un boîtier sans géomarquage, une horloge
//! remise à zéro, un objectif qui ne se nomme pas : rien de tout cela ne doit
//! interrompre un tri.

use crate::blocs::{Bloc, Tiff};

/// La fiche de prise de vue telle que l'interface la reçoit.
///
/// Les grandeurs déjà mises en forme traversent en texte : « 1/500 » et
/// « +2/3 EV » sont des conventions photographiques, pas des nombres, et les
/// écrire une seule fois du côté Rust évite d'en tenir une seconde version en
/// TypeScript. Ne restent numériques que les valeurs sur lesquelles
/// l'application calcule — l'instant, qui sert à trier et à grouper — ou
/// compare — la sensibilité, l'orientation.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    /// Centièmes de seconde depuis le 1er janvier 1970, sur l'horloge du
    /// boîtier telle qu'elle a été lue.
    ///
    /// Seule clé de tri et de groupement : un entier se compare et se soustrait
    /// exactement, là où une chaîne demanderait une nouvelle analyse pour
    /// obtenir un écart, et où un composite AAAAMMJJhhmmsscc donnerait des
    /// écarts absurdes au passage de minuit.
    pub instant: Option<i64>,
    /// L'horodatage tel qu'il s'affiche : « 2026-08-20 13:36:17.79 ».
    pub horodatage: Option<String>,
    /// Décalage horaire déclaré par le boîtier, « +01:00 ». Informatif : il
    /// n'entre dans aucun calcul.
    pub decalage: Option<String>,
    pub vitesse: Option<String>,
    pub ouverture: Option<String>,
    pub sensibilite: Option<u32>,
    pub focale: Option<String>,
    pub correction: Option<String>,
    pub objectif: Option<String>,
    /// Numéro de série du boîtier.
    ///
    /// Deux appareils du même modèle portent le même nom : seul ce numéro les
    /// distingue, ce dont dépend le découpage en rafales quand deux boîtiers
    /// suivent la même scène.
    pub serie: Option<String>,
    pub marque: Option<String>,
    pub boitier: Option<String>,
    /// Orientation TIFF brute, de 1 à 8.
    ///
    /// Les aperçus extraits du CR3 sont toujours en paysage et dépourvus de
    /// métadonnées : c'est l'affichage qui doit appliquer cette rotation, sans
    /// quoi une photo verticale paraît couchée.
    pub orientation: Option<u16>,
    pub position: Option<Position>,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Position {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

// --- CMT1, l'IFD0 -----------------------------------------------------------
const MARQUE: u16 = 0x010F;
const MODELE: u16 = 0x0110;
const ORIENTATION: u16 = 0x0112;
const DATE_FICHIER: u16 = 0x0132;

// --- CMT2, l'IFD Exif -------------------------------------------------------
const POSE: u16 = 0x829A;
const DIAPHRAGME: u16 = 0x829D;
const SENSIBILITE: u16 = 0x8827;
const INDICE_RECOMMANDE: u16 = 0x8832;
const DATE_ORIGINE: u16 = 0x9003;
const DATE_NUMERISATION: u16 = 0x9004;
const DECALAGE: u16 = 0x9010;
const DECALAGE_ORIGINE: u16 = 0x9011;
const CORRECTION: u16 = 0x9204;
const FOCALE: u16 = 0x920A;
const FRACTION_ORIGINE: u16 = 0x9291;
const OBJECTIF: u16 = 0xA434;
const NUMERO_DE_SERIE: u16 = 0xA431;

// --- CMT4, l'IFD GPS --------------------------------------------------------
const LATITUDE_HEMISPHERE: u16 = 0x0001;
const LATITUDE: u16 = 0x0002;
const LONGITUDE_HEMISPHERE: u16 = 0x0003;
const LONGITUDE: u16 = 0x0004;
const ALTITUDE_SIGNE: u16 = 0x0005;
const ALTITUDE: u16 = 0x0006;

/// À cette valeur, la sensibilité est saturée et ne veut plus rien dire : la
/// norme Exif demande alors de lire l'indice recommandé, écrit sur 32 bits.
const SENSIBILITE_SATUREE: u32 = 65_535;

impl Metadata {
    /// Lit la fiche d'un RAW projeté en mémoire.
    ///
    /// Les trois blocs tiennent dans les premières dizaines de kilooctets du
    /// fichier : la projection n'en touche que quelques pages, jamais les
    /// mégaoctets de données capteur.
    /// Lit la fiche d'un RAW désigné par son chemin.
    ///
    /// La projection en mémoire ne charge que les pages consultées : les blocs
    /// tiennent dans les premières dizaines de kilooctets, si bien qu'un
    /// fichier de vingt mégaoctets n'en coûte que quelques-uns. Un fichier
    /// illisible rend une fiche vide plutôt qu'une erreur — au recensement,
    /// une photo dont on ne sait rien doit rester dans la liste.
    ///
    /// Sûreté : une modification du fichier par un autre programme pendant la
    /// lecture invaliderait la projection. Le tri opère sur des fichiers que
    /// l'utilisateur vient de copier et que lui seul manipule.
    pub fn lire_fichier(chemin: &std::path::Path) -> Self {
        let Ok(fichier) = std::fs::File::open(chemin) else {
            return Self::default();
        };
        let Ok(projection) = (unsafe { memmap2::Mmap::map(&fichier) }) else {
            return Self::default();
        };
        Self::lire(&projection)
    }

    pub fn lire(data: &[u8]) -> Self {
        let cmt1 = Tiff::dans(data, Bloc::Cmt1);
        let cmt2 = Tiff::dans(data, Bloc::Cmt2);
        let cmt4 = Tiff::dans(data, Bloc::Cmt4);

        let date = cmt2
            .as_ref()
            .and_then(|t| t.texte(DATE_ORIGINE))
            // Un boîtier qui n'écrit pas la date de prise de vue écrit au moins
            // celle de numérisation, puis celle du fichier : sans repli, la
            // photo perdrait sa place dans la chronologie.
            .or_else(|| cmt2.as_ref().and_then(|t| t.texte(DATE_NUMERISATION)))
            .or_else(|| cmt1.as_ref().and_then(|t| t.texte(DATE_FICHIER)));
        let fraction = cmt2.as_ref().and_then(|t| t.texte(FRACTION_ORIGINE));

        Metadata {
            instant: date.as_deref().and_then(|d| instant(d, fraction.as_deref())),
            horodatage: date.as_deref().map(|d| horodatage(d, fraction.as_deref())),
            decalage: cmt2
                .as_ref()
                .and_then(|t| t.texte(DECALAGE_ORIGINE))
                .or_else(|| cmt2.as_ref().and_then(|t| t.texte(DECALAGE))),
            vitesse: cmt2.as_ref().and_then(|t| t.rationnel(POSE)).and_then(vitesse),
            ouverture: cmt2
                .as_ref()
                .and_then(|t| t.rationnel(DIAPHRAGME))
                .and_then(ouverture),
            sensibilite: cmt2
                .as_ref()
                .and_then(|t| t.entier(SENSIBILITE))
                .filter(|iso| *iso < SENSIBILITE_SATUREE)
                .or_else(|| cmt2.as_ref().and_then(|t| t.entier(INDICE_RECOMMANDE))),
            focale: cmt2.as_ref().and_then(|t| t.rationnel(FOCALE)).and_then(focale),
            correction: cmt2
                .as_ref()
                .and_then(|t| t.rationnel_signe(CORRECTION))
                .and_then(correction),
            // Le nom que déclare l'objectif, jamais la table de correspondance
            // du boîtier : celle-ci prend le Sigma 150-600 pour un 70-200.
            objectif: cmt2.as_ref().and_then(|t| t.texte(OBJECTIF)),
            serie: cmt2.as_ref().and_then(|t| t.texte(NUMERO_DE_SERIE)),
            marque: cmt1.as_ref().and_then(|t| t.texte(MARQUE)),
            boitier: cmt1.as_ref().and_then(|t| t.texte(MODELE)),
            orientation: cmt1
                .as_ref()
                .and_then(|t| t.entier(ORIENTATION))
                .filter(|v| (1..=8).contains(v))
                .map(|v| v as u16),
            position: cmt4.as_ref().and_then(position),
        }
    }
}

// ---------------------------------------------------------------------------
// Horodatage
// ---------------------------------------------------------------------------

/// Jours écoulés depuis le 1er janvier 1970 pour une date du calendrier
/// grégorien.
///
/// Le calcul repousse le début d'année au 1er mars : les mois y ont alors une
/// longueur régulière et le jour bissextile tombe en fin de cycle, ce qui rend
/// la formule exacte sans table des mois ni cas particulier pour février.
fn jours_depuis_epoque(annee: i64, mois: i64, jour: i64) -> i64 {
    let annee = annee - if mois <= 2 { 1 } else { 0 };
    let ere = if annee >= 0 { annee } else { annee - 399 } / 400;
    let annee_dans_ere = annee - ere * 400;
    let mois_decale = (mois + 9) % 12;
    let jour_dans_annee = (153 * mois_decale + 2) / 5 + jour - 1;
    let jour_dans_ere =
        annee_dans_ere * 365 + annee_dans_ere / 4 - annee_dans_ere / 100 + jour_dans_annee;
    ere * 146_097 + jour_dans_ere - 719_468
}

fn chiffres(octets: &[u8]) -> Option<i64> {
    if octets.is_empty() || octets.iter().any(|c| !c.is_ascii_digit()) {
        return None;
    }
    std::str::from_utf8(octets).ok()?.parse().ok()
}

/// La fraction de seconde, ramenée en centièmes.
///
/// C'est le NOMBRE de chiffres qui donne l'échelle, jamais la valeur entière
/// seule : « 79 » vaut 79 centièmes, « 01 » en vaut 1, mais « 7 » en vaut 70.
/// Lire cette chaîne comme un entier confondrait 0,01 s et 0,10 s — de quoi
/// disloquer une rafale dont les images sont espacées de 33 centièmes.
fn centiemes(fraction: Option<&str>) -> i64 {
    let Some(fraction) = fraction else { return 0 };
    fraction
        .bytes()
        .filter(u8::is_ascii_digit)
        .take(2)
        .enumerate()
        .map(|(rang, c)| i64::from(c - b'0') * if rang == 0 { 10 } else { 1 })
        .sum()
}

/// Convertit « AAAA:MM:JJ hh:mm:ss » et sa fraction en centièmes depuis 1970.
fn instant(date: &str, fraction: Option<&str>) -> Option<i64> {
    let o = date.as_bytes();
    if o.len() < 19 {
        return None;
    }
    let annee = chiffres(&o[0..4])?;
    let mois = chiffres(&o[5..7])?;
    let jour = chiffres(&o[8..10])?;
    let heure = chiffres(&o[11..13])?;
    let minute = chiffres(&o[14..16])?;
    let seconde = chiffres(&o[17..19])?;
    // Une horloge jamais réglée écrit des zéros : mieux vaut une photo sans
    // date, qui se signalera comme telle, qu'une photo datée de l'an -1 venant
    // se placer en tête du tri.
    if !(1..=12).contains(&mois) || !(1..=31).contains(&jour) {
        return None;
    }
    if heure > 23 || minute > 59 || seconde > 60 {
        return None;
    }
    let secondes =
        jours_depuis_epoque(annee, mois, jour) * 86_400 + heure * 3_600 + minute * 60 + seconde;
    Some(secondes * 100 + centiemes(fraction))
}

/// « 2026-08-20 13:36:17,79 » — l'horloge du boîtier, telle quelle.
fn horodatage(date: &str, fraction: Option<&str>) -> String {
    let lisible = date.replacen(':', "-", 2);
    match fraction {
        Some(f) => format!("{lisible}.{:02}", centiemes(Some(f))),
        None => lisible,
    }
}

// ---------------------------------------------------------------------------
// Mises en forme
// ---------------------------------------------------------------------------

/// Un décimal sans zéro ni séparateur inutiles.
///
/// Le point décimal, malgré l'usage français, parce que c'est la convention de
/// la photographie : le boîtier, les logiciels de développement et les outils
/// de métadonnées écrivent tous « f/6.3 ». Une virgule ferait douter d'une
/// valeur qu'on vient de lire ailleurs.
fn decimale(valeur: f64, precision: usize) -> String {
    format!("{valeur:.precision$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

/// « 1/500 » pour une pose courte, « 0.3 s » sinon.
///
/// Le boîtier n'écrit un numérateur autre que 1 que pour les poses lentes, où
/// la forme 1/x cesse d'avoir un sens photographique.
fn vitesse((num, den): (u32, u32)) -> Option<String> {
    if den == 0 || num == 0 {
        return None;
    }
    if num == 1 && den > 1 {
        return Some(format!("1/{den}"));
    }
    Some(format!("{} s", decimale(f64::from(num) / f64::from(den), 1)))
}

fn ouverture((num, den): (u32, u32)) -> Option<String> {
    if den == 0 {
        return None;
    }
    Some(format!("f/{}", decimale(f64::from(num) / f64::from(den), 1)))
}

fn focale((num, den): (u32, u32)) -> Option<String> {
    if den == 0 {
        return None;
    }
    Some(format!("{} mm", decimale(f64::from(num) / f64::from(den), 1)))
}

/// « +2/3 EV », « -1/3 EV », « +1 1/3 EV », « 0 EV ».
///
/// La correction se règle en tiers ou en demis de diaphragme : la rendre en
/// décimal (« +0.67 ») ne correspondrait à aucune position de la molette.
fn correction((num, den): (i32, i32)) -> Option<String> {
    if den == 0 {
        return None;
    }
    if num == 0 {
        return Some("0 EV".to_owned());
    }
    let signe = if num < 0 { '-' } else { '+' };
    let (num, den) = (num.unsigned_abs(), den.unsigned_abs());
    Some(match (num / den, num % den) {
        (0, reste) => format!("{signe}{reste}/{den} EV"),
        (entier, 0) => format!("{signe}{entier} EV"),
        (entier, reste) => format!("{signe}{entier} {reste}/{den} EV"),
    })
}

// ---------------------------------------------------------------------------
// Position
// ---------------------------------------------------------------------------

/// Degrés décimaux à partir du triplet degrés / minutes / secondes.
fn degres(parts: &[(u32, u32)], hemisphere: Option<&str>) -> Option<f64> {
    let mut valeur = 0.0;
    for (rang, (num, den)) in parts.iter().take(3).enumerate() {
        if *den == 0 {
            continue;
        }
        valeur += f64::from(*num) / f64::from(*den) / 60f64.powi(rang as i32);
    }
    // Le signe vit dans une étiquette séparée : l'ignorer placerait une
    // position au sud ou à l'ouest dans le mauvais hémisphère, ce qu'une carte
    // ne signalera pas — elle affichera simplement un autre continent.
    let negatif = matches!(hemisphere, Some("S") | Some("W"));
    Some(if negatif { -valeur } else { valeur })
}

/// La position, si le boîtier en a écrit une.
///
/// Le bloc `CMT4` existe même sans géomarquage : deux kilooctets y sont
/// réservés d'avance, et il ne porte alors que le numéro de version de la
/// norme. C'est la présence des coordonnées qu'il faut éprouver, jamais celle
/// du bloc.
fn position(gps: &Tiff) -> Option<Position> {
    let latitude = degres(
        &gps.rationnels(LATITUDE, 3)?,
        gps.texte(LATITUDE_HEMISPHERE).as_deref(),
    )?;
    let longitude = degres(
        &gps.rationnels(LONGITUDE, 3)?,
        gps.texte(LONGITUDE_HEMISPHERE).as_deref(),
    )?;
    if !latitude.is_finite() || !longitude.is_finite() {
        return None;
    }
    if latitude.abs() > 90.0 || longitude.abs() > 180.0 {
        return None;
    }
    let altitude = gps.rationnel(ALTITUDE).and_then(|(num, den)| {
        (den != 0).then(|| {
            let metres = f64::from(num) / f64::from(den);
            // 1 signifie « sous le niveau de la mer » : la valeur est un module.
            if gps.entier(ALTITUDE_SIGNE) == Some(1) {
                -metres
            } else {
                metres
            }
        })
    });
    Some(Position { latitude, longitude, altitude })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fabrique un CR3 minimal : `ftyp`, puis `moov` contenant l'extension
    /// constructeur et le bloc demandé.
    ///
    /// Les photos d'essai pèsent trop lourd pour être versionnées ; un conteneur
    /// bâti dans le test décrit exactement ce que le code doit savoir lire, et le
    /// fait tenir en quelques dizaines d'octets.
    fn conteneur(etiquette: &[u8; 4], tiff: &[u8]) -> Vec<u8> {
        let mut bloc = Vec::new();
        bloc.extend_from_slice(&(8u32 + tiff.len() as u32).to_be_bytes());
        bloc.extend_from_slice(etiquette);
        bloc.extend_from_slice(tiff);

        let mut uuid = Vec::new();
        uuid.extend_from_slice(&(24u32 + bloc.len() as u32).to_be_bytes());
        uuid.extend_from_slice(b"uuid");
        uuid.extend_from_slice(&[0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0,
                                 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48]);
        uuid.extend_from_slice(&bloc);

        let mut fichier = Vec::new();
        fichier.extend_from_slice(&12u32.to_be_bytes());
        fichier.extend_from_slice(b"ftypcrx ");
        fichier.extend_from_slice(&(8u32 + uuid.len() as u32).to_be_bytes());
        fichier.extend_from_slice(b"moov");
        fichier.extend_from_slice(&uuid);
        fichier
    }

    /// Un TIFF petit-boutiste d'un seul IFD. Les valeurs de plus de quatre octets
    /// sont rangées après le répertoire, et désignées par une position comptée
    /// depuis l'en-tête — la règle qui casse tout si on la compte depuis le fichier.
    fn tiff(entrees: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let mut t = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
        t.extend_from_slice(&(entrees.len() as u16).to_le_bytes());
        let mut deportees = Vec::new();
        let debut_deportees = 10 + entrees.len() * 12 + 4;
        for (etiquette, genre, compte, valeur) in entrees {
            t.extend_from_slice(&etiquette.to_le_bytes());
            t.extend_from_slice(&genre.to_le_bytes());
            t.extend_from_slice(&compte.to_le_bytes());
            if valeur.len() <= 4 {
                let mut quatre = valeur.clone();
                quatre.resize(4, 0);
                t.extend_from_slice(&quatre);
            } else {
                t.extend_from_slice(&((debut_deportees + deportees.len()) as u32).to_le_bytes());
                deportees.extend_from_slice(valeur);
            }
        }
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(&deportees);
        t
    }

    fn rationnel(num: u32, den: u32) -> Vec<u8> {
        let mut v = num.to_le_bytes().to_vec();
        v.extend_from_slice(&den.to_le_bytes());
        v
    }

    #[test]
    fn lit_une_fiche_complete_dans_cmt2() {
        let cmt2 = tiff(&[
            (0x829A, 5, 1, rationnel(1, 500)),
            (0x829D, 5, 1, rationnel(63, 10)),
            (0x8827, 3, 1, 25600u16.to_le_bytes().to_vec()),
            (0x9003, 2, 20, b"2026:08:20 13:36:17\0".to_vec()),
            (0x9011, 2, 7, b"+01:00\0".to_vec()),
            (0x9204, 10, 1, rationnel(2, 3)),
            (0x920A, 5, 1, rationnel(150, 1)),
            (0x9291, 2, 3, b"79\0".to_vec()),
            (0xA434, 2, 6, b"Sigma\0".to_vec()),
        ]);
        let m = Metadata::lire(&conteneur(b"CMT2", &cmt2));

        assert_eq!(m.vitesse.as_deref(), Some("1/500"));
        assert_eq!(m.ouverture.as_deref(), Some("f/6.3"));
        assert_eq!(m.sensibilite, Some(25600));
        assert_eq!(m.focale.as_deref(), Some("150 mm"));
        assert_eq!(m.correction.as_deref(), Some("+2/3 EV"));
        assert_eq!(m.objectif.as_deref(), Some("Sigma"));
        assert_eq!(m.decalage.as_deref(), Some("+01:00"));
        assert_eq!(m.horodatage.as_deref(), Some("2026-08-20 13:36:17.79"));
        assert_eq!(m.instant, Some(178_723_297_779));
    }

    #[test]
    fn lorientation_vient_de_cmt1_pas_de_cmt2() {
        let cmt1 = tiff(&[
            (0x010F, 2, 6, b"Canon\0".to_vec()),
            (0x0110, 2, 15, b"Canon EOS R6m2\0".to_vec()),
            (0x0112, 3, 1, 8u16.to_le_bytes().to_vec()),
        ]);
        let m = Metadata::lire(&conteneur(b"CMT1", &cmt1));
        assert_eq!(m.orientation, Some(8));
        assert_eq!(m.boitier.as_deref(), Some("Canon EOS R6m2"));
        assert_eq!(m.marque.as_deref(), Some("Canon"));
    }

    #[test]
    fn un_bloc_gps_sans_coordonnees_ne_donne_pas_de_position() {
        // Le boîtier réserve le bloc avant que le géomarquage ne soit actif :
        // sa seule présence ne prouve rien.
        let cmt4 = tiff(&[(0x0000, 1, 4, vec![2, 3, 0, 0])]);
        assert_eq!(Metadata::lire(&conteneur(b"CMT4", &cmt4)).position, None);
    }

    #[test]
    fn une_position_au_sud_et_a_louest_est_negative() {
        let mut latitude = rationnel(2, 1);
        latitude.extend(rationnel(30, 1));
        latitude.extend(rationnel(0, 1));
        let mut longitude = rationnel(1, 1);
        longitude.extend(rationnel(0, 1));
        longitude.extend(rationnel(3600, 100));
        let cmt4 = tiff(&[
            (0x0001, 2, 2, b"S\0".to_vec()),
            (0x0002, 5, 3, latitude),
            (0x0003, 2, 2, b"W\0".to_vec()),
            (0x0004, 5, 3, longitude),
        ]);
        let position = Metadata::lire(&conteneur(b"CMT4", &cmt4)).position.unwrap();
        assert!((position.latitude + 2.5).abs() < 1e-9);
        assert!((position.longitude + 1.01).abs() < 1e-9);
    }

    #[test]
    fn la_fraction_de_seconde_se_lit_par_son_nombre_de_chiffres() {
        // « 01 » vaut un centième et non un dixième : sur une rafale espacée de
        // 33 centièmes, cette confusion suffit à mélanger l'ordre des images.
        assert_eq!(centiemes(Some("79")), 79);
        assert_eq!(centiemes(Some("01")), 1);
        assert_eq!(centiemes(Some("7")), 70);
        assert_eq!(centiemes(Some("790")), 79);
        assert_eq!(centiemes(Some("")), 0);
        assert_eq!(centiemes(None), 0);
    }

    #[test]
    fn les_ecarts_restent_justes_au_passage_de_minuit() {
        let avant = instant("2026:08:20 23:59:59", Some("90")).unwrap();
        let apres = instant("2026:08:21 00:00:00", Some("10")).unwrap();
        assert_eq!(apres - avant, 20);
    }

    #[test]
    fn le_calendrier_gregorien_est_exact_sur_les_annees_seculaires() {
        assert_eq!(jours_depuis_epoque(1970, 1, 1), 0);
        assert_eq!(jours_depuis_epoque(2000, 3, 1), 11017); // 2000 est bissextile
        assert_eq!(jours_depuis_epoque(1900, 3, 1), -25508); // 1900 ne l'est pas
        assert_eq!(jours_depuis_epoque(2026, 8, 20), 20685);
    }

    #[test]
    fn une_horloge_jamais_reglee_ne_produit_pas_de_date() {
        assert_eq!(instant("0000:00:00 00:00:00", None), None);
        assert_eq!(instant("2026:08:20", None), None);
        assert_eq!(instant("", None), None);
    }

    #[test]
    fn les_poses_lentes_ne_sont_pas_ecrites_en_fraction() {
        assert_eq!(vitesse((1, 500)).as_deref(), Some("1/500"));
        assert_eq!(vitesse((3, 10)).as_deref(), Some("0.3 s"));
        assert_eq!(vitesse((1, 1)).as_deref(), Some("1 s"));
        assert_eq!(vitesse((30, 1)).as_deref(), Some("30 s"));
        assert_eq!(vitesse((1, 0)), None);
    }

    #[test]
    fn la_correction_dexposition_garde_sa_forme_fractionnaire() {
        assert_eq!(correction((2, 3)).as_deref(), Some("+2/3 EV"));
        assert_eq!(correction((-1, 3)).as_deref(), Some("-1/3 EV"));
        assert_eq!(correction((4, 3)).as_deref(), Some("+1 1/3 EV"));
        assert_eq!(correction((0, 1)).as_deref(), Some("0 EV"));
        assert_eq!(correction((-2, 1)).as_deref(), Some("-2 EV"));
    }

    #[test]
    fn une_sensibilite_saturee_bascule_sur_lindice_recommande() {
        let cmt2 = tiff(&[
            (0x8827, 3, 1, 65535u16.to_le_bytes().to_vec()),
            (0x8832, 4, 1, 204800u32.to_le_bytes().to_vec()),
        ]);
        assert_eq!(Metadata::lire(&conteneur(b"CMT2", &cmt2)).sensibilite, Some(204_800));
    }

    #[test]
    fn un_fichier_tronque_ou_vide_ne_panique_pas() {
        assert_eq!(Metadata::lire(&[]), Metadata::default());
        assert_eq!(Metadata::lire(&[0xFF; 64]), Metadata::default());
        let complet = conteneur(b"CMT2", &tiff(&[(0x9003, 2, 20, b"2026:08:20 13:36:17\0".to_vec())]));
        for coupe in 0..complet.len() {
            let _ = Metadata::lire(&complet[..coupe]);
        }
    }
    /// Dossier de CR3 réels, s'il est présent : les fichiers pèsent plus de
    /// cinq cents mégaoctets et ne peuvent pas être versionnés, mais quand ils
    /// sont là, rien ne vaut de relire de vrais octets.
    fn photos_reelles() -> Option<std::path::PathBuf> {
        let dossier = match std::env::var("RAW_TRIAGE_PHOTOS_TEST") {
            Ok(chemin) => std::path::PathBuf::from(chemin),
            Err(_) => std::path::PathBuf::from(std::env::var("HOME").ok()?)
                .join("Downloads/Extractions/r6m2"),
        };
        dossier.is_dir().then_some(dossier)
    }

    #[test]
    fn une_photo_reelle_livre_sa_fiche() {
        let Some(dossier) = photos_reelles() else {
            eprintln!("dossier de photos réelles absent : vérification ignorée");
            return;
        };
        let chemin = dossier.join("3E7A4020.CR3");
        if !chemin.is_file() {
            eprintln!("photo témoin absente : vérification ignorée");
            return;
        }
        let data = std::fs::read(&chemin).expect("lecture");
        let fiche = Metadata::lire(&data);

        assert_eq!(fiche.boitier.as_deref(), Some("Canon EOS R6m2"));
        assert_eq!(fiche.marque.as_deref(), Some("Canon"));
        assert_eq!(fiche.vitesse.as_deref(), Some("1/500"));
        assert_eq!(fiche.ouverture.as_deref(), Some("f/6.3"));
        assert_eq!(fiche.sensibilite, Some(25600));
        assert_eq!(fiche.focale.as_deref(), Some("150 mm"));
        assert_eq!(fiche.decalage.as_deref(), Some("+01:00"));
        assert_eq!(fiche.orientation, Some(1));
        assert_eq!(fiche.serie.as_deref(), Some("403022001227"));
        assert_eq!(
            fiche.objectif.as_deref(),
            Some("150-600mm F5-6.3 DG OS HSM | Contemporary 015"),
            "le nom déclaré par l'objectif, non la table du boîtier"
        );
        // Le géomarquage n'était pas actif : le bloc existe, mais vide.
        assert!(fiche.position.is_none(), "aucune position attendue");
        assert!(fiche.instant.is_some(), "instant lisible attendu");
        eprintln!("fiche réelle : {:?}", fiche.horodatage);
    }

}
