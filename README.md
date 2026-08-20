# Tri RAW

Visionneuse de tri rapide pour fichiers RAW. Premier passage « je garde / j'écarte »
au clavier, sans dématriçage, sans réseau, sans catalogue.

Pensée pour le retour de safari ou de shooting : on vide la carte dans un dossier,
on ouvre l'appli, on tranche photo par photo. Ce qui survit part ensuite vers
DxO PureRAW ou un second passage plus fin.

## Comment c'est rapide

Un RAW ne contient pas que les données du capteur : le boîtier y écrit aussi
plusieurs images JPEG déjà développées. Sur un Canon R6 / R6 Mark II :

| Niveau | Résolution | Poids | Usage |
|---|---|---|---|
| Pleine résolution | 6000×4000 | ~4 Mo | zoom 100 % |
| Aperçu écran | 1620×1080 | ~0,6 Mo | affichage immédiat |
| Vignette | 160×120 | ~17 Ko | — |

L'appli les extrait et les envoie telles quelles au moteur de rendu, qui les
décode en natif. **Aucun dématriçage n'est effectué** : afficher une photo
revient à lire quelques mégaoctets, pas à reconstruire 24 millions de pixels.
Le repérage des aperçus dans le fichier prend de 2 à 10 µs, et le fichier est
projeté en mémoire pour ne lire que les pages utiles (~4 Mo au lieu de 30).

L'affichage est progressif : l'aperçu léger paraît presque immédiatement, la
pleine résolution le remplace dès qu'elle est décodée. L'interface ne bloque
jamais, même depuis une carte mémoire.

Formats gérés : CR3 et CR2 (Canon), et les RAW à conteneur TIFF — ARW, NEF,
DNG, ORF, RW2… Le CR3 passe par son conteneur ISO BMFF.

## Raccourcis

| Touches | Effet |
|---|---|
| `K` `↑` | Garder et avancer |
| `X` `↓` `⌫` | Écarter et avancer |
| `→` `Espace` | Suivante sans juger |
| `←` | Précédente |
| `Z` | Zoom 100 % — un pixel d'image par pixel d'écran |
| `0` | Ajuster à l'écran |
| molette / glisser | Zoom progressif / déplacement |
| double-clic | Zoom 100 % sur le point visé |
| `U` `⌘Z` | Annuler le dernier verdict |
| `F` | Plein écran |
| `R` | Révéler dans le Finder |
| `⌘O` | Ouvrir un autre dossier |
| `?` | Aide |

Le niveau de zoom **persiste d'une photo à l'autre** : c'est ce qui permet de
comparer la netteté sur une rafale sans re-zoomer à chaque image.

## Ce que fait le tri sur le disque

Rien n'est supprimé.

- **Garder** ne déplace rien. La photo reste où elle est.
- **Écarter** déplace le fichier dans `_rejet/`, créé à côté des photos. Sur un
  même volume c'est un renommage : instantané quelle que soit la taille du RAW.
- Les **fichiers compagnons** suivent : `.xmp`, `.dop` (DxO), JPEG jumeau.
- `⌘Z` remet le fichier à sa place.
- Les verdicts sont notés dans `.raw-triage.json`, ce qui permet de reprendre un
  tri interrompu là où il s'est arrêté.

Quand le tri est fini et que vous êtes sûr, supprimez `_rejet/` à la main. C'est
volontairement la seule étape destructive, et elle vous appartient.

> Si vous triez directement depuis la carte mémoire, le déplacement devient une
> copie suivie d'une suppression — plus lent et plus risqué. Copiez d'abord sur
> le disque.

## Développement

Prérequis : Rust et Node (uniquement pour construire, pas pour utiliser).

```sh
npm install
npm run app       # lance en mode développement
npm run bundle    # produit RawTriage.app + le .dmg
```

Le paquet se trouve dans `src-tauri/target/release/bundle/`.

## Installer sur un autre Mac

Copiez le `.dmg`, glissez l'appli dans Applications. Aucune dépendance à
installer : le binaire est natif et l'interface utilise le moteur de rendu de
macOS.

L'appli n'étant pas signée par un compte développeur Apple, macOS la bloque au
premier lancement. Une fois pour toutes :

```sh
xattr -dr com.apple.quarantine /Applications/RawTriage.app
```

## Structure

```
src/                  interface (TypeScript, sans framework)
src-tauri/src/
  extract.rs          repérage des aperçus JPEG dans les RAW (BMFF + TIFF)
  session.rs          état du tri, déplacements réversibles
  lib.rs              commandes et service des images
```
