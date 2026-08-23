# Feuille de route

Document de travail, ordonné par valeur pour un usage précis : le tri du soir en
safari, et la publication de quelques photos par jour sur Polarsteps.

Les points marqués **vérifié** l'ont été sur des CR3 réels de Canon R6 et
R6 Mark II. Les autres sont des intentions, pas des certitudes.

## Sur les boîtiers

- **Heure d'été — réglée.** Les fichiers d'essai déclaraient un décalage d'une
  heure faux, l'heure affichée étant juste : le réglage saisonnier n'avait pas
  été activé. Sans conséquence pour le classement, qui se fonde sur l'heure
  murale, mais tout ce qui ramène à l'heure universelle en dépendait.
- **Synchroniser l'horloge des deux boîtiers.** **Vérifié : 48 h d'écart** entre
  les fichiers du R6 et du R6 Mark II d'une même série. Tout classement
  chronologique, et donc tout groupement par rafale, en dépend.
- **Géomarquage — écarté, et sans conséquence.** Le boîtier n'a pas de
  récepteur ; le seul moyen serait une liaison Bluetooth permanente avec le
  téléphone, dont la batterie est déjà prise par le suivi de trajet.
  Or ce suivi enregistre la trace de toute façon : associer les photos à une
  position reste possible après coup, en la recoupant avec l'heure de prise de
  vue — ce que le réglage ci-dessus rend maintenant exact. Rien à faire sur le
  terrain, la même information au retour.

> **État au 23 août 2026** : tout le premier rang est en place — socle,
> classement chronologique, réglages affichés, salves, sélection — plus
> l'importation d'une carte, la proposition de mise à jour, et deux points du
> second rang : la comparaison côte à côte et le signalement des hautes
> lumières brûlées. Restent au second rang la bande de vignettes et la
> restauration globale.
>
> L'application a été éprouvée sur deux mille photos, où le recensement prend
> moins d'une centaine de millisecondes.
>
> Le gel de la fenêtre pendant ce recensement, un temps considéré comme le
> dernier point faible, est **écarté** : il passe inaperçu à l'usage et une
> ouverture d'une dizaine de secondes serait tolérée, alors que la corriger
> demanderait de rendre l'ouverture asynchrone — ce qui ouvrirait la course que
> son caractère synchrone empêche aujourd'hui, un verdict parti pour l'ancien
> dossier pouvant atterrir dans le nouveau. Mauvais échange.

## Tier 1 — avant le départ

### 0. Le socle : lire les métadonnées une fois, les garder — FAIT

Les trois points suivants — classer par date, afficher les données de prise de
vue, exporter un JPEG utilisable — lisent les mêmes blocs du même fichier. Les
traiter séparément produirait trois lecteurs jetables.

Il y a déjà de quoi être vigilant : le parcours du conteneur et la lecture des
structures TIFF existent en deux exemplaires, dans le repérage des aperçus et
dans la lecture du collimateur. Un troisième usage justifie de mettre ce socle
en commun d'abord, puis d'écrire au-dessus un seul module de métadonnées.

**Ce qu'il faut mettre en commun, et rien de plus** : les lectures primitives,
le parcours des en-têtes de boîtes, et une marche générique dans les répertoires
TIFF. Pas un moteur unifié : les trois usages divergent — l'un collecte toutes
les images où qu'elles soient, l'autre vise une boîte connue, le troisième
cherchera des étiquettes précises. Si la mise en commun devient plus grosse que
le module qu'elle prépare, c'est qu'elle est allée trop loin.

**Écrire les tests avant de déplacer le code.** Les huit tests existants ne
couvrent que les déplacements de fichiers : le repérage des aperçus et la
lecture du collimateur n'en ont aucun, et ce sont eux qu'on va remanier. Les
prendre pour contrat de non-régression ne protégerait donc rien de ce qui bouge.
Les photos d'essai pèsent trop lourd pour servir de référence versionnée ; la
voie est de fabriquer dans le test un conteneur minimal — en-tête de type,
piste, tables de position et de taille — portant une petite image, et d'y
vérifier ce qui est retrouvé.

