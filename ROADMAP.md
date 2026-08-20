# Feuille de route

Document de travail, ordonné par valeur pour un usage précis : le tri du soir en
safari, et la publication de quelques photos par jour sur Polarsteps.

Les points marqués **vérifié** l'ont été sur des CR3 réels de Canon R6 et
R6 Mark II. Les autres sont des intentions, pas des certitudes.

## Avant le départ, sur les boîtiers

Rien à coder, mais sans ça le reste ne servira à rien.

- **Activer le géomarquage** via Canon Camera Connect en Bluetooth. **Vérifié :
  aucune donnée GPS dans les fichiers d'essai** — le R6 Mark II n'a pas de
  récepteur intégré. Sans cette étape, aucun export ne pourra être placé sur une
  carte, quoi que fasse l'application.
- **Synchroniser l'horloge des deux boîtiers.** **Vérifié : 48 h d'écart** entre
  les fichiers R6 et R6 Mark II d'une même série. Tout classement chronologique,
  et donc tout groupement par rafale, en dépend.

## Tier 1 — avant le départ

### 1. Classer par date de prise de vue, non par nom de fichier

**Vérifié, et c'est un défaut réel dès aujourd'hui.** Avec deux boîtiers, l'ordre
alphabétique entrelace les séries et détruit la chronologie : sur les fichiers
d'essai, l'ordre par nom n'a aucun rapport avec l'ordre de prise de vue. Un
compteur qui rebouclerait de 9999 à 0001 en pleine mission produirait le même
désordre.

C'est un prérequis du groupement par rafale, qui serait sinon faux par
construction. À traiter en premier.

Suppose de lire la date de chaque fichier au recensement : une ouverture par
photo, quelques centaines de microsecondes, soit une fraction de seconde sur
trois mille images.

### 2. Export JPEG en une touche

Écrire l'aperçu pleine résolution dans `_export/`. La tranche est déjà localisée
par `extract.rs` : c'est une copie, sans dématriçage.

**Point bloquant vérifié.** Le flux extrait d'un CR3 ne contient que ses tables
de quantification et de Huffman, son en-tête de trame, puis les données
comprimées. **Aucun segment APP1, donc aucune métadonnée** : ni date, ni
orientation, ni position. Exporté tel quel, le fichier n'a pas de date de prise
de vue et se placerait n'importe où sur une frise chronologique.

Il faut donc fabriquer un segment APP1. Plutôt que de fusionner les blocs de
métadonnées du CR3 — deux structures TIFF distinctes dont il faudrait recalculer
tous les renvois — il est plus simple d'en écrire un depuis rien, avec les seules
étiquettes utiles : date de prise de vue, orientation, marque, modèle, position
si elle existe. Les valeurs se lisent là où le collimateur est déjà lu.

L'orientation compte autant que la date : sans elle, les photos verticales
sortiraient couchées.

### 3. Grouper par rafale

À quarante images par seconde, on ne juge pas des photos mais des séries.
Grouper sur l'écart de prise de vue, afficher le rang dans la rafale, permettre
de sauter de rafale en rafale, et écarter d'un geste tout le reste d'une série
dont on a retenu une image.

**Précision vérifiée** : la date à la seconde ne suffit pas — quarante images y
tiennent. Il faut la fraction de seconde, présente dans les fichiers d'essai
(`15:51:04.49`).

**Non calibré** : aucune des photos d'essai n'est une vraie rafale, l'écart le
plus court y étant de trois secondes et demie. Le seuil devra être réglé sur de
vraies séries, et sans doute rendu ajustable.

### 4. Afficher les données de prise de vue

Vitesse, ouverture, sensibilité, focale, correction d'exposition. Juger un flou
au 600 mm sans savoir si l'on était au 1/250 ou au 1/2500, c'est deviner : la
vitesse dit si le flou vient du bougé, la sensibilité si le grain est normal.

Les valeurs sont dans le même bloc que le collimateur, déjà atteint et déjà
analysé. Peu de code, beaucoup de valeur.

### 5. Un troisième état : la sélection

Garder n'est pas choisir. Le soir : garder pour l'archive, sélectionner les deux
ou trois images du jour. Puis une revue des seules sélections, et un export
groupé — ce qui rejoint le point 2.

## Tier 2 — si le temps le permet

### 6. Comparer deux images côte à côte

Deux photos d'une même rafale, zoom et déplacement liés, centrés sur le
collimateur. C'est la manière naturelle de trancher entre deux images presque
identiques.

### 7. Bande de vignettes

Les vignettes de 17 Ko sont déjà repérées dans les fichiers. À noter : le niveau
correspondant vient d'être retiré du code, faute d'usage — il faudra le rétablir.

### 8. HDR-PQ

**À ne pas croire gratuit.** L'idée serait de servir l'aperçu tel quel puisque
macOS décode le HEIC nativement. Mais dans un CR3 en HDR-PQ, l'aperçu n'est pas
un fichier HEIC autonome : c'est un flux HEVC nu dans le conteneur. Le servir
tel quel ne suffira pas — il faudrait lui reconstruire un conteneur HEIF valide
autour. Faisable, mais c'est un chantier, pas un ajustement.

À vérifier d'abord : est-ce que ce mode est même utilisé ? Si les photos de
safari sont en JPEG standard, le sujet disparaît.

### 9. Signaler les hautes lumières brûlées

Un clignotement sur les zones sans matière. Les contre-jours de savane pardonnent
peu, et une zone brûlée ne se récupère pas au développement.

### 10. Rétablir la restauration globale

La fonction existait et a été retirée faute d'être reliée à l'interface. Utile
pour rattraper un dossier trié par erreur — avec une confirmation, puisqu'elle
déplace tout.

## Tier 3 — après le voyage

### 11. Note de netteté automatique

Mesurer la netteté sur la zone du collimateur pour pré-classer une rafale et
désigner la meilleure image. C'est le prolongement naturel de tout le reste, mais
c'est un vrai chantier : décodage partiel en Rust, choix d'une mesure, calibrage.
Pas à deux semaines d'un départ.

### 12. Mode importation

Carte mémoire vers dossier daté, avec vérification de copie, puis ouverture
directe du tri. Supprime la seule étape encore manuelle, et évite de trier
depuis la carte — ce que l'application déconseille aujourd'hui par écrit.
