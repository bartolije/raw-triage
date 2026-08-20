//! Lecture du collimateur autofocus enregistré par le boîtier.
//!
//! Quand le suivi de l'œil est actif, le boîtier note dans le fichier où il a
//! fait la mise au point. Restituer cette zone évite de chercher le sujet à la
//! main dans l'image : on peut y amener le zoom directement, ce qui change tout
//! au long télé où le sujet occupe une petite part du cadre.
//!
//! Attention à ce que cette information dit — et ne dit pas : elle indique où
//! le boîtier a *visé*, pas si la photo est *nette*. Une image peut avoir l'œil
//! pile sous le collimateur et rester floue de bougé. C'est un point de départ
//! pour le regard, pas un verdict.

use crate::conteneur::{boites, entete_tiff, Repertoire, Vue};

/// Une zone autofocus, exprimée en fractions de l'image pour rester valable
/// quelle que soit la taille de l'aperçu affiché.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct AfPoint {
    /// Centre de la zone, entre 0 et 1 depuis le coin haut-gauche.
    pub x: f32,
    pub y: f32,
    /// Dimensions de la zone, en fractions de l'image.
    pub width: f32,
    pub height: f32,
    /// Le boîtier a signalé cette zone comme ayant accroché.
    pub in_focus: bool,
}

/// Les zones autofocus actives d'un RAW, ou une liste vide si le fichier n'en
/// contient pas.

pub fn af_points(data: &[u8]) -> Vec<AfPoint> {
    let vue = Vue::sur(data);
    let Some((offset, len)) = trouver_notes_canon(vue) else { return Vec::new() };
    let Some(notes) = vue.tranche(offset, len) else { return Vec::new() };
    lire_af_info(notes).unwrap_or_default()
}

const TAG_AF_INFO2: u16 = 0x0026;

/// Repère la boîte `CMT3`, qui contient les notes Canon sous forme de fichier
/// TIFF autonome. Le parcours reste réduit à ce chemin — `moov` puis
/// l'extension constructeur — parce que c'est le seul endroit où elle vit.
fn trouver_notes_canon(vue: Vue) -> Option<(usize, usize)> {
    fn descendre(vue: Vue, debut: usize, fin: usize, profondeur: u32) -> Option<(usize, usize)> {
        if profondeur > 4 { return None; }
        for boite in boites(vue, debut, fin) {
            if boite.genre == *b"CMT3" { return Some((boite.contenu, boite.longueur())); }
            if boite.genre == *b"moov" {
                if let Some(trouve) = descendre(vue, boite.contenu, boite.fin, profondeur + 1) {
                    return Some(trouve);
                }
            }
            if boite.genre == *b"uuid" && boite.contenu + 16 <= fin {
                if let Some(trouve) = descendre(vue, boite.contenu + 16, boite.fin, profondeur + 1) {
                    return Some(trouve);
                }
            }
        }
        None
    }
    descendre(vue, 0, vue.len(), 0)
}