**Deux blocs à lire, pas un.** Vérifié sur les fichiers d'essai :

| Bloc | Ce qu'il porte | Pour quoi |
|---|---|---|
| `CMT1` | orientation, marque, modèle | export |
| `CMT2` | date et fraction de seconde, vitesse, ouverture, sensibilité, focale, correction | tri, rafales, affichage |
| `CMT3` | collimateur autofocus | déjà lu |
| `CMT4` | position | export plaçable sur une carte |

Deux pièges, tous deux vérifiés sur les fichiers d'essai, et tous deux menant au
même genre de défaut silencieux à l'export :

- L'orientation vit dans `CMT1`, pas dans `CMT2`. S'en tenir au second
  exporterait des photos verticales couchées.
- La position vit dans `CMT4`, un bloc **déjà présent** dans les fichiers, ne
  portant pour l'instant que le numéro de version de la norme puisque le
  géomarquage était inactif. Une fois celui-ci activé, les coordonnées s'y
  écriront : ne lire que `CMT1` et `CMT2` produirait des photos que rien ne
  permettrait de situer.

Tous les champs sont à traiter comme facultatifs : un fichier sans position, ou
sans fraction de seconde, ne doit rien interrompre.

**Garder ce qui a été lu.** Chaque affichage rouvre aujourd'hui le fichier et
refait l'analyse, trois à quatre fois par photo. C'était sans conséquence tant
qu'on n'y touchait que la photo courante ; ça cesse de l'être dès qu'on lit les
métadonnées des trois mille images au recensement. Un cache par photo dans la
session — métadonnées, position des aperçus, collimateur — sert les quatre
points d'un coup et supprime ces relectures.

**Prévoir le coût du recensement.** Quelques centaines de microsecondes par
fichier sur disque interne, mais sur un disque externe au camp la latence
domine : trois mille ouvertures peuvent demander plusieurs secondes. Le
recensement se parallélise sans difficulté, chaque fichier étant indépendant.

Entre paralléliser et afficher avant d'avoir trié, il faut paralléliser, et la
raison est plus forte qu'une question de confort : **toute l'interface désigne
les photos par leur rang** — la demande d'image, le verdict, le collimateur.
Réordonner la liste pendant qu'un verdict ou une requête d'image est en cours,
c'est appliquer une décision au mauvais fichier. Le recensement doit donc rendre
une liste déjà figée.

Cette contrainte dépasse le recensement : les points 3 et 5 proposent des vues
groupées par rafale ou réduites aux sélections, c'est-à-dire réordonnées ou
filtrées. **Les désigner par un identifiant stable plutôt que par un rang est un
préalable à ces deux points**, faute de quoi le même défaut réapparaîtra là.

### 1. Classer par date de prise de vue, non par nom de fichier — FAIT

**Vérifié, et c'est un défaut réel dès aujourd'hui.** Avec deux boîtiers, l'ordre
alphabétique entrelace les séries et détruit la chronologie : sur les fichiers
d'essai, l'ordre par nom n'a aucun rapport avec l'ordre de prise de vue. Un
compteur qui rebouclerait de 9999 à 0001 en pleine mission produirait le même
désordre.

C'est un prérequis du groupement par rafale, qui serait sinon faux par
construction. À traiter en premier.

Repose sur le socle décrit au point 0 : la date se lit au recensement, une fois
par fichier, et reste disponible pour le reste de la session.

### 2. Export — sans objet dans les deux cas d'usage

**Écarté après examen.** Il n'y a rien à exporter, quel que soit le réglage de
prise de vue :

- en prise de vue simultanée, le JPEG du boîtier accompagne déjà le RAW ; une
  photo retenue a son JPEG à côté d'elle, prêt à être publié ;
- en RAW seul, les photos retenues passent par un logiciel de développement,
  qui produit les fichiers finaux.

