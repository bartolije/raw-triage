//! Extraction des aperçus JPEG déjà contenus dans les fichiers RAW.
//!
//! Un RAW n'est pas qu'un capteur brut : le boîtier y écrit aussi plusieurs
//! images JPEG déjà développées — une vignette, un aperçu écran, et sur les
//! boîtiers récents un JPEG pleine résolution. Les réutiliser évite tout
//! dématriçage : on renvoie les octets tels quels au WebView, qui les décode
//! en natif. C'est ce qui rend le tri instantané.
//!
//! Deux familles de conteneurs sont gérées :
//!   * ISO BMFF — Canon CR3 (les mêmes boîtes qu'un MP4)
//!   * TIFF     — Canon CR2, Sony ARW, Nikon NEF, Adobe DNG…

/// Un aperçu repéré dans le fichier, décrit par sa position plutôt que par ses
/// octets : on peut ainsi le mémoriser sans retenir le fichier en mémoire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewRef {
    pub offset: usize,
    pub len: usize,
    pub width: u32,
    pub height: u32,
}

impl PreviewRef {
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Les octets JPEG correspondants, à condition que la tranche tienne dans
    /// le fichier fourni.
    pub fn slice<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        data.get(self.offset..self.offset.checked_add(self.len)?)
    }
}

/// Tous les aperçus d'un RAW, du plus grand au plus petit.
///
/// L'ordre est ce qui permet à l'appelant de choisir : le premier pour un zoom
/// à 100 %, le dernier pour une vignette de film strip.
pub fn previews(data: &[u8]) -> Vec<PreviewRef> {
    let mut found = Vec::new();

    if is_bmff(data) {
        walk_bmff(data, 0, data.len(), 0, &mut found);
    } else if tiff_byte_order(data).is_some() {
        walk_tiff(data, &mut found);
    }

    // Un même JPEG peut être atteint par deux chemins (une piste et une boîte
    // d'aperçu qui pointent au même endroit) : on ne le garde qu'une fois.
    found.sort_unstable_by_key(|p| (std::cmp::Reverse(p.pixels()), p.offset));
    found.dedup_by_key(|p| p.offset);
    found
}

/// Retient une tranche si elle contient réellement un JPEG dont on sait lire
/// les dimensions — le seul moyen fiable de ne pas proposer une image que le
/// WebView refusera d'afficher.
fn consider(data: &[u8], offset: usize, len: usize, out: &mut Vec<PreviewRef>) {
    if len < 4 {
        return;
    }
    let Some(buf) = data.get(offset..offset.saturating_add(len)) else {
        return;
    };
    if let Some((width, height)) = jpeg_dimensions(buf) {
        out.push(PreviewRef { offset, len, width, height });
    }
}

// ---------------------------------------------------------------------------
// ISO BMFF (CR3)
// ---------------------------------------------------------------------------

fn is_bmff(data: &[u8]) -> bool {
    // Un fichier BMFF ouvre sur une boîte `ftyp`.
    data.len() > 12 && &data[4..8] == b"ftyp"
}

/// Boîtes dont le contenu est lui-même une suite de boîtes.
const BMFF_CONTAINERS: [&[u8; 4]; 7] =
    [b"moov", b"trak", b"mdia", b"minf", b"dinf", b"edts", b"mvex"];

/// Nombre d'echantillons examines par piste. Les pistes d'un RAW n'en portent
/// qu'un seul ; la borne protege des fichiers malformes annoncant des milliers
/// d'entrees.
const MAX_SAMPLES: usize = 16;

/// Vérifie qu'une position porte bien l'en-tête d'une boîte : taille cohérente
/// avec l'espace restant, et type composé de caractères imprimables.
fn plausible_box_at(data: &[u8], pos: usize, end: usize) -> bool {
    if pos + 8 > end {
        return false;
    }
    let size = read_u32_be(data, pos) as usize;
    let fits = size == 1 || (size >= 8 && pos + size <= end);
    let named = data[pos + 4..pos + 8]
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || *c == b' ');
    fits && named
}

