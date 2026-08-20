//! Constructeurs de fichiers témoins pour les tests de caractérisation.
//!
//! Les CR3 réels pèsent 518 Mo : impossible de les versionner. Ces
//! constructeurs fabriquent à la place des conteneurs de quelques centaines
//! d'octets, dont chaque champ est copié de la structure relevée sur un
//! fichier de Canon R6 Mark II.

// Tous les constructeurs ne servent pas à tous les tests.
#![allow(dead_code)]

/// Une boîte : taille sur quatre octets gros boutien, type sur quatre octets,
/// puis le corps.
pub(crate) fn boite(kind: &[u8; 4], corps: &[u8]) -> Vec<u8> {
    let mut out = ((8 + corps.len()) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(corps);
    out
}

/// Une boîte à taille étendue : taille annoncée à 1, type, puis la vraie
/// taille sur huit octets. C'est ainsi que le boîtier écrit `mdat`.
pub(crate) fn boite_etendue(kind: &[u8; 4], corps: &[u8]) -> Vec<u8> {
    let mut out = 1u32.to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(&((16 + corps.len()) as u64).to_be_bytes());
    out.extend_from_slice(corps);
    out
}

/// En-tête de fichier, recopié d'un CR3 réel : marque « crx », version 1,
/// marques compatibles « crx » et « isom ».
pub(crate) fn ftyp() -> Vec<u8> {
    boite(b"ftyp", b"crx \x00\x00\x00\x01crx isom")
}

/// Table des tailles d'échantillons, une entrée par échantillon.
///
/// Disposition : version et drapeaux (4), `sample_size` à zéro (4),
/// `sample_count` (4), puis une taille sur quatre octets par échantillon.
pub(crate) fn stsz(tailles: &[u32]) -> Vec<u8> {
    let mut corps = vec![0u8; 4];
    corps.extend_from_slice(&0u32.to_be_bytes());
    corps.extend_from_slice(&(tailles.len() as u32).to_be_bytes());
    for t in tailles {
        corps.extend_from_slice(&t.to_be_bytes());
    }
    boite(b"stsz", &corps)
}

/// Variante à taille commune : `sample_size` porte la valeur et la table est
/// absente. Le boîtier l'emploie sur la piste de métadonnées.
pub(crate) fn stsz_uniforme(taille: u32, nombre: u32) -> Vec<u8> {
    let mut corps = vec![0u8; 4];
    corps.extend_from_slice(&taille.to_be_bytes());
    corps.extend_from_slice(&nombre.to_be_bytes());
    boite(b"stsz", &corps)
}

/// Table des positions sur soixante-quatre bits : version et drapeaux (4),
/// `entry_count` (4), puis un offset absolu sur huit octets par entrée.
pub(crate) fn co64(offsets: &[u64]) -> Vec<u8> {
    let mut corps = vec![0u8; 4];
    corps.extend_from_slice(&(offsets.len() as u32).to_be_bytes());
    for o in offsets {
        corps.extend_from_slice(&o.to_be_bytes());
    }
    boite(b"co64", &corps)
}

/// Variante sur trente-deux bits, employée par d'autres conteneurs.
pub(crate) fn stco(offsets: &[u32]) -> Vec<u8> {
    let mut corps = vec![0u8; 4];
    corps.extend_from_slice(&(offsets.len() as u32).to_be_bytes());
    for o in offsets {
        corps.extend_from_slice(&o.to_be_bytes());
    }
    boite(b"stco", &corps)
}

/// Une piste, avec l'empilement de boîtes que le parcours doit traverser.
pub(crate) fn piste(stbl: &[u8]) -> Vec<u8> {
    boite(
        b"trak",
        &boite(b"mdia", &boite(b"minf", &boite(b"stbl", stbl))),
    )
}

/// UUID de l'extension Canon portant les métadonnées et la vignette.
pub(crate) const UUID_CANON: [u8; 16] = [
    0x85, 0xC0, 0xB6, 0x87, 0x82, 0x0F, 0x11, 0xE0, 0x81, 0x11, 0xF4, 0xCE, 0x46, 0x2B, 0x6A, 0x48,
];

/// UUID de l'extension Canon portant l'aperçu écran.
pub(crate) const UUID_PRVW: [u8; 16] = [
    0xEA, 0xF4, 0x2B, 0x5E, 0x1C, 0x98, 0x4B, 0x88, 0xB9, 0xFB, 0xB7, 0xDC, 0x40, 0x6E, 0x4D, 0x16,
];

/// Extension constructeur sans préambule : la première boîte suit l'UUID.
pub(crate) fn uuid_canon(contenu: &[u8]) -> Vec<u8> {
    let mut corps = UUID_CANON.to_vec();
    corps.extend_from_slice(contenu);
    boite(b"uuid", &corps)
}

/// Extension constructeur avec le préambule de huit octets relevé sur un CR3
/// réel, suivi d'une boîte `PRVW`. C'est ce préambule que le recalage doit
/// franchir.
pub(crate) fn uuid_prvw(image: &[u8], largeur: u16, hauteur: u16) -> Vec<u8> {
    let mut prvw = vec![0u8; 4];
    prvw.extend_from_slice(&1u16.to_be_bytes());
    prvw.extend_from_slice(&largeur.to_be_bytes());
    prvw.extend_from_slice(&hauteur.to_be_bytes());
    prvw.extend_from_slice(&1u16.to_be_bytes());
    prvw.extend_from_slice(&(image.len() as u32).to_be_bytes());
    prvw.extend_from_slice(image);

    let mut corps = UUID_PRVW.to_vec();
    corps.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    corps.extend(boite(b"PRVW", &prvw));
    boite(b"uuid", &corps)
}

/// Boîte vignette. Son en-tête n'a pas la même disposition que celui de
/// `PRVW` : la longueur y est sur quatre octets dès le huitième.
pub(crate) fn thmb(image: &[u8], largeur: u16, hauteur: u16) -> Vec<u8> {
    let mut corps = vec![0u8; 4];
    corps.extend_from_slice(&largeur.to_be_bytes());
    corps.extend_from_slice(&hauteur.to_be_bytes());
    corps.extend_from_slice(&(image.len() as u32).to_be_bytes());
    corps.extend_from_slice(&[0, 1, 0, 0]);
    corps.extend_from_slice(image);
    boite(b"THMB", &corps)
}

/// Assemble un CR3 minimal : `ftyp`, `moov`, les boîtes de premier niveau
/// données, puis `mdat` contenant les échantillons bout à bout.
///
/// Les offsets de `co64` sont absolus dans le fichier : on assemble donc deux
/// fois. Le premier passage ne sert qu'à mesurer, la taille des tables ne
/// dépendant pas des valeurs écrites ; le second pose les positions réelles.
pub(crate) fn cr3(
    dans_moov: &[u8],
    apres_moov: &[u8],
    echantillons: &[&[u8]],
    mdat_etendu: bool,
) -> Vec<u8> {
    let entete = ftyp();
    let assembler = |offsets: &[u64]| -> Vec<u8> {
        let mut corps = dans_moov.to_vec();
        for (i, e) in echantillons.iter().enumerate() {
            let mut stbl = co64(&[offsets[i]]);
            stbl.extend(stsz(&[e.len() as u32]));
            corps.extend(piste(&stbl));
        }
        boite(b"moov", &corps)
    };

    let mesure = assembler(&vec![0u64; echantillons.len()]);
    let entete_mdat = if mdat_etendu { 16 } else { 8 };
    let debut = entete.len() + mesure.len() + apres_moov.len() + entete_mdat;

    let mut offsets = Vec::new();
    let mut curseur = debut as u64;
    for e in echantillons {
        offsets.push(curseur);
        curseur += e.len() as u64;
    }

    let moov = assembler(&offsets);
    assert_eq!(moov.len(), mesure.len(), "la mesure doit être stable");

    let mut out = entete;
    out.extend(moov);
    out.extend_from_slice(apres_moov);
    let charge = echantillons.concat();
    out.extend(if mdat_etendu {
        boite_etendue(b"mdat", &charge)
    } else {
        boite(b"mdat", &charge)
    });
    out
}

/// Un JPEG minimal mais réel : début d'image, en-tête de trame de base
/// (précision huit bits, trois composantes), fin d'image. Aucune donnée
/// comprimée : seul l'en-tête est lu.
///
/// Vingt-trois octets. Attention à l'ordre : le SOF déclare la hauteur avant
/// la largeur, l'inverse de ce que la lecture rend.
pub(crate) fn jpeg(largeur: u16, hauteur: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
    out.extend_from_slice(&hauteur.to_be_bytes());
    out.extend_from_slice(&largeur.to_be_bytes());
    out.push(0x03);
    out.extend_from_slice(&[0x01, 0x22, 0x00]);
    out.extend_from_slice(&[0x02, 0x11, 0x01]);
    out.extend_from_slice(&[0x03, 0x11, 0x01]);
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// Un segment quelconque, pour vérifier qu'il est sauté.
pub(crate) fn segment(marqueur: u8, charge: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marqueur];
    out.extend_from_slice(&((2 + charge.len()) as u16).to_be_bytes());
    out.extend_from_slice(charge);
    out
}

/// Début de l'échantillon de la piste du capteur brut d'un CR3 réel : le
/// codec Canon, qui n'est pas du JPEG.
pub(crate) fn capteur_brut(taille: usize) -> Vec<u8> {
    let mut out = vec![0xFF, 0x11, 0x00, 0x10, 0x00, 0xDC, 0x7A, 0x20];
    out.resize(taille, 0x5A);
    out
}

pub(crate) const TIFF_ASCII: u16 = 2;
pub(crate) const TIFF_SHORT: u16 = 3;
pub(crate) const TIFF_LONG: u16 = 4;

/// Une entrée d'IFD : étiquette (2), type (2), nombre (4), valeur ou
/// pointeur (4). Douze octets, petit boutien.
pub(crate) fn entree(etiquette: u16, genre: u16, nombre: u32, valeur: u32) -> Vec<u8> {
    let mut out = etiquette.to_le_bytes().to_vec();
    out.extend_from_slice(&genre.to_le_bytes());
    out.extend_from_slice(&nombre.to_le_bytes());
    out.extend_from_slice(&valeur.to_le_bytes());
    out
}

/// Un IFD : le nombre d'entrées, les entrées, puis l'offset du suivant.
pub(crate) fn ifd(entrees: &[Vec<u8>], suivant: u32) -> Vec<u8> {
    let mut out = (entrees.len() as u16).to_le_bytes().to_vec();
    for e in entrees {
        out.extend_from_slice(e);
    }
    out.extend_from_slice(&suivant.to_le_bytes());
    out
}

/// En-tête TIFF petit boutien : « II », 0x2A, puis l'offset du premier IFD.
pub(crate) fn tiff(premier_ifd: u32) -> Vec<u8> {
    let mut out = b"II\x2A\x00".to_vec();
    out.extend_from_slice(&premier_ifd.to_le_bytes());
    out
}

/// Le bloc autofocus tel que l'étiquette 0x0026 le présente : des entiers
/// seize bits, les positions comptées depuis le centre de l'image, l'axe
/// vertical orienté vers le haut.
pub(crate) struct AfInfo2 {
    /// Dimensions du cadre de référence, en pixels.
    pub(crate) cadre: (i16, i16),
    /// Une zone par élément : abscisse, ordonnée, largeur, hauteur.
    pub(crate) zones: Vec<(i16, i16, i16, i16)>,
    /// Masque d'accroche, un mot de seize bits par groupe de seize zones.
    pub(crate) accroches: Vec<u16>,
    /// Zones réellement actives, en tête de liste.
    pub(crate) valides: i16,
}

pub(crate) fn afinfo2(info: &AfInfo2) -> Vec<u8> {
    let points = info.zones.len();
    let mut mots: Vec<i16> = vec![
        0,            // taille du bloc, non lue
        9,            // mode autofocus, non lu
        points as i16,
        info.valides,
        info.cadre.0, // dimensions du capteur, non lues
        info.cadre.1,
        info.cadre.0, // cadre de référence des positions
        info.cadre.1,
    ];
    mots.extend(info.zones.iter().map(|z| z.2));
    mots.extend(info.zones.iter().map(|z| z.3));
    mots.extend(info.zones.iter().map(|z| z.0));
    mots.extend(info.zones.iter().map(|z| z.1));
    for mot in &info.accroches {
        mots.push(*mot as i16);
    }
    mots.iter().flat_map(|m| m.to_le_bytes()).collect()
}

/// Les notes constructeur, présentées comme un TIFF autonome portant le seul
/// bloc que la lecture du collimateur consulte.
pub(crate) fn cmt3(bloc: &[u8]) -> Vec<u8> {
    let debut_ifd = 8u32;
    let taille_ifd = ifd(&[entree(0x0026, TIFF_SHORT, 0, 0)], 0).len() as u32;
    let debut_bloc = debut_ifd + taille_ifd;
    let mut out = tiff(debut_ifd);
    out.extend(ifd(
        &[entree(0x0026, TIFF_SHORT, (bloc.len() / 2) as u32, debut_bloc)],
        0,
    ));
    out.extend_from_slice(bloc);
    out
}

/// Un bloc `CMT2` portant l'instant de la prise de vue, et le boîtier qui l'a
/// produit lorsqu'on veut distinguer deux appareils.
///
/// Les valeurs de plus de quatre octets sont déportées après les entrées, à une
/// position comptée depuis le début du bloc — la confusion avec une position
/// dans le fichier est justement ce que les vérifications traquent. La fraction
/// de seconde, plus courte, tient dans l'entrée elle-même.
pub(crate) fn cmt2(date: &str, fraction: &str, serie: Option<&str>) -> Vec<u8> {
    const DATE_ORIGINE: u16 = 0x9003;
    const FRACTION: u16 = 0x9291;
    const NUMERO_DE_SERIE: u16 = 0xA431;

    let mut horodatage = date.as_bytes().to_vec();
    horodatage.push(0);
    let mut brefs = fraction.as_bytes().to_vec();
    brefs.push(0);
    let numero = serie.map(|s| {
        let mut octets = s.as_bytes().to_vec();
        octets.push(0);
        octets
    });

    let nombre = 2 + usize::from(numero.is_some());
    let debut_ifd = 8u32;
    let taille_ifd = (2 + nombre * 12 + 4) as u32;
    let tas = debut_ifd + taille_ifd;

    let mut en_ligne = [0u8; 4];
    let pris = brefs.len().min(4);
    en_ligne[..pris].copy_from_slice(&brefs[..pris]);

    // Les étiquettes se suivent dans l'ordre croissant, comme l'exige un IFD.
    let mut entrees = vec![
        entree(DATE_ORIGINE, TIFF_ASCII, horodatage.len() as u32, tas),
        entree(FRACTION, TIFF_ASCII, brefs.len() as u32, u32::from_le_bytes(en_ligne)),
    ];
    if let Some(octets) = &numero {
        entrees.push(entree(
            NUMERO_DE_SERIE,
            TIFF_ASCII,
            octets.len() as u32,
            tas + horodatage.len() as u32,
        ));
    }

    let mut out = tiff(debut_ifd);
    out.extend(ifd(&entrees, 0));
    out.extend_from_slice(&horodatage);
    if let Some(octets) = &numero {
        out.extend_from_slice(octets);
    }
    out
}

/// Un CR3 minimal dont on connaît l'instant de prise de vue.
pub(crate) fn cr3_date(date: &str, fraction: &str) -> Vec<u8> {
    cr3_date_boitier(date, fraction, None)
}

/// Le même, attribué à un boîtier donné.
pub(crate) fn cr3_date_boitier(date: &str, fraction: &str, serie: Option<&str>) -> Vec<u8> {
    let bloc = boite(b"CMT2", &cmt2(date, fraction, serie));
    cr3(&uuid_canon(&bloc), &[], &[], false)
}

