# Tri RAW

Visionneuse de tri rapide pour fichiers RAW. Premier passage « je garde / j'écarte »
au clavier, en local, sans réseau et sans catalogue.

Pensée pour le retour de safari ou de shooting : on vide la carte dans un dossier,
on ouvre l'appli, on tranche photo par photo. Ce qui survit part ensuite vers
DxO PureRAW ou un second passage plus fin.

macOS Apple Silicon. Testé sur des CR3 de Canon R6 et R6 Mark II.

## Pourquoi c'est rapide

Un RAW ne contient pas que les données du capteur : le boîtier y écrit aussi
plusieurs images JPEG déjà développées. Sur un Canon R6 Mark II :

| Niveau | Résolution | Poids | Usage |
|---|---|---|---|
| Pleine résolution | 6000×4000 | ~4 Mo | zoom 100 % |
| Aperçu écran | 1620×1080 | ~0,6 Mo | affichage immédiat |
| Vignette | 160×120 | ~17 Ko | — |

L'appli les extrait et les envoie telles quelles au moteur de rendu, qui les
décode en natif. **Aucun dématriçage n'est effectué** : afficher une photo
revient à lire quelques mégaoctets, pas à reconstruire 24 millions de pixels.
Le repérage des aperçus dans le fichier prend de 2 à 10 µs, et le fichier est
projeté en mémoire pour ne lire que les pages utiles — environ 4 Mo au lieu de 30.

L'affichage est progressif : l'aperçu léger paraît presque immédiatement, la
pleine résolution le remplace dès qu'elle est décodée. L'interface ne bloque
jamais, même depuis une carte mémoire.

Formats gérés : CR3 et CR2 (Canon), et les RAW à conteneur TIFF — ARW, NEF,
DNG, ORF, RW2… Les CR3 passent par leur conteneur ISO BMFF, les autres par
leurs répertoires TIFF.

## Importer une carte

Trier depuis la carte reviendrait à manipuler l'unique exemplaire des photos
pendant toute la durée du tri, et laisserait la carte pleine — donc impossible
à reformater le soir même. Copier d'abord coûte quelques minutes ; c'est le
prix d'une carte qui repart vide et de photos qui existent à deux endroits.

À l'ouverture, les cartes montées sont proposées d'emblée. L'importation :

- reprend **tout** le contenu de `DCIM`, sans trier sur l'extension — une vidéo
  qu'on ne saurait pas classer serait perdue au reformatage ;
- **aplatit** les dossiers du boîtier, en numérotant les homonymes plutôt qu'en
  écrasant ;
- ignore les fichiers de service que macOS sème sur les cartes en exFAT — il y
  en a un par photo ;
- **vérifie chaque copie** en comparant les tailles, et refuse de dire que la
  carte peut être reformatée si l'une d'elles diffère ;
- nomme le dossier d'après le **jour de la prise de vue**, non celui de
  l'importation : une carte vidée après minuit appartient à la veille ;
- ouvre le tri dessus une fois terminé.

## L'ordre des photos

Les photos sont classées par **instant de prise de vue**, non par nom de
fichier. Avec deux boîtiers, l'ordre des noms entrelace les séries et n'a aucun
rapport avec la chronologie.

Les instants sont lus à l'ouverture, plusieurs fichiers de front, et l'ordre est
figé avant tout affichage. Les photos dont la date ne se lit pas ferment la
liste plutôt que de l'ouvrir.

L'heure retenue est celle qu'affiche le boîtier, sans appliquer le décalage
horaire qu'il déclare. Ce décalage s'est révélé faux sur les fichiers d'essai —
réglage d'heure d'été oublié — alors que l'heure elle-même était juste, et rien
dans le fichier ne permet de savoir de quel côté est l'erreur.

## Les salves

À quarante images par seconde, on ne juge pas des photos mais des séries. Les
prises séparées de moins d'une seconde forment une salve, dont la place est
rappelée en haut (« salve 3/17 »). `]` et `[` sautent de l'une à l'autre, et
`↵` retient l'image affichée en écartant tout le reste de sa salve — le tout se
défaisant d'une seule annulation.

Le seuil d'une seconde est mesuré, non deviné : sur des séries réelles, les
écarts au sein d'une salve ne dépassent pas un tiers de seconde tandis que deux
salves sont séparées d'au moins une seconde et huit dixièmes.

Un changement de boîtier rompt la salve, même à quelques centièmes d'intervalle :
deux appareils suivant la même scène ne forment pas une série continue.

## Les réglages de prise de vue

Vitesse, focale, ouverture, sensibilité, correction, puis le grossissement : en
colonne sur le bord gauche de l'image, une valeur par ligne. La vitesse et la
focale viennent en tête, parce que c'est leur rapport qui dit si un flou vient
du bougé.