fn lire_af_info(notes: &[u8]) -> Option<Vec<AfPoint>> {
    let vue = Vue::sur(notes);
    let (ordre, premier) = entete_tiff(vue)?;
    let repertoire = Repertoire::a(vue, ordre, premier)?;
    let entree = repertoire.entrees().find(|e| e.etiquette == TAG_AF_INFO2)?;

    let nombre = entree.nombre as usize;
    let bloc = entree.valeur_a(vue, ordre)?;
    // Les valeurs sont des entiers 16 bits ; positions et tailles se lisent en
    // signé, les positions étant comptées depuis le centre de l'image.
    let valeur = |rang: usize| -> Option<i32> {
        if rang >= nombre { return None; }
        Some(vue.u16(bloc + rang * 2, ordre)? as i16 as i32)
    };

    let points = valeur(2)? as usize;
    let valides = valeur(3)? as usize;
    let largeur_cadre = valeur(6)? as f32;
    let hauteur_cadre = valeur(7)? as f32;
    if valides == 0 || points == 0 || largeur_cadre <= 0.0 || hauteur_cadre <= 0.0 {
        return Some(Vec::new());
    }

    // Quatre tableaux consécutifs de `points` entrées, dans cet ordre.
    let largeurs = 8;
    let hauteurs = largeurs + points;
    let xs = hauteurs + points;
    let ys = xs + points;
    let masque = ys + points;

    let mut trouves = Vec::new();
    for p in 0..valides.min(points) {
        let (Some(x), Some(y), Some(w), Some(h)) =
            (valeur(xs + p), valeur(ys + p), valeur(largeurs + p), valeur(hauteurs + p))
        else { break };

        // Un mot de seize bits par groupe de seize zones.
        let in_focus = valeur(masque + p / 16).map(|mot| mot & (1 << (p % 16)) != 0).unwrap_or(false);

        trouves.push(AfPoint {
            // L'origine est au centre de l'image, l'axe vertical orienté vers le
            // haut — l'inverse des coordonnées d'affichage.
            x: (largeur_cadre / 2.0 + x as f32) / largeur_cadre,
            y: (hauteur_cadre / 2.0 - y as f32) / hauteur_cadre,
            width: w as f32 / largeur_cadre,
            height: h as f32 / hauteur_cadre,
            in_focus,
        });
    }
    Some(trouves)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::echantillons::*;
    use crate::extract::previews;

    fn proche(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    fn cr3_avec_collimateur(info: &AfInfo2) -> Vec<u8> {
        let notes = boite(b"CMT3", &cmt3(&afinfo2(info)));
        cr3(&uuid_canon(&notes), &[], &[], false)
    }

    #[test]
    fn les_positions_deviennent_des_fractions_axe_vertical_inverse() {
        // Valeurs relevées sur 3E7A4021.CR3, confirmées par exiftool :
        // AFArea X=431 Y=161 L=318 H=319, cadre 6000x4000, accroché.
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (6000, 4000),
            zones: vec![(431, 161, 318, 319)],
            accroches: vec![1],
            valides: 1,
        });
        let zones = af_points(&f);
        assert_eq!(zones.len(), 1);
        let z = zones[0];
        assert!(proche(z.x, 0.5718333), "x = {}", z.x);
        assert!(proche(z.y, 0.459750), "y = {}", z.y);
        assert!(proche(z.width, 0.053), "largeur = {}", z.width);
        assert!(proche(z.height, 0.079750), "hauteur = {}", z.height);
        assert!(z.in_focus);
    }

    #[test]
    fn une_ordonnee_positive_remonte_dans_limage() {
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (6000, 4000),
            zones: vec![(0, 1000, 100, 100)],
            accroches: vec![0],
            valides: 1,
        });
        let z = af_points(&f)[0];
        assert!(proche(z.x, 0.5), "le centre reste au centre en abscisse");
        assert!(proche(z.y, 0.25), "y = {} : une ordonnée positive doit monter", z.y);
    }

    #[test]
    fn le_drapeau_daccroche_vient_du_masque_de_bits() {
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (6000, 4000),
            zones: vec![(-100, 0, 10, 10), (0, 0, 10, 10), (100, 0, 10, 10)],
            accroches: vec![0b101],
            valides: 3,
        });
        let etats: Vec<bool> = af_points(&f).iter().map(|z| z.in_focus).collect();
        assert_eq!(etats, vec![true, false, true]);
    }

    #[test]
    fn le_masque_change_de_mot_apres_seize_zones() {
        // Cas réel : les échantillons de R6 Mark II déclarent jusqu'à 651
        // zones actives, soit quarante-et-un mots de masque.
        let zones: Vec<(i16, i16, i16, i16)> = (0..17).map(|i| (i, 0, 10, 10)).collect();
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (6000, 4000),
            zones,
            accroches: vec![0x0000, 0x0001],
            valides: 17,
        });
        let etats: Vec<bool> = af_points(&f).iter().map(|z| z.in_focus).collect();
        assert_eq!(etats.len(), 17);
        assert!(!etats[..16].iter().any(|e| *e), "premier mot à zéro");
        assert!(etats[16], "la dix-septième zone lit le second mot");
    }

    #[test]
    fn aucune_zone_active_donne_une_liste_vide() {
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (6000, 4000),
            zones: vec![(0, 0, 10, 10)],
            accroches: vec![0],
            valides: 0,
        });
        assert!(af_points(&f).is_empty());
    }

    #[test]
    fn un_cadre_de_dimension_nulle_est_refuse() {
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (0, 4000),
            zones: vec![(0, 0, 10, 10)],
            accroches: vec![1],
            valides: 1,
        });
        assert!(af_points(&f).is_empty());
    }

    #[test]
    fn sans_notes_canon_la_liste_est_vide() {
        let f = cr3(&[], &[], &[&jpeg(1620, 1080)], false);
        assert!(af_points(&f).is_empty());
        assert_eq!(previews(&f).len(), 1, "le fichier reste par ailleurs lisible");
    }

    #[test]
    fn un_bloc_autofocus_tronque_ne_panique_pas() {
        let f = cr3_avec_collimateur(&AfInfo2 {
            cadre: (6000, 4000),
            zones: vec![(431, 161, 318, 319)],
            accroches: vec![1],
            valides: 1,
        });
        for n in 0..f.len() {
            let _ = af_points(&f[..n]);
        }
    }

    #[test]
    fn une_boite_cmt3_de_premier_niveau_est_trouvee() {
        // La docstring du module annonce un parcours réduit à `moov` puis
        // l'extension constructeur. Le code, lui, reconnaît `CMT3` à tous
        // les niveaux : c'est ce comportement qu'on verrouille.
        let notes = boite(
            b"CMT3",
            &cmt3(&afinfo2(&AfInfo2 {
                cadre: (6000, 4000),
                zones: vec![(431, 161, 318, 319)],
                accroches: vec![1],
                valides: 1,
            })),
        );
        let mut f = ftyp();
        f.extend(notes);
        assert_eq!(af_points(&f).len(), 1);
    }
}
