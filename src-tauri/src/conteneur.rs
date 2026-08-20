//! Lecture bas niveau des conteneurs dans lesquels les boîtiers rangent leurs
//! données : les boîtes ISO BMFF d'un CR3, les répertoires TIFF d'un CR2 ou
//! d'un bloc de notes constructeur.
//!
//! Ce module ne cherche rien. Il sait seulement lire un entier sans sortir du
//! fichier, avancer d'une boîte à la suivante, et présenter les entrées d'un
//! répertoire. Qui descend où, et quelles étiquettes valent la peine, reste la
//! décision de l'appelant — c'est ce qui permet à trois usages très différents
//! de partager ces quelques lignes sans se contraindre l'un l'autre.
//!
//! Aucune fonction ne panique ni n'indexe directement : une lecture qui
//! sortirait des bornes rend `None`, et c'est à l'appelant de dire si cela
//! interrompt son parcours ou non.

/// Ordre des octets d'un entier. Le BMFF est toujours gros-boutien ; un TIFF
/// l'annonce dans ses deux premiers octets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ordre {
    PetitBoutien,
    GrosBoutien,
}

/// Une fenêtre sur des octets, dont on ne peut pas lire au-delà.
///
/// Les positions sont comptées depuis le début de la fenêtre : passer le
/// fichier entier donne des positions absolues, passer un bloc de notes donne
/// des positions relatives à ce bloc — ce que les deux formats attendent.
#[derive(Clone, Copy)]
pub struct Vue<'a> {
    octets: &'a [u8],
}

impl<'a> Vue<'a> {
    pub fn sur(octets: &'a [u8]) -> Self {
        Vue { octets }
    }

    pub fn len(&self) -> usize {
        self.octets.len()
    }

    pub fn tranche(&self, debut: usize, longueur: usize) -> Option<&'a [u8]> {
        self.octets.get(debut..debut.checked_add(longueur)?)
    }

    pub fn u8(&self, a: usize) -> Option<u8> {
        self.octets.get(a).copied()
    }

    pub fn u16(&self, a: usize, ordre: Ordre) -> Option<u16> {
        let o: [u8; 2] = self.tranche(a, 2)?.try_into().ok()?;
        Some(match ordre {
            Ordre::PetitBoutien => u16::from_le_bytes(o),
            Ordre::GrosBoutien => u16::from_be_bytes(o),
        })
    }

    pub fn u32(&self, a: usize, ordre: Ordre) -> Option<u32> {
        let o: [u8; 4] = self.tranche(a, 4)?.try_into().ok()?;
        Some(match ordre {
            Ordre::PetitBoutien => u32::from_le_bytes(o),
            Ordre::GrosBoutien => u32::from_be_bytes(o),
        })
    }

    pub fn u64(&self, a: usize, ordre: Ordre) -> Option<u64> {
        let o: [u8; 8] = self.tranche(a, 8)?.try_into().ok()?;
        Some(match ordre {
            Ordre::PetitBoutien => u64::from_le_bytes(o),
            Ordre::GrosBoutien => u64::from_be_bytes(o),
        })
    }
}

/// Un fichier BMFF ouvre sur une boîte `ftyp`.
pub fn est_bmff(vue: Vue) -> bool {
    vue.len() > 12 && vue.tranche(4, 4) == Some(&b"ftyp"[..])
}

/// Ordre des octets et position du premier répertoire d'un TIFF.
///
/// Sert aussi bien au fichier entier (CR2, ARW, NEF…) qu'aux blocs `CMTn` d'un
/// CR3, qui sont chacun un TIFF autonome.
pub fn entete_tiff(vue: Vue) -> Option<(Ordre, usize)> {
    let ordre = match vue.tranche(0, 4)? {
        [b'I', b'I', 0x2A, 0x00] => Ordre::PetitBoutien,
        [b'M', b'M', 0x00, 0x2A] => Ordre::GrosBoutien,
        _ => return None,
    };
    Some((ordre, vue.u32(4, ordre)? as usize))
}

/// Une boîte BMFF repérée, décrite par son contenu plutôt que par son en-tête :
/// les trois encodages de taille du format sont déjà résolus.
#[derive(Clone, Copy)]
pub struct Boite {
    pub genre: [u8; 4],
    /// Premier octet du contenu, en-tête déduit.
    pub contenu: usize,
    /// Premier octet après la boîte.
    pub fin: usize,
}

impl Boite {
    pub fn longueur(&self) -> usize {
        self.fin - self.contenu
    }
}

/// Les boîtes d'un intervalle, l'une après l'autre et sans jamais descendre.
///
/// L'itération s'arrête à la première taille incohérente : dans un fichier
/// abîmé, la suite n'est plus une suite de boîtes, et continuer reviendrait à
/// lire du hasard. Elle s'arrête aussi sur une taille nulle, qui sans cela
/// ferait boucler indéfiniment.
pub fn boites<'a>(vue: Vue<'a>, debut: usize, fin: usize) -> Boites<'a> {
    Boites { vue, pos: debut, fin: fin.min(vue.len()), fini: false }
}

pub struct Boites<'a> {
    vue: Vue<'a>,
    pos: usize,
    fin: usize,
    fini: bool,
}