Rien ne s'efface tout seul : `I` retire tout l'habillage d'un coup — barres
comprises — et le remet. Le tri va vite, on décide sur ce qu'on voit, et
découvrir l'image nue reste l'exception.

## Le collimateur autofocus

Au long télé, le sujet occupe une petite part du cadre. Arriver au zoom 100 %
au centre de l'image obligerait à aller le chercher à la main sur chaque photo
d'une rafale.

Le boîtier a déjà noté où il a fait la mise au point. L'appli lit ces zones et
**amène le zoom directement dessus**. Changer de photo en restant agrandi recale
le cadrage sur le sujet de la nouvelle : sur une rafale il se déplace, et un
cadrage figé le perdrait de vue.

Les zones sont dessinées en crochets d'angle, verts quand le boîtier signale
qu'elles ont accroché.

La zone épouse le sujet détecté : mesurée entre 3,6 % et 16 % de la largeur de
l'image selon les fichiers, et pas toujours carrée. Ce n'est donc pas un
collimateur ponctuel mais l'emprise de ce que le boîtier a reconnu.

Seules les zones ayant **accroché** sont dessinées. Dans les modes à
collimateur étendu, le boîtier décrit toute la grille du capteur — plusieurs
centaines de zones dont une seule a fait le point : les tracer toutes
couvrirait la photo d'un quadrillage.

> Ce repère indique où le boîtier a **visé**, pas si la photo est **nette**.
> À 600 mm, l'œil peut être pile sous le collimateur et l'image floue de bougé.
> C'est un point de départ pour le regard, pas un verdict.

Lecture faite sans dépendance externe, depuis les notes constructeur du fichier.
Les valeurs concordent avec celles d'exiftool sur l'ensemble des photos d'essai.

## Les hautes lumières brûlées

`B` fait clignoter en rouge les blancs sans matière — les trois canaux saturés
ensemble. Les contre-jours pardonnent peu, et une zone brûlée ne se récupère
pas au développement : mieux vaut le voir au tri qu'au retour.

L'analyse se fait sur l'aperçu écran, largement suffisant pour cerner des
plages, et le réglage persiste d'une photo à l'autre. Le signal porte sur le
JPEG embarqué : le RAW garde souvent un peu plus de marge que lui, le
clignotement est donc légèrement pessimiste — le bon sens pour trier.

## Comparer deux images

Dans une salve, les dernières candidates se ressemblent trop pour être jugées
de mémoire. `C` ouvre la comparaison : la photo courante à gauche — la
référence — et sa suivante à droite. `←` et `→` font défiler la photo de
droite, les verdicts (`K`, `X`, `P`) la jugent, et `⇥` en fait la nouvelle
référence quand elle l'emporte. `↵` conclut le tournoi : la référence est
retenue, le reste de sa salve écarté.

Le zoom et le déplacement sont liés, mais chaque volet se recale sur **son
propre** collimateur : d'une image à l'autre, le sujet dérive dans le cadre,
et c'est justement lui qu'on veut garder sous les yeux dans les deux volets.
Chaque volet affiche sa vitesse et sa sensibilité — ce qui départage deux
images d'une même scène, le reste n'ayant pas changé entre elles.

## Raccourcis

| Touches | Effet |
|---|---|
| `K` `↑` | Garder et avancer |
| `X` `↓` `⌫` | Écarter et avancer |
| `P` | Retenir pour publication |
| `→` `Espace` | Suivante sans juger |
| `←` | Précédente |
| `Z` | Zoom 100 % sur le collimateur — un pixel d'image par pixel d'écran |
| `0` | Ajuster à l'écran |
| `A` | Afficher ou masquer le collimateur |
| `B` | Signaler les hautes lumières brûlées |
| `I` | Découvrir l'image seule, ou tout réafficher |
| `N` | Prochaine photo non jugée |
| `]` `[` | Salve suivante · précédente |
| `↵` | Retenir celle-ci, écarter le reste de la salve |
| `C` | Comparer côte à côte avec la suivante |
| `⇥` | En comparaison : la droite devient la référence |
| `S` | Récapitulatif du tri |
| molette / glisser | Zoom progressif / déplacement |
| double-clic | Zoom 100 % sur le point visé |
| `U` `⌘Z` | Annuler le dernier geste — une salve entière compte pour un |
| `F` | Plein écran |
| `R` | Révéler dans le Finder |
| `⌘O` | Ouvrir un autre dossier |
| `?` | Aide |

Le niveau de zoom **persiste d'une photo à l'autre** : c'est ce qui permet de
comparer la netteté sur une rafale sans re-zoomer à chaque image.

## Retenir pour publication

Garder n'est pas choisir. Sur une journée de deux mille photos, il en reste
quelques centaines après le tri — y retrouver le soir les dix ou quinze à
publier serait un second tri.

