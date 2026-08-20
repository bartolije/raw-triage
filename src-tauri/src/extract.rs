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