/// Parcourt récursivement les boîtes en collectant les JPEG rencontrés.
///
/// `depth` borne la descente : un fichier corrompu ne doit pas faire boucler
/// l'extraction indéfiniment.
fn walk_bmff(data: &[u8], start: usize, end: usize, depth: u32, out: &mut Vec<PreviewRef>) {
    if depth > 8 {
        return;
    }
    let mut pos = start;

    while pos + 8 <= end {
        let size32 = read_u32_be(data, pos) as usize;
        let kind: [u8; 4] = match data.get(pos + 4..pos + 8) {
            Some(s) => s.try_into().unwrap(),
            None => return,
        };

        // Trois encodages de taille : étendue (1), « jusqu'à la fin » (0), directe.
        let (header, box_size) = match size32 {
            1 => {
                if pos + 16 > end {
                    return;
                }
                (16, read_u64_be(data, pos + 8) as usize)
            }
            0 => (8, end - pos),
            n => (8, n),
        };

        if box_size < header || pos + box_size > end {
            return; // taille incohérente : on arrête cette branche
        }

        let body = pos + header;
        let body_end = pos + box_size;

        if BMFF_CONTAINERS.contains(&&kind) {
            walk_bmff(data, body, body_end, depth + 1, out);
        } else if &kind == b"uuid" {
            // Les extensions constructeur (dont celles de Canon) enrobent leurs
            // boîtes derrière un UUID de 16 octets — parfois suivi d'un
            // préambule non standard. On se recale sur la première boîte
            // crédible, ce qui évite aussi de descendre dans les extensions
            // qui ne contiennent pas de boîtes du tout.
            let inner = body + 16;
            if inner < body_end {
                let aligned = if plausible_box_at(data, inner, body_end) {
                    Some(inner)
                } else if plausible_box_at(data, inner + 8, body_end) {
                    Some(inner + 8)
                } else {
                    None
                };
                if let Some(at) = aligned {
                    walk_bmff(data, at, body_end, depth + 1, out);
                }
            }
        } else if &kind == b"THMB" || &kind == b"PRVW" {
            // L'en-tête de ces boîtes (dimensions, longueur) varie selon les
            // boîtiers ; chercher le début du JPEG est plus robuste que de
            // décoder ces champs.
            if let Some(soi) = find_jpeg_start(&data[body..body_end]) {
                consider(data, body + soi, body_end - body - soi, out);
            }
        } else if &kind == b"stbl" {
            parse_stbl(data, body, body_end, out);
        }

        pos = match pos.checked_add(box_size) {
            Some(next) if next > pos => next,
            _ => return, // box_size == 0 : sans ça, boucle infinie
        };
    }
}

/// Localise les echantillons d'une piste en appariant sa table d'offsets
/// (`stco`/`co64`) et sa table de tailles (`stsz`).
///
/// Aucune tentative n'est faite pour deviner quelle piste porte une image :
/// chaque echantillon est propose a `consider`, qui ne retient que ceux dont
/// l'en-tete JPEG se lit. La piste du capteur brut se disqualifie donc d'elle-meme.
fn parse_stbl(data: &[u8], start: usize, end: usize, out: &mut Vec<PreviewRef>) {
    let mut offsets: Vec<usize> = Vec::new();
    let mut sizes: Vec<usize> = Vec::new();
    let mut pos = start;

    while pos + 8 <= end {
        let size32 = read_u32_be(data, pos) as usize;
        let kind: [u8; 4] = match data.get(pos + 4..pos + 8) {
            Some(s) => s.try_into().unwrap(),
            None => break,
        };
        let (header, box_size) = match size32 {
            1 => (16, read_u64_be(data, pos + 8) as usize),
            0 => (8, end - pos),
            n => (8, n),
        };
        if box_size < header || pos + box_size > end {
            break;
        }
        let body = pos + header;

        match &kind {
            // Offsets sur 32 bits.
            b"stco" => {
                let count = read_u32_be(data, body + 4) as usize;
                for i in 0..count.min(MAX_SAMPLES) {
                    offsets.push(read_u32_be(data, body + 8 + i * 4) as usize);
                }
            }
            // Offsets sur 64 bits — ce que Canon utilise en CR3.
            b"co64" => {
                let count = read_u32_be(data, body + 4) as usize;
                for i in 0..count.min(MAX_SAMPLES) {
                    offsets.push(read_u64_be(data, body + 8 + i * 8) as usize);
                }
            }
            b"stsz" => {
                // Une taille unique commune, ou une entree par echantillon.
                let uniform = read_u32_be(data, body + 4) as usize;
                let count = read_u32_be(data, body + 8) as usize;
                if uniform != 0 {
                    sizes.extend(std::iter::repeat(uniform).take(count.min(MAX_SAMPLES)));
                } else {
                    for i in 0..count.min(MAX_SAMPLES) {
                        sizes.push(read_u32_be(data, body + 12 + i * 4) as usize);
                    }
                }
            }
            _ => {}
        }

        pos = match pos.checked_add(box_size) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }

    for (&offset, &len) in offsets.iter().zip(sizes.iter()) {
        consider(data, offset, len, out);
    }
}

// ---------------------------------------------------------------------------
// TIFF (CR2, ARW, NEF, DNG…)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum ByteOrder {
    Little,
    Big,
}

fn tiff_byte_order(data: &[u8]) -> Option<ByteOrder> {
    match data.get(0..4)? {
        [b'I', b'I', 0x2A, 0x00] => Some(ByteOrder::Little),
        [b'M', b'M', 0x00, 0x2A] => Some(ByteOrder::Big),
        _ => None,
    }
}

fn walk_tiff(data: &[u8], out: &mut Vec<PreviewRef>) {
    let Some(order) = tiff_byte_order(data) else {
        return;
    };
    let first = read_u32(data, 4, order) as usize;
    // Les IFD forment une liste chaînée qu'un fichier abîmé peut boucler :
    // on mémorise les offsets déjà vus.
    let mut seen = Vec::new();
    walk_ifd(data, first, order, 0, &mut seen, out);
}

// Étiquettes TIFF utiles à la recherche d'aperçus.
const TAG_COMPRESSION: u16 = 0x0103;
const TAG_STRIP_OFFSETS: u16 = 0x0111;
const TAG_STRIP_BYTE_COUNTS: u16 = 0x0117;
const TAG_SUB_IFDS: u16 = 0x014A;
const TAG_JPEG_OFFSET: u16 = 0x0201;
const TAG_JPEG_LENGTH: u16 = 0x0202;
const TAG_EXIF_IFD: u16 = 0x8769;