`P` retient donc une photo au passage, au moment où on la voit. Une retenue est
une gardée : c'est un choix parmi elles, pas un verdict concurrent. Rien ne
bouge pendant le tri.

À la fin, le bilan propose de rassembler les retenues dans `_selection/`. Ce
dossier se glisse directement dans un logiciel de développement, sans avoir à
retrouver quoi que ce soit.

## Ce que fait le tri sur le disque

Rien n'est supprimé.

- **Garder** ne déplace rien. La photo reste où elle est.
- **Retenir** ne déplace rien non plus, jusqu'au rassemblement demandé depuis
  le bilan, qui range les retenues dans `_selection/` avec leurs compagnons.
- **Écarter** déplace le fichier dans `_rejet/`, créé à côté des photos. Sur un
  même volume c'est un renommage : instantané quelle que soit la taille du RAW.
- Les **fichiers compagnons** suivent : `.xmp`, `.dop` (DxO), JPEG jumeau.
- `⌘Z` remet le fichier à sa place.
- Les verdicts sont notés dans `.raw-triage.jsonl`, ce qui permet de reprendre un
  tri interrompu là où il s'est arrêté.

Quand le tri est fini et que vous êtes sûr, supprimez `_rejet/` à la main. C'est
volontairement la seule étape destructive, et elle vous appartient.

> Si vous triez directement depuis la carte mémoire, le déplacement devient une
> copie suivie d'une suppression — plus lent et plus risqué. Copiez d'abord sur
> le disque.

## Limites connues

- **HDR-PQ** : dans ce mode, Canon écrirait l'aperçu pleine résolution en HEIF
  et non en JPEG ; il ne serait pas trouvé, et le zoom 100 % retomberait sur
  l'aperçu 1620×1080. Non rencontré à ce jour — les fichiers d'essai sont tous
  en sRGB, HDR désactivé.
- **Autofocus multi-zones** : le code affiche toutes les zones actives, mais n'a
  été confronté qu'à des fichiers n'en déclarant qu'une, y compris en conditions
  réelles.
- Un boîtier qui n'embarque pas de JPEG pleine résolution reste triable, mais son
  zoom 100 % sera limité à la résolution de l'aperçu disponible.
- L'application n'est pas signée par un compte développeur Apple.

## Tests

```sh
cd src-tauri && cargo test
```

Ils couvrent le module qui déplace les fichiers : compagnons emmenés avec le
RAW, annulation qui remet tout en place, journal relu et condensé, homonyme
déjà présent dans `_rejet/` qui n'est pas écrasé.

## Construire

Prérequis : Rust et Node — pour construire seulement, pas pour utiliser.

```sh
npm install
npm run app       # lance en mode développement
npm run bundle    # produit RawTriage.app et le .dmg
```

Le paquet se trouve dans `src-tauri/target/release/bundle/`.

On peut aussi ouvrir un dossier directement au lancement, en le passant en
argument ou via la variable `RAW_TRIAGE_FOLDER`.

## Installer sur un autre Mac

Copiez le `.dmg`, glissez l'appli dans Applications. Aucune dépendance à
installer : le binaire est natif et l'interface utilise le moteur de rendu de
macOS.

L'application n'étant pas signée par Apple, macOS bloque au premier lancement
une copie téléchargée **par un navigateur** — c'est lui qui pose l'attribut de
quarantaine. Une fois, pour cette installation :

```sh
xattr -dr com.apple.quarantine /Applications/RawTriage.app
```

Un `.dmg` copié autrement — AirDrop, `curl`, ou la mise à jour intégrée
ci-dessous — ne porte pas cet attribut et s'ouvre sans manipulation.

## Mettre à jour

Au lancement, l'application compare sa version à la dernière publiée sur
GitHub. S'il en existe une plus récente, un bandeau discret le propose ;
**Télécharger** récupère le `.dmg` dans Téléchargements et l'affiche dans le
Finder — il ne reste qu'à le glisser dans Applications et relancer. Ni
navigateur ni terminal : le fichier étant téléchargé par l'application
elle-même, Gatekeeper l'accepte tel quel.

La vérification part en arrière-plan, quelques secondes après l'ouverture.
Sans réseau — c'est le cas d'usage : le tri du soir en voyage — elle s'éteint
en silence : pas de bandeau, pas de message, pas d'attente.

## Structure

```
src/                  interface (TypeScript, sans framework)
src-tauri/src/
  extract.rs          repérage des aperçus JPEG dans les RAW (BMFF + TIFF)
  afpoint.rs          lecture du collimateur autofocus
  session.rs          état du tri, déplacements réversibles
  lib.rs              commandes et service des images
```

## Suite

Les évolutions envisagées sont dans [ROADMAP.md](ROADMAP.md) : comparaison de
deux images côte à côte, signalement des hautes lumières brûlées, note de
netteté automatique sur la zone du collimateur.

## Licence

MIT.
