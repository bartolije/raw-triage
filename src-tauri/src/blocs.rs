//! Les blocs de métadonnées d'un CR3.
//!
//! Le boîtier range ce qu'il sait de la photo dans quatre boîtes voisines du
//! conteneur, chacune étant un fichier TIFF complet et autonome : l'identité
//! de l'appareil, les conditions de prise de vue, les notes du constructeur,
//! la position. Ce module les retrouve et donne de quoi y lire une étiquette
//! sans manipuler d'octets.
//!
//! Deux particularités de ces répertoires, vérifiées sur les fichiers de
//! Canon R6 et R6 Mark II, expliquent la forme d'ici :
//!
//! * ils sont **plats** — aucun renvoi vers un sous-répertoire Exif ou GPS,
//!   contrairement à ce qu'un TIFF ordinaire pratique. Suivre ces renvois
//!   reviendrait à chercher des pointeurs qui n'existent pas ;
//! * les positions qu'ils contiennent se comptent depuis **le début du bloc**,
//!   jamais depuis le début du fichier. Les confondre ferait lire des octets
//!   pris au hasard dans les données du capteur, sans erreur ni interruption :
//!   seulement des valeurs fausses.

use crate::conteneur::{boites, entete_tiff, Entree, Ordre, Repertoire, Vue};

/// L'un des blocs de métadonnées.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bloc {
    /// Identité de l'appareil : marque, modèle, orientation.
    Cmt1,
    /// Prise de vue : date, exposition, objectif.
    Cmt2,
    /// Notes du constructeur, dont le collimateur autofocus.
    Cmt3,
    /// Position.
    Cmt4,
}

impl Bloc {
    fn etiquette(self) -> [u8; 4] {
        match self {
            Bloc::Cmt1 => *b"CMT1",
            Bloc::Cmt2 => *b"CMT2",
            Bloc::Cmt3 => *b"CMT3",
            Bloc::Cmt4 => *b"CMT4",
        }
    }
}

/// Retrouve le contenu d'un bloc dans le conteneur.
///
/// La descente se limite au chemin où ces boîtes vivent — le film, puis
/// l'extension du constructeur — au lieu de fouiller le fichier entier.
pub fn corps_du_bloc(data: &[u8], vise: Bloc) -> Option<&[u8]> {
    fn descendre(vue: Vue, debut: usize, fin: usize, vise: [u8; 4], profondeur: u32) -> Option<(usize, usize)> {
        if profondeur > 4 {
            return None;
        }
        for boite in boites(vue, debut, fin) {
            if boite.genre == vise {
                return Some((boite.contenu, boite.longueur()));
            }
            let descendable = boite.genre == *b"moov";
            // Les extensions du constructeur enrobent leurs boîtes derrière
            // seize octets d'identifiant.
            let saut = if boite.genre == *b"uuid" { 16 } else { 0 };
            if (descendable || saut > 0) && boite.contenu + saut <= boite.fin {
                if let Some(trouve) = descendre(vue, boite.contenu + saut, boite.fin, vise, profondeur + 1) {
                    return Some(trouve);
                }
            }
        }
        None
    }

    let vue = Vue::sur(data);
    let (debut, longueur) = descendre(vue, 0, vue.len(), vise.etiquette(), 0)?;
    vue.tranche(debut, longueur)
}

/// Un répertoire TIFF ouvert, interrogeable par étiquette.
pub struct Tiff<'a> {
    vue: Vue<'a>,
    ordre: Ordre,
    repertoire: Repertoire<'a>,
}

impl<'a> Tiff<'a> {
    /// Ouvre le répertoire porté par un bloc du CR3.
    pub fn dans(data: &'a [u8], bloc: Bloc) -> Option<Self> {
        Self::ouvrir(corps_du_bloc(data, bloc)?)
    }

    pub fn ouvrir(octets: &'a [u8]) -> Option<Self> {
        let vue = Vue::sur(octets);
        let (ordre, premier) = entete_tiff(vue)?;
        Some(Tiff { vue, ordre, repertoire: Repertoire::a(vue, ordre, premier)? })
    }

    fn entree(&self, etiquette: u16) -> Option<Entree> {
        self.repertoire.entrees().find(|e| e.etiquette == etiquette)
    }

    /// Valeur entière d'une étiquette, quel que soit son type de stockage.
    pub fn entier(&self, etiquette: u16) -> Option<u32> {
        self.entree(etiquette)?.entier(self.vue, self.ordre, 0)
    }

    /// Fraction non signée : un numérateur et un dénominateur sur quatre
    /// octets chacun. C'est ainsi que sont notées la pose et l'ouverture.
    pub fn rationnel(&self, etiquette: u16) -> Option<(u32, u32)> {
        self.rationnels(etiquette, 1)?.into_iter().next()
    }

    /// Plusieurs fractions consécutives, comme les trois valeurs d'une
    /// coordonnée : degrés, minutes, secondes.
    pub fn rationnels(&self, etiquette: u16, attendus: usize) -> Option<Vec<(u32, u32)>> {
        let entree = self.entree(etiquette)?;
        if entree.genre != 5 || (entree.nombre as usize) < attendus {
            return None;
        }
        let base = entree.valeur_a(self.vue, self.ordre)?;
        (0..attendus)
            .map(|i| {
                let a = base.checked_add(i.checked_mul(8)?)?;
                Some((self.vue.u32(a, self.ordre)?, self.vue.u32(a + 4, self.ordre)?))
            })
            .collect()
    }

    /// Fraction signée, seule forme capable de porter une correction
    /// d'exposition négative.
    pub fn rationnel_signe(&self, etiquette: u16) -> Option<(i32, i32)> {
        let entree = self.entree(etiquette)?;
        if entree.genre != 10 {
            return None;
        }
        let a = entree.valeur_a(self.vue, self.ordre)?;
        Some((self.vue.u32(a, self.ordre)? as i32, self.vue.u32(a + 4, self.ordre)? as i32))
    }

    /// Chaîne de caractères, débarrassée de son octet de fin et des espaces
    /// dont certains boîtiers complètent le champ.
    pub fn texte(&self, etiquette: u16) -> Option<String> {
        let entree = self.entree(etiquette)?;
        if entree.genre != 2 {
            return None;
        }
        let octets = entree.octets(self.vue, self.ordre)?;
        let utile = octets.split(|o| *o == 0).next()?;
        let texte = String::from_utf8_lossy(utile).trim().to_owned();
        (!texte.is_empty()).then_some(texte)
    }
}