fn walk_ifd(
    data: &[u8],
    offset: usize,
    order: ByteOrder,
    depth: u32,
    seen: &mut Vec<usize>,
    out: &mut Vec<PreviewRef>,
) {
    if depth > 6 || offset == 0 || seen.contains(&offset) || offset + 2 > data.len() {
        return;
    }
    seen.push(offset);

    let count = read_u16(data, offset, order) as usize;
    let entries = offset + 2;
    if entries + count * 12 + 4 > data.len() {
        return;
    }

    let mut compression = None;
    let mut strip_offset = None;
    let mut strip_length = None;
    let mut jpeg_offset = None;
    let mut jpeg_length = None;

    for i in 0..count {
        let entry = entries + i * 12;
        let tag = read_u16(data, entry, order);
        let value = entry + 8; // les 4 octets de valeur (ou le pointeur)

        match tag {
            TAG_COMPRESSION => compression = Some(read_u16(data, value, order)),
            TAG_STRIP_OFFSETS => strip_offset = scalar_at(data, entry, order),
            TAG_STRIP_BYTE_COUNTS => strip_length = scalar_at(data, entry, order),
            TAG_JPEG_OFFSET => jpeg_offset = scalar_at(data, entry, order),
            TAG_JPEG_LENGTH => jpeg_length = scalar_at(data, entry, order),
            TAG_EXIF_IFD => {
                if let Some(sub) = scalar_at(data, entry, order) {
                    walk_ifd(data, sub as usize, order, depth + 1, seen, out);
                }
            }
            TAG_SUB_IFDS => {
                for sub in offsets_at(data, entry, order) {
                    walk_ifd(data, sub as usize, order, depth + 1, seen, out);
                }
            }
            _ => {}
        }
    }

    // Vignette EXIF classique, présente dans presque tous les RAW.
    if let (Some(off), Some(len)) = (jpeg_offset, jpeg_length) {
        consider(data, off as usize, len as usize, out);
    }

    // Un IFD dont la compression vaut « JPEG » porte l'aperçu dans ses bandes ;
    // c'est là que les CR2 rangent leur JPEG pleine résolution.
    let is_jpeg = matches!(compression, Some(6) | Some(7) | Some(0x883D));
    if is_jpeg {
        if let (Some(off), Some(len)) = (strip_offset, strip_length) {
            consider(data, off as usize, len as usize, out);
        }
    }

    let next = read_u32(data, entries + count * 12, order) as usize;
    walk_ifd(data, next, order, depth + 1, seen, out);
}

/// Valeur d'une entrée IFD lorsqu'elle est unique, quel que soit son type
/// (short ou long) — les deux servent à coder des offsets.
fn scalar_at(data: &[u8], entry: usize, order: ByteOrder) -> Option<u32> {
    let kind = read_u16(data, entry + 2, order);
    let count = read_u32(data, entry + 4, order);
    if count != 1 {
        // Plusieurs bandes : on prend la première, suffisant pour un aperçu
        // qui n'en compte qu'une en pratique.
        return offsets_at(data, entry, order).into_iter().next();
    }
    match kind {
        3 => Some(u32::from(read_u16(data, entry + 8, order))),
        4 => Some(read_u32(data, entry + 8, order)),
        _ => None,
    }
}

/// Les valeurs d'une entrée IFD qui en contient plusieurs (donc déportées).
fn offsets_at(data: &[u8], entry: usize, order: ByteOrder) -> Vec<u32> {
    let kind = read_u16(data, entry + 2, order);
    let count = read_u32(data, entry + 4, order) as usize;
    let width = match kind {
        3 => 2,
        4 => 4,
        _ => return Vec::new(),
    };

    // Jusqu'à 4 octets, les valeurs sont écrites dans l'entrée même ; au-delà,
    // l'entrée contient un pointeur.
    let base = if count * width <= 4 {
        entry + 8
    } else {
        read_u32(data, entry + 8, order) as usize
    };

    let mut values = Vec::new();
    for i in 0..count.min(64) {
        let at = base + i * width;
        if at + width > data.len() {
            break;
        }
        values.push(match width {
            2 => u32::from(read_u16(data, at, order)),
            _ => read_u32(data, at, order),
        });
    }
    values
}

// ---------------------------------------------------------------------------
// JPEG
// ---------------------------------------------------------------------------

/// Position du début d'un JPEG dans une tranche, cherchée sur les premiers
/// octets seulement : au-delà, ce serait du contenu compressé qui imite le
/// marqueur par hasard.
fn find_jpeg_start(buf: &[u8]) -> Option<usize> {
    buf.windows(3)
        .take(256)
        .position(|w| w == [0xFF, 0xD8, 0xFF])
}