Ce point portait le seul chantier conséquent d'avant le départ — la fabrication
d'un segment de métadonnées pour un aperçu extrait, ce dernier n'en contenant
aucun. Il disparaît avec lui.

À rouvrir seulement s'il fallait publier depuis un RAW seul sans passer par un
développement, ce qui ne correspond à aucun usage prévu. Le nécessaire est
consigné plus haut, et une recopie des métadonnées d'un fichier vers l'autre
suffirait, sans code dédié.

### 3. Grouper par rafale — FAIT

À quarante images par seconde, on ne juge pas des photos mais des séries.
Grouper sur l'écart de prise de vue, afficher le rang dans la rafale, permettre
de sauter de rafale en rafale, et écarter d'un geste tout le reste d'une série
dont on a retenu une image.

**Précision vérifiée** : la date à la seconde ne suffit pas — quarante images y
tiennent. Il faut la fraction de seconde, présente dans les fichiers d'essai
(`15:51:04.49`).

**Calibré sur de vraies rafales** (21 photos, R6 Mark II, cadence basse) :

| | nombre | plus court | plus long |
|---|---|---|---|
| écarts dans une rafale | 14 | 0,29 s | 0,34 s |
| écarts entre rafales | 6 | 1,83 s | 6,73 s |

Rien entre 0,34 et 1,83 seconde : la séparation est franche. **Un seuil d'une
seconde** laisse une marge de trois fois au-dessus des écarts internes tout en
distinguant deux rafales rapprochées — préférable à une seconde et demie, dont
le plus petit écart observé entre rafales n'est pas si loin. À cadence élevée,
les écarts internes tomberaient vers vingt-cinq millisecondes, ce qui élargit
encore la marge. À rendre ajustable malgré tout.

### 4. Afficher les données de prise de vue — FAIT

Vitesse, ouverture, sensibilité, focale, correction d'exposition. Pour
l'objectif, lire le nom qu'il déclare lui-même plutôt que la table de
correspondance du boîtier : celle-ci désigne le Sigma 150-600 comme un
« 70-200 ou autre objectif Sigma ». Juger un flou
au 600 mm sans savoir si l'on était au 1/250 ou au 1/2500, c'est deviner : la
vitesse dit si le flou vient du bougé, la sensibilité si le grain est normal.

Les valeurs viennent du socle du point 0. Une fois celui-ci en place, il ne
reste que les étiquettes à lire et l'affichage à écrire : peu de code, beaucoup
de valeur.

### 5. Un troisième état : la sélection — FAIT

Garder n'est pas choisir. Le soir : garder pour l'archive, sélectionner les deux
ou trois images du jour, puis une revue des seules sélections.

**Justifié par le volume réel, contrairement à ce qu'on avait d'abord estimé.**
Une journée compte deux mille photos, non trois cents : à quinze pour cent de
conservation, il en reste près de trois cents, où retrouver les dix ou quinze à
publier serait un second tri. Le choix doit de surcroît se faire avant le
développement, qui demande une dizaine de secondes par image — personne ne le
lance sur trois cents photos au bivouac.

Retenu sans vue filtrée, donc sans avoir à désigner les photos autrement que
par leur rang : `P` marque, et le bilan de fin propose de rassembler les
retenues dans un sous-dossier, exactement comme les écartées.

## Tier 2 — si le temps le permet

### 6. Comparer deux images côte à côte — FAIT

Deux photos d'une même rafale, zoom et déplacement liés, centrés sur le
collimateur. C'est la manière naturelle de trancher entre deux images presque
identiques.

Réalisé en tournoi : la référence à gauche, les prétendantes défilent à droite
(`←` `→`), les verdicts jugent la droite, `⇥` la promeut référence, et `↵`
tranche la salve en faveur de la référence. Chaque volet se recale sur **son
propre** collimateur — le sujet dérive dans le cadre au fil d'une rafale, un
cadrage commun le perdrait de vue. La superposition à curseur (avant/après) a
été écartée : elle suppose des images alignées au pixel, ce que deux photos
d'une rafale ne sont jamais.