impl<'a> Boites<'a> {
    fn prochaine(&mut self) -> Option<Boite> {
        if self.pos.checked_add(8)? > self.fin {
            return None;
        }
        let taille32 = self.vue.u32(self.pos, Ordre::GrosBoutien)? as usize;
        let genre: [u8; 4] = self.vue.tranche(self.pos + 4, 4)?.try_into().ok()?;

        // Trois encodages de taille : étendue (1), « jusqu'à la fin » (0), directe.
        let (entete, taille) = match taille32 {
            1 => {
                if self.pos + 16 > self.fin {
                    return None;
                }
                (16, self.vue.u64(self.pos + 8, Ordre::GrosBoutien)? as usize)
            }
            0 => (8, self.fin - self.pos),
            n => (8, n),
        };
        if taille < entete || self.pos.checked_add(taille)? > self.fin {
            return None;
        }

        let debut = self.pos;
        self.pos = debut.checked_add(taille).filter(|suivant| *suivant > debut)?;
        Some(Boite { genre, contenu: debut + entete, fin: debut + taille })
    }
}

impl<'a> Iterator for Boites<'a> {
    type Item = Boite;

    fn next(&mut self) -> Option<Boite> {
        if self.fini {
            return None;
        }
        let boite = self.prochaine();
        if boite.is_none() {
            self.fini = true;
        }
        boite
    }
}

/// Un répertoire TIFF : un compte d'entrées, les entrées, puis la position du
/// répertoire suivant.
pub struct Repertoire<'a> {
    vue: Vue<'a>,
    ordre: Ordre,
    premiere: usize,
    nombre: usize,
}

impl<'a> Repertoire<'a> {
    /// `None` si le répertoire annoncé ne tient pas dans la vue, chaînage
    /// compris : c'est cette vérification unique qui rend toutes les lectures
    /// d'entrées ensuite sûres, sans un contrôle par champ.
    pub fn a(vue: Vue<'a>, ordre: Ordre, offset: usize) -> Option<Self> {
        if offset == 0 {
            return None;
        }
        let nombre = vue.u16(offset, ordre)? as usize;
        let premiere = offset.checked_add(2)?;
        if premiere.checked_add(nombre * 12 + 4)? > vue.len() {
            return None;
        }
        Some(Repertoire { vue, ordre, premiere, nombre })
    }

    pub fn entrees(&self) -> impl Iterator<Item = Entree> + '_ {
        (0..self.nombre).filter_map(move |i| Entree::a(self.vue, self.ordre, self.premiere + i * 12))
    }

    /// Position du répertoire suivant, `0` quand la chaîne s'arrête là.
    pub fn suivant(&self) -> usize {
        self.vue.u32(self.premiere + self.nombre * 12, self.ordre).unwrap_or(0) as usize
    }
}

/// Une entrée de répertoire : douze octets qui nomment une étiquette, un type
/// et un nombre d'éléments, puis quatre octets qui portent soit la valeur, soit
/// l'endroit où elle est rangée.
#[derive(Clone, Copy)]
pub struct Entree {
    pub etiquette: u16,
    pub genre: u16,
    pub nombre: u32,
    position: usize,
}

impl Entree {
    fn a(vue: Vue, ordre: Ordre, position: usize) -> Option<Self> {
        Some(Entree {
            etiquette: vue.u16(position, ordre)?,
            genre: vue.u16(position + 2, ordre)?,
            nombre: vue.u32(position + 4, ordre)?,
            position,
        })
    }

    pub fn taille_element(&self) -> Option<usize> {
        Some(match self.genre {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        })
    }

    /// Position du premier octet de la valeur.
    ///
    /// C'est la règle du format qu'on oublie le plus volontiers : au-delà de
    /// quatre octets la valeur n'est plus dans l'entrée, qui ne contient alors
    /// qu'un renvoi.
    pub fn valeur_a(&self, vue: Vue, ordre: Ordre) -> Option<usize> {
        let total = (self.nombre as usize).checked_mul(self.taille_element()?)?;
        if total <= 4 {
            Some(self.position + 8)
        } else {
            Some(vue.u32(self.position + 8, ordre)? as usize)
        }
    }

    /// Un élément entier, lu selon le type déclaré. Les éléments sont lus un à
    /// un : une valeur tronquée n'invalide pas celles qui la précèdent.
    pub fn entier(&self, vue: Vue, ordre: Ordre, rang: usize) -> Option<u32> {
        let taille = self.taille_element()?;
        let a = self.valeur_a(vue, ordre)?.checked_add(rang.checked_mul(taille)?)?;
        match self.genre {
            1 | 2 | 6 | 7 => vue.u8(a).map(u32::from),
            3 | 8 => vue.u16(a, ordre).map(u32::from),
            4 | 9 => vue.u32(a, ordre),
            _ => None,
        }
    }

    /// La valeur brute entière, pour les types que `entier` ne sait pas rendre —
    /// texte, rationnels, blocs opaques. À l'appelant de les interpréter.
    // Encore inemployée : le lecteur de métadonnées y prendra les chaînes
    // de caractères — date de prise de vue, modèle, nom de l'objectif.
    #[allow(dead_code)]
    pub fn octets<'v>(&self, vue: Vue<'v>, ordre: Ordre) -> Option<&'v [u8]> {
        let total = (self.nombre as usize).checked_mul(self.taille_element()?)?;
        vue.tranche(self.valeur_a(vue, ordre)?, total)
    }
}