/// Dimensions déclarées par le JPEG lui-même.
///
/// On les lit dans l'en-tête de trame plutôt que dans le conteneur : c'est la
/// seule source qui décrit ce que le décodeur produira vraiment, et sa réussite
/// vaut vérification que la tranche est bien une image.
pub fn jpeg_dimensions(buf: &[u8]) -> Option<(u32, u32)> {
    if buf.len() < 4 || buf[0] != 0xFF || buf[1] != 0xD8 {
        return None;
    }
    let mut pos = 2;

    while pos + 4 <= buf.len() {
        if buf[pos] != 0xFF {
            pos += 1; // resynchronisation sur le prochain marqueur
            continue;
        }
        let marker = buf[pos + 1];

        // Octets de bourrage et marqueurs sans charge utile.
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        if marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
            pos += 2;
            continue;
        }

        let length = read_u16(buf, pos + 2, ByteOrder::Big) as usize;
        if length < 2 {
            return None;
        }

        // SOF0..SOF15, hors marqueurs non-SOF intercalés (DHT, JPG, DAC).
        let is_sof = matches!(marker, 0xC0..=0xCF)
            && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            // charge utile : précision(1) hauteur(2) largeur(2)
            let sof = pos + 4;
            if sof + 5 > buf.len() {
                return None;
            }
            let height = read_u16(buf, sof + 1, ByteOrder::Big);
            let width = read_u16(buf, sof + 3, ByteOrder::Big);
            if width == 0 || height == 0 {
                return None;
            }
            return Some((u32::from(width), u32::from(height)));
        }

        // Le début des données comprimées : plus aucun en-tête à lire.
        if marker == 0xDA {
            return None;
        }
        pos += 2 + length;
    }
    None
}

// ---------------------------------------------------------------------------
// Lectures primitives, toujours bornées
// ---------------------------------------------------------------------------

fn read_u16(data: &[u8], at: usize, order: ByteOrder) -> u16 {
    let Some(b) = data.get(at..at + 2) else {
        return 0;
    };
    match order {
        ByteOrder::Little => u16::from_le_bytes([b[0], b[1]]),
        ByteOrder::Big => u16::from_be_bytes([b[0], b[1]]),
    }
}

fn read_u32(data: &[u8], at: usize, order: ByteOrder) -> u32 {
    let Some(b) = data.get(at..at + 4) else {
        return 0;
    };
    let raw = [b[0], b[1], b[2], b[3]];
    match order {
        ByteOrder::Little => u32::from_le_bytes(raw),
        ByteOrder::Big => u32::from_be_bytes(raw),
    }
}

fn read_u32_be(data: &[u8], at: usize) -> u32 {
    read_u32(data, at, ByteOrder::Big)
}