Réalisé sans identifiant stable, contrairement à ce que le point 0 anticipait :
les volets désignent leurs photos par leur rang, comme le reste de l'interface,
et la liste ne se réordonne ni ne se filtre jamais pendant le mode.

### 7. Bande de vignettes

Les vignettes de 17 Ko sont déjà repérées dans les fichiers. À noter : le niveau
correspondant vient d'être retiré du code, faute d'usage — il faudra le rétablir.

### 8. HDR-PQ — sans objet pour l'instant

**Vérifié sur les fichiers réels : le mode n'est pas utilisé.** Tous sont en
sRGB, plage dynamique étendue désactivée, et leur aperçu pleine résolution est
un JPEG ordinaire, correctement trouvé.

À garder en mémoire seulement si ce réglage changeait. Ce ne serait alors pas un
simple ajustement d'en-tête : l'aperçu y est un flux HEVC nu, qu'il faudrait
envelopper dans un conteneur valide.

### 9. Signaler les hautes lumières brûlées — FAIT

Un clignotement sur les zones sans matière. Les contre-jours de savane pardonnent
peu, et une zone brûlée ne se récupère pas au développement.

Fait sur l'aperçu écran — deux mégapixels cernent des plages, pas des pixels —
avec un seuil à 250 sur les trois canaux à la fois. La lecture des pixels
depuis un canvas exigeait d'ouvrir le protocole `raw://` au CORS, ce que le
backend fait désormais sur toutes ses réponses. Le signal porte sur le JPEG
embarqué, légèrement pessimiste par rapport au RAW : le bon sens pour trier.

### 10. Rétablir la restauration globale

La fonction existait et a été retirée faute d'être reliée à l'interface. Utile
pour rattraper un dossier trié par erreur — avec une confirmation, puisqu'elle
déplace tout.

### 13. Proposer les mises à jour — FAIT

Au lancement, l'application lit la dernière version publiée sur GitHub — la
redirection de `releases/latest` suffit, sans API ni jeton, le dépôt étant
passé public le 23 août 2026 — et propose un bandeau quand elle est en retard.

Le point décisif n'est pas la vérification, c'est le téléchargement : fait par
l'application et non par un navigateur, le `.dmg` ne porte pas l'attribut de
quarantaine, et Gatekeeper l'accepte sans le `xattr` qui s'imposait à chaque
installation. Mettre à jour se résume à : bandeau → Télécharger → glisser dans
Applications.

Hors connexion — le cas d'usage même de l'application — la vérification
s'éteint en silence : pas de bandeau, pas d'erreur, rien qui retienne le tri.

**Écarté pour l'instant, à réexaminer après le voyage** : la mise à jour
in-app complète (`tauri-plugin-updater` — clés de signature à garder, CI de
release, artefacts dédiés : trop de machinerie à dix jours d'un départ) et la
signature Apple (99 €/an, qui ne se justifierait que si l'application trouvait
un public au-delà de ses deux Mac).

## Tier 3 — après le voyage

### 11. Note de netteté automatique

Mesurer la netteté sur la zone du collimateur pour pré-classer une rafale et
désigner la meilleure image. C'est le prolongement naturel de tout le reste, mais
c'est un vrai chantier : décodage partiel en Rust, choix d'une mesure, calibrage.
Pas à deux semaines d'un départ.

### 12. Mode importation — FAIT

Fait, et remonté du troisième rang : la question « faut-il trier depuis la
carte ? » s'est posée pour de bon. La réponse est non — la carte est l'unique
exemplaire pendant tout le tri, et elle resterait pleine, donc impossible à
reformater le soir même. Le gain n'aurait été que de quelques minutes de copie.

L'importation rend cette copie indolore : elle reprend tout le contenu, aplatit
les dossiers du boîtier, écarte les fichiers de service semés sur les cartes en
exFAT, vérifie chaque copie par sa taille, nomme le dossier d'après le jour de
la prise de vue, et ouvre le tri dessus.