fn read_u64_be(data: &[u8], at: usize) -> u64 {
    let Some(b) = data.get(at..at + 8) else {
        return 0;
    };
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::afpoint::af_points;
    use crate::echantillons::*;

    fn dims(data: &[u8]) -> Vec<(u32, u32)> {
        previews(data).iter().map(|p| (p.width, p.height)).collect()
    }

    /// Le CR3 témoin : trois niveaux d'aperçu et une piste de capteur brut,
    /// comme un fichier de R6 Mark II. Quatre cent quarante-cinq octets.
    fn cr3_trois_niveaux() -> Vec<u8> {
        cr3(
            &uuid_canon(&thmb(&jpeg(160, 120), 160, 120)),
            &uuid_prvw(&jpeg(1620, 1080), 1620, 1080),
            &[&jpeg(6000, 4000), &capteur_brut(64)],
            true,
        )
    }

    #[test]
    fn trois_niveaux_tries_du_plus_grand_au_plus_petit() {
        let f = cr3_trois_niveaux();
        assert_eq!(dims(&f), vec![(6000, 4000), (1620, 1080), (160, 120)]);
    }

    #[test]
    fn la_piste_du_capteur_brut_est_ecartee() {
        let f = cr3(&[], &[], &[&capteur_brut(4096)], false);
        assert!(previews(&f).is_empty());
    }

    #[test]
    fn les_octets_pointes_sont_bien_le_jpeg() {
        let pleine = jpeg(6000, 4000);
        let f = cr3(&[], &[], &[&pleine], true);
        let p = previews(&f);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].len, pleine.len());
        assert_eq!(p[0].slice(&f), Some(&pleine[..]));
    }

    #[test]
    fn deux_pistes_au_meme_endroit_ne_comptent_quune_fois() {
        let img = jpeg(1620, 1080);
        let entete = ftyp();
        let deux = |offset: u64| {
            let mut c = Vec::new();
            for _ in 0..2 {
                let mut s = co64(&[offset]);
                s.extend(stsz(&[img.len() as u32]));
                c.extend(piste(&s));
            }
            boite(b"moov", &c)
        };
        let debut = (entete.len() + deux(0).len() + 8) as u64;
        let mut f = entete;
        f.extend(deux(debut));
        f.extend(boite(b"mdat", &img));
        // Seul le nombre est garanti : le tri étant instable, la longueur du
        // survivant ne l'est pas.
        assert_eq!(previews(&f).len(), 1);
    }

    #[test]
    fn la_taille_commune_de_stsz_est_lue() {
        let img = jpeg(800, 600);
        let entete = ftyp();
        let un = |offset: u64| {
            let mut s = co64(&[offset]);
            s.extend(stsz_uniforme(img.len() as u32, 1));
            boite(b"moov", &piste(&s))
        };
        let debut = (entete.len() + un(0).len() + 8) as u64;
        let mut f = entete;
        f.extend(un(debut));
        f.extend(boite(b"mdat", &img));
        assert_eq!(dims(&f), vec![(800, 600)]);
    }

    #[test]
    fn les_offsets_sur_trente_deux_bits_sont_lus() {
        let img = jpeg(640, 480);
        let entete = ftyp();
        let un = |offset: u32| {
            let mut s = stco(&[offset]);
            s.extend(stsz(&[img.len() as u32]));
            boite(b"moov", &piste(&s))
        };
        let debut = (entete.len() + un(0).len() + 8) as u32;
        let mut f = entete;
        f.extend(un(debut));
        f.extend(boite(b"mdat", &img));
        assert_eq!(dims(&f), vec![(640, 480)]);
    }

    #[test]
    fn le_preambule_de_lextension_canon_est_franchi() {
        let mut f = ftyp();
        f.extend(uuid_prvw(&jpeg(1620, 1080), 1620, 1080));
        assert_eq!(dims(&f), vec![(1620, 1080)]);
    }

    #[test]
    fn une_extension_sans_boite_est_ignoree() {
        let mut corps = UUID_PRVW.to_vec();
        corps.extend_from_slice(b"<?xpacket begin='...' id='W5M0MpCehiHzreSzNTczkc9d'?>");
        let mut f = ftyp();
        f.extend(boite(b"uuid", &corps));
        f.extend(uuid_prvw(&jpeg(1620, 1080), 1620, 1080));
        assert_eq!(dims(&f), vec![(1620, 1080)], "le XMP ne doit rien casser");
    }

    #[test]
    fn a_pixels_egaux_le_plus_petit_offset_passe_devant() {
        let a = jpeg(1000, 1000);
        let b = jpeg(1000, 1000);
        let f = cr3(&[], &[], &[&a, &b], false);
        let p = previews(&f);
        assert_eq!(p.len(), 2);
        assert!(p[0].offset < p[1].offset);
    }

    #[test]
    fn lordre_des_tables_dans_stbl_est_indifferent() {
        let img = jpeg(6000, 4000);
        for stsz_avant in [true, false] {
            let entete = ftyp();
            let tables = |offset: u64| {
                let mut s = Vec::new();
                if stsz_avant {
                    s.extend(stsz(&[img.len() as u32]));
                    s.extend(co64(&[offset]));
                } else {
                    s.extend(co64(&[offset]));
                    s.extend(stsz(&[img.len() as u32]));
                }
                boite(b"moov", &piste(&s))
            };
            let debut = (entete.len() + tables(0).len() + 8) as u64;
            let mut f = entete;
            f.extend(tables(debut));
            f.extend(boite(b"mdat", &img));
            assert_eq!(dims(&f), vec![(6000, 4000)], "stsz avant co64 = {stsz_avant}");
        }
    }

    #[test]
    fn une_piste_sans_table_de_tailles_ne_donne_rien() {
        let img = jpeg(6000, 4000);
        let entete = ftyp();
        let un = |o: u64| boite(b"moov", &piste(&co64(&[o])));
        let debut = (entete.len() + un(0).len() + 8) as u64;
        let mut f = entete;
        f.extend(un(debut));
        f.extend(boite(b"mdat", &img));
        assert!(previews(&f).is_empty());
    }

    #[test]
    fn un_grand_nombre_dechantillons_est_borne() {
        let images: Vec<Vec<u8>> = (1..=11).map(|i| jpeg(i * 100, i * 100)).collect();
        let refs: Vec<&[u8]> = images.iter().map(|v| v.as_slice()).collect();
        let f = cr3(&[], &[], &refs, false);
        let attendu: Vec<(u32, u32)> = (1..=11u32).rev().map(|i| (i * 100, i * 100)).collect();
        assert_eq!(dims(&f), attendu, "une piste par image : onze aperçus");
    }

    #[test]
    fn seize_echantillons_au_plus_par_piste() {
        let img = jpeg(400, 300);
        let n = 20usize;
        let entete = ftyp();
        let tables = |debut: u64| {
            let offsets: Vec<u64> = (0..n).map(|i| debut + (i * img.len()) as u64).collect();
            let mut s = co64(&offsets);
            s.extend(stsz(&vec![img.len() as u32; n]));
            boite(b"moov", &piste(&s))
        };
        let debut = (entete.len() + tables(0).len() + 8) as u64;
        let mut f = entete;
        f.extend(tables(debut));
        f.extend(boite(b"mdat", &img.repeat(n)));
        assert_eq!(previews(&f).len(), 16, "la borne MAX_SAMPLES s'applique par table");
    }

    /// Exécute `f` sous limite de temps : une régression qui ferait boucler
    /// l'extraction doit faire échouer le test, pas figer la suite entière.
    fn sous_limite<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("l'extraction ne s'est pas terminée en cinq secondes")
    }

    #[test]
    fn un_fichier_tronque_ne_panique_pas() {
        let f = cr3_trois_niveaux();
        for n in 0..f.len() {
            let _ = previews(&f[..n]);
            let _ = af_points(&f[..n]);
        }
    }

    #[test]
    fn une_taille_de_boite_incoherente_arrete_la_branche() {
        let img = jpeg(1620, 1080);
        let mut cassee = 0xFFFF_FFFFu32.to_be_bytes().to_vec();
        cassee.extend_from_slice(b"PRVW");

        let mut avant = ftyp();
        avant.extend(uuid_prvw(&img, 1620, 1080));
        avant.extend_from_slice(&cassee);
        assert_eq!(dims(&avant), vec![(1620, 1080)], "ce qui précède reste trouvé");

        let mut apres = ftyp();
        apres.extend_from_slice(&cassee);
        apres.extend(uuid_prvw(&img, 1620, 1080));
        assert!(previews(&apres).is_empty(), "ce qui suit est perdu");
    }

    #[test]
    fn une_taille_plus_petite_que_len_tete_arrete_la_branche() {
        let mut f = ftyp();
        f.extend_from_slice(&4u32.to_be_bytes());
        f.extend_from_slice(b"PRVW");
        f.extend(uuid_prvw(&jpeg(1620, 1080), 1620, 1080));
        assert!(previews(&f).is_empty());
    }

    #[test]
    fn une_taille_etendue_nulle_arrete_la_branche() {
        let mut f = ftyp();
        f.extend_from_slice(&1u32.to_be_bytes());
        f.extend_from_slice(b"PRVW");
        f.extend_from_slice(&0u64.to_be_bytes());
        f.extend(uuid_prvw(&jpeg(1620, 1080), 1620, 1080));
        assert!(previews(&f).is_empty());
    }

    #[test]
    fn une_taille_nulle_signifie_jusqu_a_la_fin() {
        // Taille annoncée à zéro : la boîte court jusqu'à la fin du
        // conteneur. L'aperçu doit donc être trouvé, non abandonné.
        let img = jpeg(1620, 1080);
        let mut f = ftyp();
        f.extend_from_slice(&0u32.to_be_bytes());
        f.extend_from_slice(b"PRVW");
        f.extend_from_slice(&[0u8; 16]);
        f.extend_from_slice(&img);
        assert_eq!(dims(&f), vec![(1620, 1080)]);
    }

    #[test]
    fn une_boite_de_taille_nulle_ne_fait_pas_boucler() {
        let mut f = ftyp();
        f.extend_from_slice(&0u32.to_be_bytes());
        f.extend_from_slice(b"junk");
        f.extend_from_slice(&[0u8; 64]);
        assert_eq!(sous_limite(move || previews(&f).len()), 0);
    }

    #[test]
    fn une_taille_dechantillon_qui_depasse_le_fichier_perd_lapercu() {
        let img = jpeg(6000, 4000);
        let entete = ftyp();
        let un = |o: u64| {
            let mut s = co64(&[o]);
            s.extend(stsz(&[img.len() as u32 + 1]));
            boite(b"moov", &piste(&s))
        };
        let debut = (entete.len() + un(0).len() + 8) as u64;
        let mut f = entete;
        f.extend(un(debut));
        f.extend(boite(b"mdat", &img));
        assert!(
            previews(&f).is_empty(),
            "la tranche ne tient pas : l'aperçu est abandonné, pas tronqué"
        );
    }

    #[test]
    fn un_fichier_tronque_garde_les_apercus_autonomes() {
        // Un seul échantillon dans la zone de données, pour que la troncature
        // l'ampute à coup sûr : le témoin habituel place derrière lui du
        // capteur brut, qui absorberait la coupe sans rien changer puisqu'il
        // est écarté de toute façon.
        let f = cr3(
            &uuid_canon(&thmb(&jpeg(160, 120), 160, 120)),
            &uuid_prvw(&jpeg(1620, 1080), 1620, 1080),
            &[&jpeg(6000, 4000)],
            true,
        );
        let coupe = &f[..f.len() - 4];
        assert_eq!(
            dims(coupe),
            vec![(1620, 1080), (160, 120)],
            "les aperçus logés dans leurs propres boîtes survivent, la piste non"
        );
    }

    #[test]
    fn un_jpeg_nu_nest_ni_bmff_ni_tiff() {
        assert!(previews(&jpeg(6000, 4000)).is_empty());
    }

    #[test]
    fn les_dimensions_se_lisent_dans_le_sof_sans_les_inverser() {
        assert_eq!(jpeg_dimensions(&jpeg(1620, 1080)), Some((1620, 1080)));
        assert_eq!(jpeg_dimensions(&jpeg(1080, 1620)), Some((1080, 1620)));
    }

    #[test]
    fn les_segments_qui_precedent_le_sof_sont_sautes() {
        let mut buf = vec![0xFF, 0xD8];
        buf.extend(segment(0xE1, b"Exif\x00\x00rien"));
        buf.extend(segment(0xDB, &[0u8; 64]));
        buf.extend(segment(0xC4, &[0u8; 20])); // DHT : dans la plage SOF, mais exclu
        buf.extend_from_slice(&jpeg(6000, 4000)[2..]);
        assert_eq!(jpeg_dimensions(&buf), Some((6000, 4000)));
    }

    #[test]
    fn les_octets_de_bourrage_ne_bloquent_pas() {
        let mut buf = vec![0xFF, 0xD8, 0xFF, 0xFF, 0xFF, 0xFF];
        buf.extend_from_slice(&jpeg(320, 240)[2..]);
        assert_eq!(jpeg_dimensions(&buf), Some((320, 240)));
    }

    #[test]
    fn les_donnees_comprimees_arretent_la_lecture() {
        let mut buf = vec![0xFF, 0xD8];
        buf.extend(segment(0xDA, &[0u8; 10]));
        buf.extend_from_slice(&jpeg(320, 240)[2..]);
        assert_eq!(jpeg_dimensions(&buf), None);
    }

    #[test]
    fn une_dimension_nulle_est_refusee() {
        assert_eq!(jpeg_dimensions(&jpeg(0, 1080)), None);
        assert_eq!(jpeg_dimensions(&jpeg(1620, 0)), None);
    }

    #[test]
    fn ce_qui_ne_commence_pas_par_un_soi_est_refuse() {
        assert_eq!(jpeg_dimensions(&capteur_brut(64)), None);
        assert_eq!(jpeg_dimensions(&[0xFF, 0xD8]), None);
        assert_eq!(jpeg_dimensions(&[]), None);
    }

    const TAG_C: u16 = 0x0103; // compression
    const TAG_SO: u16 = 0x0111; // offsets de bandes
    const TAG_SB: u16 = 0x0117; // longueurs de bandes
    const TAG_SUB: u16 = 0x014A;
    const TAG_JO: u16 = 0x0201;
    const TAG_JL: u16 = 0x0202;
    const TAG_EXIF: u16 = 0x8769;

    /// Un TIFF à un seul IFD, placé à l'offset 8, suivi de la charge utile.
    fn tiff_simple(entrees: impl Fn(u32) -> Vec<Vec<u8>>, charge: &[u8]) -> Vec<u8> {
        let debut = 8 + ifd(&entrees(0), 0).len() as u32;
        let mut out = tiff(8);
        out.extend(ifd(&entrees(debut), 0));
        out.extend_from_slice(charge);
        out
    }

    #[test]
    fn la_vignette_exif_est_trouvee() {
        let img = jpeg(160, 120);
        let f = tiff_simple(
            |at| {
                vec![
                    entree(TAG_JO, TIFF_LONG, 1, at),
                    entree(TAG_JL, TIFF_LONG, 1, img.len() as u32),
                ]
            },
            &img,
        );
        assert_eq!(dims(&f), vec![(160, 120)]);
    }

    #[test]
    fn un_offset_code_en_short_est_lu() {
        let img = jpeg(160, 120);
        let f = tiff_simple(
            |at| {
                vec![
                    entree(TAG_JO, TIFF_SHORT, 1, at),
                    entree(TAG_JL, TIFF_SHORT, 1, img.len() as u32),
                ]
            },
            &img,
        );
        assert_eq!(dims(&f), vec![(160, 120)]);
    }

    #[test]
    fn un_ifd_compresse_en_jpeg_livre_ses_bandes() {
        let img = jpeg(6000, 4000);
        let f = tiff_simple(
            |at| {
                vec![
                    entree(TAG_C, TIFF_SHORT, 1, 6),
                    entree(TAG_SO, TIFF_LONG, 1, at),
                    entree(TAG_SB, TIFF_LONG, 1, img.len() as u32),
                ]
            },
            &img,
        );
        assert_eq!(dims(&f), vec![(6000, 4000)]);
    }

    #[test]
    fn une_compression_non_jpeg_ne_livre_rien() {
        let img = jpeg(6000, 4000);
        let f = tiff_simple(
            |at| {
                vec![
                    entree(TAG_C, TIFF_SHORT, 1, 1),
                    entree(TAG_SO, TIFF_LONG, 1, at),
                    entree(TAG_SB, TIFF_LONG, 1, img.len() as u32),
                ]
            },
            &img,
        );
        assert!(previews(&f).is_empty());
    }

    #[test]
    fn les_sous_ifd_et_lifd_exif_sont_suivis() {
        // Disposition : en-tête(8) IFD0 IFD_exif IFD_sous vignette aperçu
        let vignette = jpeg(160, 120);
        let apercu = jpeg(6000, 4000);
        let bidon = |n: usize| ifd(&vec![entree(0, 0, 0, 0); n], 0).len() as u32;

        let at_exif = 8 + bidon(2);
        let at_sous = at_exif + bidon(2);
        let at_vignette = at_sous + bidon(3);
        let at_apercu = at_vignette + vignette.len() as u32;

        let mut out = tiff(8);
        out.extend(ifd(
            &[
                entree(TAG_SUB, TIFF_LONG, 1, at_sous),
                entree(TAG_EXIF, TIFF_LONG, 1, at_exif),
            ],
            0,
        ));
        out.extend(ifd(
            &[
                entree(TAG_JO, TIFF_LONG, 1, at_vignette),
                entree(TAG_JL, TIFF_LONG, 1, vignette.len() as u32),
            ],
            0,
        ));
        out.extend(ifd(
            &[
                entree(TAG_C, TIFF_SHORT, 1, 6),
                entree(TAG_SO, TIFF_LONG, 1, at_apercu),
                entree(TAG_SB, TIFF_LONG, 1, apercu.len() as u32),
            ],
            0,
        ));
        out.extend_from_slice(&vignette);
        out.extend_from_slice(&apercu);

        assert_eq!(dims(&out), vec![(6000, 4000), (160, 120)]);
    }

    #[test]
    fn une_chaine_difd_qui_boucle_sarrete() {
        let img = jpeg(160, 120);
        let at = 8 + ifd(&vec![entree(0, 0, 0, 0); 2], 0).len() as u32;
        let mut out = tiff(8);
        out.extend(ifd(
            &[
                entree(TAG_JO, TIFF_LONG, 1, at),
                entree(TAG_JL, TIFF_LONG, 1, img.len() as u32),
            ],
            8, // l'IFD se désigne lui-même comme suivant
        ));
        out.extend_from_slice(&img);
        assert_eq!(dims(&out), vec![(160, 120)]);
    }

    #[test]
    fn un_tiff_tronque_ne_panique_pas() {
        let img = jpeg(160, 120);
        let f = tiff_simple(
            |at| {
                vec![
                    entree(TAG_JO, TIFF_LONG, 1, at),
                    entree(TAG_JL, TIFF_LONG, 1, img.len() as u32),
                ]
            },
            &img,
        );
        for n in 0..f.len() {
            let _ = previews(&f[..n]);
        }
    }

    #[test]
    fn plusieurs_bandes_ne_gardent_que_la_premiere() {
        // Deux bandes : les valeurs dépassent quatre octets, donc l'entrée
        // porte un pointeur vers une table déportée.
        let img = jpeg(6000, 4000);
        let entrees = |offsets: u32, longueurs: u32| {
            vec![
                entree(TAG_C, TIFF_SHORT, 1, 6),
                entree(TAG_SO, TIFF_LONG, 2, offsets),
                entree(TAG_SB, TIFF_LONG, 2, longueurs),
            ]
        };
        let at_table = 8 + ifd(&entrees(0, 0), 0).len() as u32;
        let at_img = at_table + 16;
        let n = img.len() as u32;
        let mut out = tiff(8);
        out.extend(ifd(&entrees(at_table, at_table + 8), 0));
        out.extend_from_slice(&at_img.to_le_bytes());
        out.extend_from_slice(&(at_img + n).to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&img);
        out.extend_from_slice(&img);
        assert_eq!(dims(&out), vec![(6000, 4000)]);
    }

    /// Dossier de CR3 réels, s'il est présent. Les fichiers pèsent 518 Mo :
    /// le test doit passer sans eux plutôt que d'échouer sur une autre
    /// machine. `#[ignore]` ne conviendrait pas — il ne serait jamais lancé.
    fn photos_reelles() -> Option<std::path::PathBuf> {
        let dossier = match std::env::var("RAW_TRIAGE_PHOTOS_TEST") {
            Ok(chemin) => std::path::PathBuf::from(chemin),
            Err(_) => std::path::PathBuf::from(std::env::var("HOME").ok()?)
                .join("Downloads/Extractions/r6m2"),
        };
        dossier.is_dir().then_some(dossier)
    }

    #[test]
    fn les_cr3_reels_livrent_leurs_trois_niveaux() {
        let Some(dossier) = photos_reelles() else {
            eprintln!("dossier de photos réelles absent : vérification ignorée");
            return;
        };
        let mut vus = 0;
        for entree in std::fs::read_dir(&dossier).expect("lecture du dossier") {
            let chemin = entree.expect("entrée").path();
            if !chemin
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cr3"))
            {
                continue;
            }
            let data = std::fs::read(&chemin).expect("lecture du CR3");
            let trouves = previews(&data);
            let nom = chemin.file_name().unwrap().to_string_lossy().into_owned();

            // On vérifie la forme, pas des offsets : ceux-ci varient d'une
            // image à l'autre (290 304 à 328 704 sur les fichiers d'essai).
            assert_eq!(trouves.len(), 3, "{nom} : trois niveaux attendus");
            assert!(
                trouves.windows(2).all(|p| p[0].pixels() > p[1].pixels()),
                "{nom} : ordre décroissant attendu"
            );
            assert_eq!(
                (trouves[1].width, trouves[1].height),
                (1620, 1080),
                "{nom} : aperçu écran"
            );
            assert_eq!(
                (trouves[2].width, trouves[2].height),
                (160, 120),
                "{nom} : vignette"
            );
            for niveau in &trouves {
                let octets = niveau.slice(&data).expect("tranche dans le fichier");
                assert_eq!(&octets[..2], &[0xFF, 0xD8], "{nom} : début de JPEG");
                // Jusqu'à sept octets de rembourrage suivent le marqueur de
                // fin dans les boîtes `THMB` : on tolère cette marge.
                assert!(
                    octets.windows(2).rev().take(8).any(|w| w == [0xFF, 0xD9]),
                    "{nom} : fin de JPEG dans les huit derniers octets"
                );
            }
            assert!(
                !af_points(&data).is_empty(),
                "{nom} : au moins une zone autofocus"
            );
            vus += 1;
        }
        assert!(vus > 0, "aucun CR3 lu dans {}", dossier.display());
        eprintln!("{vus} CR3 réels vérifiés");
    }
}
