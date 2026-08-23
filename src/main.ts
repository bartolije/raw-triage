/**
 * Interface de tri.
 *
 * Le backend expose les aperçus déjà présents dans les RAW via des URL
 * `raw://localhost/<niveau>/<index>`. Le WebView les décode en natif, ce qui
 * rend l'affichage suffisamment rapide pour enchaîner les photos au clavier.
 */

import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { listen } from "@tauri-apps/api/event";

type Verdict = "pending" | "keep" | "pick" | "reject";

/** Libellés des verdicts rendus, pour le badge comme pour les cartels. */
const VERDICT_LABELS = { keep: "gardée", pick: "retenue", reject: "écartée" } as const;

/** Ce que le boîtier a consigné, déjà mis en forme par le backend.
 *
 *  Les valeurs traversent le pont prêtes à lire — « 1/500 », « f/6.3 » — plutôt
 *  qu'en fractions brutes : le format d'un fichier RAW se décode d'un seul côté,
 *  et c'est celui qui sait déjà le lire. */
interface Shot {
  horodatage?: string;
  decalage?: string;
  vitesse?: string;
  ouverture?: string;
  sensibilite?: number;
  focale?: string;
  correction?: string;
  objectif?: string;
  marque?: string;
  boitier?: string;
  orientation?: number;
}

/** Place d'une photo dans sa salve. */
interface Burst {
  id: number;
  rank: number;
  size: number;
}

interface Photo {
  name: string;
  verdict: Verdict;
  burst: Burst;
  shot: Shot;
}

interface KeptOnly {
  rejected: number[];
  progress: Progress;
}

interface Progress {
  total: number;
  kept: number;
  picked: number;
  rejected: number;
  pending: number;
}

/** Une carte mémoire montée. */
interface Carte {
  chemin: string;
  nom: string;
  fichiers: number;
  octets: number;
}

interface Avancement {
  faits: number;
  total: number;
  octetsFaits: number;
  octetsTotal: number;
  fichier: string;
}

interface Import {
  dossier: string;
  copies: number;
  octets: number;
  echecs: string[];
}

interface Grouped {
  moved: number[];
  progress: Progress;
}

interface Opened {
  root: string;
  folder: string;
  epoch: number;
  photos: Photo[];
  progress: Progress;
}

/** Une zone autofocus, en fractions de l'image. */
interface AfPoint {
  x: number;
  y: number;
  width: number;
  height: number;
  in_focus: boolean;
}

interface Undone {
  index: number | null;
  verdict: Verdict | null;
  progress: Progress;
}

// --- Éléments ---------------------------------------------------------------

const el = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const welcome = el<HTMLElement>("welcome");
const stage = el<HTMLElement>("stage");
const canvas = el<HTMLElement>("canvas");
const screenLayer = el<HTMLImageElement>("screen");
const fullLayer = el<HTMLImageElement>("full");
const nameLabel = el<HTMLElement>("name");
const positionLabel = el<HTMLElement>("position");
const qualityLabel = el<HTMLElement>("quality");
const keptCount = el<HTMLElement>("keptCount");
const pickCount = el<HTMLElement>("pickCount");
const rejectCount = el<HTMLElement>("rejectCount");
const pendingCount = el<HTMLElement>("pendingCount");
const progressBar = el<HTMLElement>("progressBar");
const flash = el<HTMLElement>("flash");
const toast = el<HTMLElement>("toast");
const shortcuts = el<HTMLElement>("shortcuts");
const afLayer = el<HTMLElement>("afLayer");
const blownLayer = el<HTMLCanvasElement>("blownLayer");
const folderLabel = el<HTMLElement>("folder");
const verdictBadge = el<HTMLElement>("verdictBadge");
const summary = el<HTMLElement>("summary");
const cardList = el<HTMLElement>("cards");
const importing = el<HTMLElement>("importing");
const burstBadge = el<HTMLElement>("burst");
const shotLine = el<HTMLElement>("shot");
const shotFields = {
  speed: el<HTMLElement>("shotSpeed"),
  focal: el<HTMLElement>("shotFocal"),
  aperture: el<HTMLElement>("shotAperture"),
  iso: el<HTMLElement>("shotIso"),
  bias: el<HTMLElement>("shotBias"),
  zoom: el<HTMLElement>("shotZoom"),
};

// --- État -------------------------------------------------------------------

let photos: Photo[] = [];
let current = 0;
/** Numéro du dossier ouvert, porté par les URL d'images pour que le moteur de
 *  rendu ne resserve pas celles du dossier précédent au même rang. */
let epoch = 0;
/** Chemin du dossier ouvert, rappelé dans le récapitulatif. */
let root = "";
/** Évite de rouvrir le récapitulatif à chaque retour sur une photo jugée. */
let summaryShown = false;
/** Dernier décompte reçu, pour rappeler le bilan sans réinterroger. */
let lastProgress: Progress = { total: 0, kept: 0, picked: 0, rejected: 0, pending: 0 };

/** Facteur appliqué par-dessus l'ajustement à l'écran. 1 = image ajustée. */
let zoom = 1;
let pan = { x: 0, y: 0 };
/** Dimensions de l'image affichée, connues une fois chargée. */
let natural = { w: 0, h: 0 };
/** Photo qui a fourni ces dimensions. Sans ce repère, une image qui ne se
 *  décode pas laisserait en place celles de la précédente, faussant le
 *  placement du collimateur et le zoom au pixel. On ne les remet pas à zéro
 *  pour autant : ce serait perdre le cadrage courant pendant le chargement. */
let naturalFrom = -1;
/** Distingue les chargements successifs : une image lente ne doit pas
 *  s'afficher après qu'on a déjà changé de photo. */
let generation = 0;

/** Zones autofocus de la photo courante. */
let afPoints: AfPoint[] = [];
let showAf = true;
/** Tout l'habillage — barres et réglages — est montré d'emblée, et une seule
 *  touche le retire. Le tri va vite : on décide sur ce qu'on voit, et découvrir
 *  l'image nue est l'exception, pas le repos. */
let showChrome = true;

/** Images retenues en vie pour que le WebView garde leur version décodée.
 *
 *  Les deux niveaux sont comptés séparément : décodée, une pleine résolution
 *  de 24 Mpx pèse près de 100 Mo contre 7 Mo pour un aperçu léger. Une file
 *  unique laisserait une navigation rapide en accumuler assez pour peser
 *  lourdement sur la mémoire. */
const warm = {
  screen: new Map<string, HTMLImageElement>(),
  full: new Map<string, HTMLImageElement>(),
};
const WARM_LIMITS = { screen: 24, full: 5 } as const;

/** En deçà, l'image servie comme pleine résolution n'en est pas une. */
const LARGEUR_PLEINE_MINIMALE = 1600;

type Level = "screen" | "full";

// --- Importation d'une carte ------------------------------------------------

const gigaoctets = (octets: number) => `${(octets / 1e9).toFixed(1)} Go`;

/** Propose les cartes montées, avant même le sélecteur de dossier.
 *
 *  Copier prend quelques minutes, mais laisse la carte prête à être reformatée
 *  et les photos à deux endroits. C'est le geste attendu au retour du terrain.
 */
async function listCards() {
  const cartes = await invoke<Carte[]>("cards").catch(() => []);
  cardList.replaceChildren();
  cardList.hidden = cartes.length === 0;

  for (const carte of cartes) {
    const bouton = document.createElement("button");
    bouton.className = "card";
    bouton.innerHTML = "";
    const nom = document.createElement("b");
    nom.textContent = `Importer « ${carte.nom} »`;
    const detail = document.createElement("span");
    detail.textContent = `${carte.fichiers} fichiers · ${gigaoctets(carte.octets)}`;
    bouton.append(nom, detail);
    bouton.addEventListener("click", () => void importCard(carte));
    cardList.append(bouton);
  }
}

async function importCard(carte: Carte) {
  const destination = await open({
    directory: true,
    multiple: false,
    title: "Où copier les photos ?",
  });
  if (typeof destination !== "string") return;

  cardList.hidden = true;
  importing.hidden = false;
  el<HTMLElement>("importLabel").textContent = `Copie de « ${carte.nom} »…`;
  el<HTMLElement>("importFile").textContent = "";

  await invoke("import_card", { source: carte.chemin, destination });
}

/** Suit la copie, qui se poursuit hors de l'interface. */
void listen<Avancement>("import:avancement", ({ payload }) => {
  const part = payload.octetsTotal === 0 ? 0 : (payload.octetsFaits / payload.octetsTotal) * 100;
  el<HTMLElement>("importBar").style.width = `${part}%`;
  el<HTMLElement>("importLabel").textContent =
    `Copie : ${payload.faits} / ${payload.total} fichiers · ${gigaoctets(payload.octetsFaits)}`;
  el<HTMLElement>("importFile").textContent = payload.fichier;
});

void listen<Import>("import:termine", ({ payload }) => {
  importing.hidden = true;
  if (payload.echecs.length > 0) {
    // Un écart interdit de reformater la carte : il doit se voir, pas se
    // deviner dans un coin.
    notify(`${payload.echecs.length} fichier(s) mal copié(s) — ne formatez pas la carte`);
  } else {
    notify(`${payload.copies} fichiers copiés · la carte peut être reformatée`);
  }
  void openFolder(payload.dossier);
});

void listen<string>("import:erreur", ({ payload }) => {
  importing.hidden = true;
  void listCards();
  notify(payload);
});

// --- Ouverture d'un dossier -------------------------------------------------

async function chooseFolder() {
  const picked = await open({ directory: true, multiple: false, title: "Dossier de photos" });
  if (typeof picked === "string") await openFolder(picked);
}

async function openFolder(path: string) {
  try {
    const opened = await invoke<Opened>("open_folder", { path });
    if (opened.photos.length === 0) {
      notify("Aucun fichier RAW dans ce dossier");
      return;
    }
    photos = opened.photos;
    epoch = opened.epoch;
    root = opened.root;
    summaryShown = false;
    folderLabel.textContent = opened.folder;
    folderLabel.title = opened.root;
    warm.screen.clear();
    warm.full.clear();
    welcome.hidden = true;
    stage.hidden = false;
    applyProgress(opened.progress);

    // Reprendre là où le tri s'était arrêté.
    const next = photos.findIndex((p) => p.verdict === "pending");
    show(next === -1 ? 0 : next);
  } catch (error) {
    notify(String(error));
  }
}

// --- Affichage --------------------------------------------------------------

const url = (level: Level, index: number) =>
  `raw://localhost/${epoch}/${level}/${index}`;

// L'aperçu léger renseigne les dimensions dès son arrivée, tant que la pleine
// résolution ne l'a pas fait pour cette photo.
screenLayer.addEventListener("load", () => {
  if (naturalFrom === current || !screenLayer.naturalWidth) return;
  natural = { w: screenLayer.naturalWidth, h: screenLayer.naturalHeight };
  naturalFrom = current;
  layoutAf();
  applyTransform();
});

function show(index: number) {
  if (photos.length === 0) return;
  current = Math.max(0, Math.min(index, photos.length - 1));
  const mine = ++generation;

  const photo = photos[current];
  nameLabel.textContent = photo.name;
  positionLabel.textContent = `${current + 1} / ${photos.length}`;
  paintVerdict();
  paintBurst();
  paintShot();

  // L'aperçu léger d'abord : il s'affiche presque immédiatement.
  fullLayer.classList.remove("ready");
  qualityLabel.hidden = false;
  screenLayer.src = url("screen", current);

  // Puis la pleine résolution, qui prend sa place dès qu'elle est décodée.
  const full = new Image();
  full.src = url("full", current);
  full
    .decode()
    .then(() => {
      if (mine !== generation) return; // on a changé de photo entre temps
      fullLayer.src = full.src;
      fullLayer.classList.add("ready");
      qualityLabel.hidden = true;
      natural = { w: full.naturalWidth, h: full.naturalHeight };
      naturalFrom = current;
      // Un fichier incomplet — copie interrompue, carte retirée trop tôt — ne
      // livre parfois que sa vignette. Elle s'affiche sans rien signaler, et on
      // jugerait la netteté d'un téléobjectif sur quelques milliers de pixels.
      if (natural.w < LARGEUR_PLEINE_MINIMALE) {
        qualityLabel.hidden = false;
        qualityLabel.textContent = "fichier incomplet";
      }
      layoutAf();
      applyTransform();
    })
    .catch(() => {
      if (mine === generation) qualityLabel.textContent = "aperçu seul";
    });

  // Le calque des zones brûlées est propre à chaque photo : l'effacer tout de
  // suite — un masque hérité mentirait — et le refaire si le signal est actif.
  blownFrom = -1;
  blownLayer.getContext("2d")?.clearRect(0, 0, blownLayer.width, blownLayer.height);
  if (showBlown) void computeBlown();

  // Le collimateur arrive séparément : il ne doit pas retarder l'affichage.
  afPoints = [];
  afLayer.replaceChildren();
  void invoke<AfPoint[]>("af_points", { index: current }).then((points) => {
    if (mine !== generation) return;
    afPoints = points;
    layoutAf();
    // En zoom, se recaler sur le sujet de cette photo : sur une rafale au long
    // télé il se déplace dans le cadre, et un cadrage figé le perdrait.
    if (zoom > 1.01) centerOnAf();
  });

  preloadAround(current);
}

/** Rappelle le verdict déjà rendu sur la photo affichée.
 *
 *  Sans ce repère, revenir en arrière ne dit pas si la photo a déjà été jugée.
 */
function paintVerdict() {
  const verdict = photos[current]?.verdict ?? "pending";
  if (verdict === "pending") {
    verdictBadge.hidden = true;
    return;
  }
  verdictBadge.hidden = false;
  verdictBadge.className = `verdict ${verdict}`;
  verdictBadge.textContent = VERDICT_LABELS[verdict];
}

/** Situe la photo dans sa salve.
 *
 *  Rien n'est montré pour une photo isolée : à quarante images par seconde on
 *  juge des salves, et la mention n'a de sens que là où il y a un choix à faire.
 */
function paintBurst() {
  const burst = photos[current]?.burst;
  const groupee = burst !== undefined && burst.size > 1;
  burstBadge.hidden = !groupee;
  if (groupee) burstBadge.textContent = `salve ${burst.rank}/${burst.size}`;
}

/** Saute au début de la salve voisine.
 *
 *  Le pas naturel quand on parcourt une journée : on ne relit pas une salve
 *  qu'on vient d'écarter, on passe à la suivante.
 */
function gotoBurst(direction: 1 | -1) {
  const actuelle = photos[current]?.burst.id;
  if (actuelle === undefined) return;

  if (direction > 0) {
    const suivante = photos.findIndex((p, i) => i > current && p.burst.id !== actuelle);
    if (suivante === -1) return notify("Dernière salve");
    return show(suivante);
  }

  // Vers l'arrière, on vise le PREMIER cliché d'une salve, pas son dernier :
  // c'est par là qu'on veut la reprendre. Un premier appui ramène donc au début
  // de la salve courante, le suivant à celui de la précédente.
  const debut = photos.findIndex((p) => p.burst.id === actuelle);
  if (debut < current) return show(debut);
  if (debut === 0) return notify("Première salve");
  const precedente = photos[debut - 1].burst.id;
  show(photos.findIndex((p) => p.burst.id === precedente));
}

/** Retient la photo affichée et écarte le reste de sa salve. */
async function keepOnly() {
  const photo = photos[current];
  if (!photo) return;
  if (photo.burst.size <= 1) {
    // Rien à écarter : le geste se ramène à un verdict ordinaire.
    return decide("keep");
  }

  const index = current;
  flash.className = "flash";
  void flash.offsetWidth;
  flash.classList.add("keep");

  try {
    const result = await invoke<KeptOnly>("keep_only", { index });
    photos[index].verdict = "keep";
    for (const rang of result.rejected) photos[rang].verdict = "reject";
    applyProgress(result.progress);
    notify(`Salve tranchée : ${result.rejected.length} écartée(s)`);
    advance();
  } catch (error) {
    // On ignore où le geste s'est interrompu : ne rien affirmer sur les
    // voisines vaut mieux que de les marquer à tort.
    notify(String(error));
  }
}

/** Affiche les réglages de la photo courante.
 *
 *  L'objectif n'y figure pas : il ne change pas au fil d'une journée, et une
 *  ligne immuable n'apprend rien.
 *
 *  Rien n'est demandé au backend : la fiche est arrivée avec la liste, si bien
 *  que changer d'image ne coûte aucune attente.
 */
function paintShot() {
  const shot = photos[current]?.shot ?? {};
  const valeurs: [HTMLElement, string | undefined][] = [
    // La vitesse et la focale d'abord : c'est leur rapport qui tranche au
    // téléobjectif, le reste ne fait que compléter.
    [shotFields.speed, shot.vitesse],
    [shotFields.focal, shot.focale],
    [shotFields.aperture, shot.ouverture],
    [shotFields.iso, shot.sensibilite ? `ISO ${shot.sensibilite}` : undefined],
    // Une correction nulle n'apprend rien : on ne l'affiche que si la molette
    // a réellement été tournée.
    [shotFields.bias, shot.correction],
    [shotFields.zoom, grossissement()],
  ];

  let renseignes = 0;
  for (const [champ, valeur] of valeurs) {
    champ.textContent = valeur ?? "";
    champ.hidden = valeur === undefined;
    if (valeur !== undefined) renseignes += 1;
  }
  // Une ligne vide vaut mieux qu'une ligne de tirets : sur un fichier dont on
  // n'a rien pu lire, elle disparaît.
  // Une ligne vide vaudrait moins qu'un bloc absent : sur un fichier dont rien
  // ne se lit, il disparaît.
  shotLine.hidden = renseignes === 0;
}

/** Le grossissement courant, dit en clair.
 *
 *  Toujours renseigné, même à l'image ajustée : une ligne qui apparaît et
 *  disparaît ferait sauter tout le bloc à chaque agrandissement.
 */
function grossissement(): string {
  if (zoom <= 1.01) return "ajusté";
  const pourcent = Math.round((zoom / pixelPerfectZoom()) * 100);
  return `${pourcent} %`;
}

function toggleChrome() {
  showChrome = !showChrome;
  stage.classList.toggle("bare", !showChrome);
  notify(showChrome ? "Informations affichées" : "Image seule");
}

/** Dessine des cadres de collimateur dans une couche, pour un cadre donné.
 *
 *  Sert la vue simple comme chaque volet de la comparaison : mêmes crochets,
 *  seuls changent la couche, les zones et les dimensions du cadre.
 */
function drawAfBoxes(
  layer: HTMLElement,
  points: AfPoint[],
  size: { w: number; h: number },
  frame: HTMLElement
) {
  layer.replaceChildren();
  if (!showAf || !size.w || points.length === 0) return;

  const fit = Math.min(frame.clientWidth / size.w, frame.clientHeight / size.h);
  const shownW = size.w * fit;
  const shownH = size.h * fit;
  const midX = frame.clientWidth / 2;
  const midY = frame.clientHeight / 2;

  for (const point of points) {
    const width = point.width * shownW;
    const height = point.height * shownH;
    const box = document.createElement("div");
    box.className = point.in_focus ? "afBox locked" : "afBox";
    box.style.left = `${midX + (point.x - 0.5) * shownW - width / 2}px`;
    box.style.top = `${midY + (point.y - 0.5) * shownH - height / 2}px`;
    box.style.width = `${width}px`;
    box.style.height = `${height}px`;
    layer.append(box);
  }
}

/** Place les cadres du collimateur sur l'image affichée. */
function layoutAf() {
  drawAfBoxes(afLayer, afPoints, natural, canvas);
}

/** Zone à privilégier : celle qui a accroché, sinon la première. */
function targetAf(): AfPoint | undefined {
  return afPoints.find((p) => p.in_focus) ?? afPoints[0];
}

/** Écart entre le collimateur et le centre de l'image, en pixels non zoomés. */
function afOffset() {
  const target = targetAf();
  if (!target || !natural.w) return undefined;
  const fit = fitScale();
  return {
    x: (target.x - 0.5) * natural.w * fit,
    y: (target.y - 0.5) * natural.h * fit,
  };
}

/** Amène le collimateur au centre de la fenêtre, au zoom courant. */
function centerOnAf() {
  const offset = afOffset();
  if (!offset) return;
  pan = { x: -zoom * offset.x, y: -zoom * offset.y };
  applyTransform();
}

// --- Hautes lumières brûlées --------------------------------------------------

/** En deçà, il reste de la matière : les trois canaux doivent saturer ensemble
 *  pour qu'un blanc soit dit brûlé. */
const BLOWN_MIN = 250;

let showBlown = false;
/** Photo dont le calque affiché a été calculé, pour ne pas refaire le travail. */
let blownFrom = -1;

/** Signale les blancs sans matière, d'un clignotement rouge sur l'image.
 *
 *  Les contre-jours pardonnent peu, et une zone brûlée ne se récupère pas au
 *  développement : mieux vaut le savoir au tri qu'au retour.
 */
function toggleBlown() {
  showBlown = !showBlown;
  blownLayer.hidden = !showBlown;
  notify(showBlown ? "Hautes lumières brûlées signalées" : "Hautes lumières masquées");
  if (showBlown && blownFrom !== current) void computeBlown();
}

/** Repère les zones brûlées de la photo courante et peint le calque.
 *
 *  L'analyse se fait sur l'aperçu écran : les zones brûlées sont des plages,
 *  pas des pixels, et deux mégapixels suffisent à les cerner. L'image est
 *  rechargée en mode CORS — la condition pour relire ses pixels depuis un
 *  canvas — et le backend la ressert depuis son cache.
 */
async function computeBlown() {
  const mine = generation;
  const source = new Image();
  source.crossOrigin = "anonymous";
  source.src = url("screen", current);
  try {
    await source.decode();
  } catch {
    return;
  }
  if (mine !== generation || !showBlown) return;

  const w = source.naturalWidth;
  const h = source.naturalHeight;
  if (!w || !h) return;

  const scratch = document.createElement("canvas");
  scratch.width = w;
  scratch.height = h;
  const ctx = scratch.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;
  ctx.drawImage(source, 0, 0);

  let pixels: ImageData;
  try {
    pixels = ctx.getImageData(0, 0, w, h);
  } catch {
    // Canvas « souillé » : la lecture des pixels est refusée. Ne pas insister.
    showBlown = false;
    blownLayer.hidden = true;
    notify("Hautes lumières indisponibles sur cette image");
    return;
  }

  // Le rouge des écartées : un signal, pas une décoration.
  const mask = new ImageData(w, h);
  const src = pixels.data;
  const out = mask.data;
  for (let i = 0; i < src.length; i += 4) {
    if (src[i] >= BLOWN_MIN && src[i + 1] >= BLOWN_MIN && src[i + 2] >= BLOWN_MIN) {
      out[i] = 224;
      out[i + 1] = 85;
      out[i + 2] = 97;
      out[i + 3] = 255;
    }
  }
  if (mine !== generation || !showBlown) return;

  blownLayer.width = w;
  blownLayer.height = h;
  blownLayer.getContext("2d")?.putImageData(mask, 0, 0);
  blownFrom = current;
}

/**
 * Prépare les photos voisines. L'aperçu léger est préchargé largement, la
 * pleine résolution sur un voisinage étroit : une image de 24 Mpx décodée
 * occupe près de 100 Mo, il ne faut pas en accumuler.
 *
 * La précédente en fait partie : comparer deux images d'une rafale se fait en
 * allant et venant entre elles, et il serait absurde de payer le décodage à
 * chaque retour en arrière.
 */
function preloadAround(index: number) {
  for (let offset = -3; offset <= 6; offset++) {
    const at = index + offset;
    if (at < 0 || at >= photos.length || offset === 0) continue;
    retain("screen", url("screen", at));
    if (offset >= -1 && offset <= 2) retain("full", url("full", at));
  }
}

function retain(level: Level, src: string) {
  const held = warm[level];
  if (held.has(src)) return;

  const image = new Image();
  image.src = src;
  held.set(src, image);
  // Poser la source ne fait que rapatrier les octets. Sans décodage explicite,
  // la décompression — plus de cent millisecondes pour 24 Mpx — se paierait au
  // moment d'afficher la photo, c'est-à-dire précisément ce qu'on veut éviter.
  void image.decode().catch(() => {});

  // File d'attente simple : les entrées les plus anciennes sortent d'abord.
  // Les lâcher rend leur version décodée récupérable.
  while (held.size > WARM_LIMITS[level]) {
    const oldest = held.keys().next().value;
    if (oldest === undefined) break;
    held.delete(oldest);
  }
}

// --- Zoom et déplacement ----------------------------------------------------

/** Échelle d'ajustement : combien de pixels CSS pour un pixel d'image. */
function fitScale() {
  if (!natural.w || !natural.h) return 1;
  return Math.min(canvas.clientWidth / natural.w, canvas.clientHeight / natural.h);
}

/**
 * Facteur pour lequel un pixel de l'image occupe un pixel physique de l'écran.
 * Sur un écran Retina, l'image doit être agrandie deux fois plus qu'on ne
 * l'imagine — c'est ce niveau qui permet de juger réellement la netteté.
 */
function pixelPerfectZoom() {
  const fit = fitScale();
  return fit > 0 ? 1 / (fit * window.devicePixelRatio) : 1;
}

function applyTransform() {
  clampPan();
  const transform = `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`;
  screenLayer.style.transform = transform;
  fullLayer.style.transform = transform;
  blownLayer.style.transform = transform;
  afLayer.style.transform = transform;
  // Compenser l'échelle pour que les traits gardent leur épaisseur apparente.
  afLayer.style.setProperty("--stroke", `${1.5 / zoom}px`);

  canvas.classList.toggle("pixelated", zoom >= pixelPerfectZoom() * 0.99);
  // Le grossissement se lit avec les autres réglages : il change sans qu'on
  // change de photo, donc il se rafraîchit ici et non à l'affichage.
  shotFields.zoom.textContent = grossissement();
}

/** Empêche l'image de se décoller des bords : on ne pane que dans la matière. */
function clampPan() {
  const fit = fitScale();
  const shownW = natural.w * fit * zoom;
  const shownH = natural.h * fit * zoom;
  const slackX = Math.max(0, (shownW - canvas.clientWidth) / 2);
  const slackY = Math.max(0, (shownH - canvas.clientHeight) / 2);
  pan.x = Math.max(-slackX, Math.min(slackX, pan.x));
  pan.y = Math.max(-slackY, Math.min(slackY, pan.y));
}

/**
 * Change le zoom en gardant fixe le point visé.
 * `focus` est exprimé par rapport au centre du cadre ; sans lui, on zoome au
 * centre.
 */
function setZoom(next: number, focus?: { x: number; y: number }) {
  const target = Math.max(1, Math.min(next, pixelPerfectZoom() * 4));
  const point = focus ?? { x: 0, y: 0 };
  // Conserver le point de l'image situé sous le curseur.
  pan.x = point.x - (target / zoom) * (point.x - pan.x);
  pan.y = point.y - (target / zoom) * (point.y - pan.y);
  zoom = target;
  if (zoom === 1) pan = { x: 0, y: 0 };
  applyTransform();
}

function fitToScreen() {
  zoom = 1;
  pan = { x: 0, y: 0 };
  applyTransform();
}

function toggleAf() {
  showAf = !showAf;
  layoutAf();
  applyTransform();
  if (comparing) {
    layoutPaneAf(panes.ref);
    layoutPaneAf(panes.chal);
    applyCompareTransform();
  }
  notify(showAf ? "Collimateur affiché" : "Collimateur masqué");
}

/**
 * Bascule entre l'image ajustée et les vrais pixels.
 *
 * À l'agrandissement, on se place d'emblée sur le collimateur : c'est là que se
 * juge la netteté, et au long télé le sujet est trop petit pour qu'on aille le
 * chercher à la main.
 */
function togglePixelPerfect() {
  if (zoom > 1.01) return fitToScreen();
  // Sur une image dégradée, le rapport au pixel écran passe sous 1 : sans cette
  // borne, la touche réduirait la photo à une vignette au lieu de l'agrandir.
  zoom = Math.max(1, pixelPerfectZoom());
  const offset = afOffset();
  pan = offset ? { x: -zoom * offset.x, y: -zoom * offset.y } : { x: 0, y: 0 };
  applyTransform();
}

canvas.addEventListener(
  "wheel",
  (event) => {
    event.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const focus = {
      x: event.clientX - rect.left - rect.width / 2,
      y: event.clientY - rect.top - rect.height / 2,
    };
    // Pas multiplicatif : le zoom paraît linéaire à l'usage.
    setZoom(zoom * Math.exp(-event.deltaY * 0.0022), focus);
  },
  { passive: false }
);

let dragging: { x: number; y: number } | null = null;

canvas.addEventListener("pointerdown", (event) => {
  if (zoom <= 1.01) return;
  dragging = { x: event.clientX - pan.x, y: event.clientY - pan.y };
  canvas.classList.add("grabbing");
  canvas.setPointerCapture(event.pointerId);
});

canvas.addEventListener("pointermove", (event) => {
  if (!dragging) return;
  pan = { x: event.clientX - dragging.x, y: event.clientY - dragging.y };
  applyTransform();
});

const endDrag = () => {
  dragging = null;
  canvas.classList.remove("grabbing");
};
canvas.addEventListener("pointerup", endDrag);
canvas.addEventListener("pointercancel", endDrag);

// Un double-clic amène directement aux vrais pixels sur le point visé.
canvas.addEventListener("dblclick", (event) => {
  const rect = canvas.getBoundingClientRect();
  if (zoom > 1.01) return fitToScreen();
  setZoom(pixelPerfectZoom(), {
    x: event.clientX - rect.left - rect.width / 2,
    y: event.clientY - rect.top - rect.height / 2,
  });
});

// --- Comparaison côte à côte --------------------------------------------------

/** Un volet de la comparaison : sa photo, ses couches, son cadrage.
 *
 *  Le zoom est commun aux deux volets, mais le déplacement (`pan`) est propre à
 *  chacun : un volet s'ancre sur son propre collimateur, parce que dans une
 *  rafale le sujet dérive d'une image à l'autre et qu'un cadrage commun le
 *  perdrait de vue. Le glisser, lui, déplace les deux volets du même pas. */
interface Pane {
  root: HTMLElement;
  frame: HTMLElement;
  screen: HTMLImageElement;
  full: HTMLImageElement;
  af: HTMLElement;
  cap: HTMLElement;
  index: number;
  natural: { w: number; h: number };
  naturalFrom: number;
  pan: { x: number; y: number };
  afPoints: AfPoint[];
  generation: number;
}

function makePane(id: string): Pane {
  const root = el<HTMLElement>(id);
  const images = root.querySelectorAll("img");
  return {
    root,
    frame: root.querySelector(".canvas") as HTMLElement,
    screen: images[0] as HTMLImageElement,
    full: images[1] as HTMLImageElement,
    af: root.querySelector(".afLayer") as HTMLElement,
    cap: root.querySelector(".paneCap") as HTMLElement,
    index: -1,
    natural: { w: 0, h: 0 },
    naturalFrom: -1,
    pan: { x: 0, y: 0 },
    afPoints: [],
    generation: 0,
  };
}

const compareBox = el<HTMLElement>("compare");
/** La référence à gauche, la photo qu'on juge contre elle à droite : on fait
 *  défiler la droite, et ⇥ la promeut quand elle l'emporte. */
const panes = { ref: makePane("paneA"), chal: makePane("paneB") };
let comparing = false;
/** Facteur commun, par-dessus l'ajustement propre à chaque volet. */
let cmpZoom = 1;
let cmpDragging: { x: number; y: number } | null = null;

// L'aperçu léger d'un volet renseigne ses dimensions dès son arrivée, tant que
// la pleine résolution ne l'a pas fait pour cette photo.
for (const pane of [panes.ref, panes.chal]) {
  pane.screen.addEventListener("load", () => {
    if (pane.naturalFrom === pane.index || !pane.screen.naturalWidth) return;
    pane.natural = { w: pane.screen.naturalWidth, h: pane.screen.naturalHeight };
    pane.naturalFrom = pane.index;
    layoutPaneAf(pane);
    applyCompareTransform();
  });
}

/** Échelle d'ajustement d'un volet : pixels CSS par pixel d'image. */
function paneFit(pane: Pane) {
  if (!pane.natural.w || !pane.natural.h) return 1;
  return Math.min(
    pane.frame.clientWidth / pane.natural.w,
    pane.frame.clientHeight / pane.natural.h
  );
}

/** Point d'ancrage du volet — son collimateur — en pixels ajustés depuis le
 *  centre. Sans collimateur, le centre de l'image fait l'affaire. */
function paneAnchor(pane: Pane) {
  const target = pane.afPoints.find((p) => p.in_focus) ?? pane.afPoints[0];
  if (!target || !pane.natural.w) return { x: 0, y: 0 };
  const fit = paneFit(pane);
  return {
    x: (target.x - 0.5) * pane.natural.w * fit,
    y: (target.y - 0.5) * pane.natural.h * fit,
  };
}

function panePixelPerfect(pane: Pane) {
  const fit = paneFit(pane);
  return fit > 0 ? 1 / (fit * window.devicePixelRatio) : 1;
}

function layoutPaneAf(pane: Pane) {
  drawAfBoxes(pane.af, pane.afPoints, pane.natural, pane.frame);
}

/** Affiche une photo dans un volet, aperçu léger d'abord. */
function paneShow(pane: Pane, index: number) {
  pane.index = index;
  const mine = ++pane.generation;
  paintPaneCap(pane);

  pane.full.classList.remove("ready");
  pane.screen.src = url("screen", index);

  const full = new Image();
  full.src = url("full", index);
  full
    .decode()
    .then(() => {
      if (mine !== pane.generation) return;
      pane.full.src = full.src;
      pane.full.classList.add("ready");
      pane.natural = { w: full.naturalWidth, h: full.naturalHeight };
      pane.naturalFrom = index;
      layoutPaneAf(pane);
      applyCompareTransform();
    })
    .catch(() => {});

  pane.afPoints = [];
  pane.af.replaceChildren();
  void invoke<AfPoint[]>("af_points", { index }).then((points) => {
    if (mine !== pane.generation) return;
    pane.afPoints = points;
    layoutPaneAf(pane);
    // En zoom, recaler ce volet sur le sujet de sa photo, comme en vue simple.
    if (cmpZoom > 1.01) {
      const anchor = paneAnchor(pane);
      pane.pan = { x: -cmpZoom * anchor.x, y: -cmpZoom * anchor.y };
    }
    applyCompareTransform();
  });

  preloadAround(index);
}

/** Cartel d'un volet : nom, place dans la salve, vitesse et sensibilité —
 *  ce qui départage deux images d'une même scène — et le verdict déjà rendu. */
function paintPaneCap(pane: Pane) {
  const photo = photos[pane.index];
  pane.cap.replaceChildren();
  if (!photo) return;

  if (pane === panes.ref) {
    const tag = document.createElement("span");
    tag.className = "paneTag";
    tag.textContent = "référence";
    pane.cap.append(tag);
  }

  const name = document.createElement("b");
  name.textContent = photo.name;
  pane.cap.append(name);

  if (photo.burst.size > 1) {
    const place = document.createElement("span");
    place.textContent = `${photo.burst.rank}/${photo.burst.size}`;
    pane.cap.append(place);
  }

  const reglages = [
    photo.shot.vitesse,
    photo.shot.sensibilite !== undefined ? `ISO ${photo.shot.sensibilite}` : undefined,
  ].filter((v): v is string => v !== undefined);
  if (reglages.length > 0) {
    const line = document.createElement("span");
    line.textContent = reglages.join(" · ");
    pane.cap.append(line);
  }

  if (photo.verdict !== "pending") {
    const chip = document.createElement("span");
    chip.className = `verdict ${photo.verdict}`;
    chip.textContent = VERDICT_LABELS[photo.verdict];
    pane.cap.append(chip);
  }
}

/** Applique cadrage et zoom aux deux volets, la référence retenue dans son cadre. */
function applyCompareTransform() {
  if (!comparing) return;
  if (cmpZoom <= 1.01) {
    panes.ref.pan = { x: 0, y: 0 };
    panes.chal.pan = { x: 0, y: 0 };
  }
  clampComparePans();
  for (const pane of [panes.ref, panes.chal]) {
    const transform = `translate(${pane.pan.x}px, ${pane.pan.y}px) scale(${cmpZoom})`;
    pane.screen.style.transform = transform;
    pane.full.style.transform = transform;
    pane.af.style.transform = transform;
    pane.af.style.setProperty("--stroke", `${1.5 / cmpZoom}px`);
    pane.frame.classList.toggle("pixelated", cmpZoom >= panePixelPerfect(pane) * 0.99);
  }
}

/** Retient la référence dans son cadre ; le challenger suit du même pas, pour
 *  que le recalage des sujets survive au déplacement. */
function clampComparePans() {
  const pane = panes.ref;
  if (!pane.natural.w) return;
  const fit = paneFit(pane);
  const slackX = Math.max(0, (pane.natural.w * fit * cmpZoom - pane.frame.clientWidth) / 2);
  const slackY = Math.max(0, (pane.natural.h * fit * cmpZoom - pane.frame.clientHeight) / 2);
  const cx = Math.max(-slackX, Math.min(slackX, pane.pan.x)) - pane.pan.x;
  const cy = Math.max(-slackY, Math.min(slackY, pane.pan.y)) - pane.pan.y;
  pane.pan.x += cx;
  pane.pan.y += cy;
  panes.chal.pan.x += cx;
  panes.chal.pan.y += cy;
}

/** Ouvre la comparaison : la photo courante à gauche, la suivante à droite. */
function enterCompare() {
  if (photos.length < 2) return notify("Rien à comparer");
  comparing = true;
  cmpZoom = zoom; // reprendre le grossissement de la vue simple
  const challenger = current + 1 < photos.length ? current + 1 : current - 1;
  for (const pane of [panes.ref, panes.chal]) pane.pan = { x: 0, y: 0 };
  stage.classList.add("comparing");
  compareBox.hidden = false;
  qualityLabel.hidden = true;
  paneShow(panes.ref, current);
  paneShow(panes.chal, challenger);
  notify("Comparaison — ← → : photo de droite · ⇥ : en faire la référence");
}

/** Referme la comparaison et rend la vue simple à la référence. */
function exitCompare() {
  comparing = false;
  stage.classList.remove("comparing");
  compareBox.hidden = true;
  compareBox.classList.remove("grabbing");
  cmpDragging = null;

  // Ressortir au même grossissement apparent : le pourcentage se transpose,
  // le facteur brut dépend de la largeur du cadre et ne veut rien dire seul.
  zoom = cmpZoom <= 1.01 ? 1 : Math.max(1, (cmpZoom / panePixelPerfect(panes.ref)) * pixelPerfectZoom());
  pan = { x: 0, y: 0 };

  for (const pane of [panes.ref, panes.chal]) {
    ++pane.generation; // périmer les chargements en cours
    pane.screen.removeAttribute("src");
    pane.full.removeAttribute("src");
    pane.full.classList.remove("ready");
    pane.af.replaceChildren();
    pane.index = -1;
    pane.natural = { w: 0, h: 0 };
    pane.naturalFrom = -1;
    pane.afPoints = [];
  }
  show(current);
}

/** La photo de droite devient la référence : le tournoi continue contre elle. */
function swapCompare() {
  const refIdx = panes.chal.index;
  const chalIdx = panes.ref.index;
  [panes.ref.pan, panes.chal.pan] = [panes.chal.pan, panes.ref.pan];
  current = refIdx;
  paneShow(panes.ref, refIdx);
  paneShow(panes.chal, chalIdx);
  syncTopbar();
}

/** Fait défiler la photo de droite, en enjambant la référence. */
function moveChal(direction: 1 | -1) {
  let next = panes.chal.index + direction;
  if (next === panes.ref.index) next += direction;
  if (next < 0 || next >= photos.length) {
    return notify(direction > 0 ? "Dernière photo" : "Première photo");
  }
  paneShow(panes.chal, next);
}

/** Verdict sur la photo de droite, qui laisse alors sa place à la suivante.
 *
 *  La référence ne se juge pas ici : elle est le champion en titre, et ⏎
 *  tranche la salve en sa faveur. Pour la juger seule, on la retrouve en
 *  sortant du mode. */
async function decideChal(verdict: Exclude<Verdict, "pending">) {
  const index = panes.chal.index;
  const photo = photos[index];
  if (!photo) return;
  const ancien = photo.verdict;

  flash.className = "flash";
  void flash.offsetWidth;
  flash.classList.add(verdict);

  photo.verdict = verdict;
  paintPaneCap(panes.chal);

  try {
    const progress = await invoke<Progress>("decide", { index, verdict });
    applyProgress(progress);
  } catch (error) {
    photo.verdict = ancien;
    paintPaneCap(panes.chal);
    notify(String(error));
    return;
  }

  // Le duel suivant : la première photo après celle qu'on vient de juger, en
  // enjambant la référence. Au bout de la liste, le verdict reste affiché.
  let next = index + 1;
  if (next === panes.ref.index) next += 1;
  if (next < photos.length) paneShow(panes.chal, next);
}

/** Bascule ajusté ↔ vrais pixels, chaque volet recalé sur son collimateur. */
function cmpToggleZoom() {
  if (cmpZoom > 1.01) return cmpFit();
  cmpZoom = Math.max(1, panePixelPerfect(panes.ref));
  for (const pane of [panes.ref, panes.chal]) {
    const anchor = paneAnchor(pane);
    pane.pan = { x: -cmpZoom * anchor.x, y: -cmpZoom * anchor.y };
  }
  applyCompareTransform();
}

function cmpFit() {
  cmpZoom = 1;
  panes.ref.pan = { x: 0, y: 0 };
  panes.chal.pan = { x: 0, y: 0 };
  applyCompareTransform();
}

/** Rafraîchit la barre du haut sur la photo courante, sans toucher à l'image. */
function syncTopbar() {
  const photo = photos[current];
  if (!photo) return;
  nameLabel.textContent = photo.name;
  positionLabel.textContent = `${current + 1} / ${photos.length}`;
  paintVerdict();
  paintBurst();
  paintShot();
}

// Molette : zoom commun, le point sous le curseur du volet survolé reste fixe —
// la même correction s'applique à l'autre volet, ce qui préserve leur recalage.
compareBox.addEventListener(
  "wheel",
  (event) => {
    event.preventDefault();
    const hovered =
      (event.target as HTMLElement).closest(".pane") === panes.chal.root ? panes.chal : panes.ref;
    const rect = hovered.frame.getBoundingClientRect();
    const focus = {
      x: event.clientX - rect.left - rect.width / 2,
      y: event.clientY - rect.top - rect.height / 2,
    };
    const target = Math.max(
      1,
      Math.min(cmpZoom * Math.exp(-event.deltaY * 0.0022), panePixelPerfect(panes.ref) * 4)
    );
    for (const pane of [panes.ref, panes.chal]) {
      pane.pan.x = focus.x - (target / cmpZoom) * (focus.x - pane.pan.x);
      pane.pan.y = focus.y - (target / cmpZoom) * (focus.y - pane.pan.y);
    }
    cmpZoom = target;
    applyCompareTransform();
  },
  { passive: false }
);

compareBox.addEventListener("pointerdown", (event) => {
  if (cmpZoom <= 1.01) return;
  cmpDragging = { x: event.clientX, y: event.clientY };
  compareBox.classList.add("grabbing");
  compareBox.setPointerCapture(event.pointerId);
});

compareBox.addEventListener("pointermove", (event) => {
  if (!cmpDragging) return;
  const dx = event.clientX - cmpDragging.x;
  const dy = event.clientY - cmpDragging.y;
  cmpDragging = { x: event.clientX, y: event.clientY };
  for (const pane of [panes.ref, panes.chal]) {
    pane.pan.x += dx;
    pane.pan.y += dy;
  }
  applyCompareTransform();
});

const endCmpDrag = () => {
  cmpDragging = null;
  compareBox.classList.remove("grabbing");
};
compareBox.addEventListener("pointerup", endCmpDrag);
compareBox.addEventListener("pointercancel", endCmpDrag);

compareBox.addEventListener("dblclick", () => cmpToggleZoom());

/** Clavier du mode comparaison : les verdicts visent la photo de droite. */
function compareKey(event: KeyboardEvent, meta: boolean) {
  if (meta && event.key.toLowerCase() === "z") {
    event.preventDefault();
    exitCompare();
    void undoLast();
    return;
  }
  if (meta) return;

  switch (event.key) {
    case "c":
    case "C":
      exitCompare();
      break;
    case "Escape":
      // Refermer d'abord ce qui est posé par-dessus, comme en vue simple.
      if (!summary.hidden) summary.hidden = true;
      else if (!shortcuts.hidden) shortcuts.hidden = true;
      else exitCompare();
      break;
    case "ArrowRight":
    case " ":
    case "l":
      event.preventDefault();
      moveChal(1);
      break;
    case "ArrowLeft":
    case "h":
      event.preventDefault();
      moveChal(-1);
      break;
    case "Tab":
      event.preventDefault();
      swapCompare();
      break;
    case "k":
    case "K":
    case "ArrowUp":
      event.preventDefault();
      void decideChal("keep");
      break;
    case "x":
    case "X":
    case "ArrowDown":
    case "Delete":
    case "Backspace":
      event.preventDefault();
      void decideChal("reject");
      break;
    case "p":
    case "P":
      event.preventDefault();
      void decideChal("pick");
      break;
    case "Enter":
      // Fin du tournoi : la référence l'emporte sur toute sa salve.
      event.preventDefault();
      exitCompare();
      void keepOnly();
      break;
    case "z":
    case "Z":
      event.preventDefault();
      cmpToggleZoom();
      break;
    case "0":
      cmpFit();
      break;
    case "a":
    case "A":
      toggleAf();
      break;
    case "i":
    case "I":
      toggleChrome();
      break;
    case "u":
    case "U":
      exitCompare();
      void undoLast();
      break;
    case "f":
    case "F":
      void toggleFullscreen();
      break;
    case "?":
      toggleHelp();
      break;
  }
}

// --- Verdicts ---------------------------------------------------------------

async function decide(verdict: Exclude<Verdict, "pending">) {
  if (photos.length === 0) return;
  const index = current;
  const photo = photos[index];
  const ancien = photo.verdict;

  flash.className = "flash";
  // Forcer un nouveau cycle pour que l'animation se rejoue à l'identique.
  void flash.offsetWidth;
  flash.classList.add(verdict);

  photo.verdict = verdict;
  advance();
  if (current === index) paintVerdict(); // resté sur place : rafraîchir

  try {
    const progress = await invoke<Progress>("decide", { index, verdict });
    applyProgress(progress);
  } catch (error) {
    photo.verdict = ancien;
    notify(String(error));
  }
}

/** Passe à la photo suivante encore à juger.
 *
 *  Arrivé au bout, on reprend depuis le début : les photos passées sans verdict
 *  resteraient sinon inaccessibles, alors que le compteur continue de les
 *  annoncer.
 */
function advance() {
  const after = photos.findIndex((p, i) => i > current && p.verdict === "pending");
  if (after !== -1) return show(after);

  const fromStart = photos.findIndex((p) => p.verdict === "pending");
  if (fromStart !== -1) {
    notify("Retour aux photos laissées de côté");
    return show(fromStart);
  }
  notify("Toutes les photos sont jugées");
}

/** Saute à la prochaine photo non jugée, sans rien décider. */
function gotoPending() {
  const after = photos.findIndex((p, i) => i > current && p.verdict === "pending");
  const target = after !== -1 ? after : photos.findIndex((p) => p.verdict === "pending");
  if (target === -1) return notify("Toutes les photos sont jugées");
  show(target);
}

async function undoLast() {
  const result = await invoke<Undone>("undo");
  if (result.index === null) {
    notify("Rien à annuler");
    return;
  }
  // Seule la photo annulée a changé d'état.
  if (result.verdict && result.index !== null) {
    photos[result.index].verdict = result.verdict;
  }
  applyProgress(result.progress);
  show(result.index);
  notify("Verdict annulé");
}

/** Affiche le bilan du tri : combien, et surtout où les retrouver.
 *
 *  Sans lui, rien n'indique que les photos gardées sont restées sur place — au
 *  point de les chercher ailleurs.
 */
function showSummary(progress: Progress) {
  el<HTMLElement>("sumKept").textContent = String(progress.kept);
  el<HTMLElement>("sumRejected").textContent = String(progress.rejected);
  el<HTMLElement>("sumWhere").textContent = `Dossier : ${root}`;

  // Les retenues ne sont rassemblées que sur décision : c'est le seul geste du
  // bilan qui touche aux fichiers.
  const aRassembler = progress.picked > 0;
  const note = el<HTMLElement>("sumPicked");
  const bouton = el<HTMLButtonElement>("sumGroup");
  note.hidden = !aRassembler;
  bouton.hidden = !aRassembler;
  if (aRassembler) {
    note.textContent = `${progress.picked} photo(s) retenue(s) pour publication, encore parmi les autres.`;
    bouton.textContent = `Rassembler les ${progress.picked} retenues`;
  }
  summary.hidden = false;
}

/** Déplace les retenues dans leur sous-dossier, prêtes à passer au développement. */
async function groupSelection() {
  try {
    const result = await invoke<Grouped>("group_selection");
    for (const rang of result.moved) photos[rang].verdict = "pick";
    applyProgress(result.progress);
    notify(`${result.moved.length} photo(s) rassemblée(s) dans _selection/`);
    showSummary(result.progress);
  } catch (error) {
    notify(String(error));
  }
}

function applyProgress(progress: Progress) {
  lastProgress = progress;
  keptCount.textContent = String(progress.kept);
  pickCount.textContent = String(progress.picked);
  rejectCount.textContent = String(progress.rejected);
  pendingCount.textContent = String(progress.pending);
  const done = progress.total - progress.pending;
  const ratio = progress.total === 0 ? 0 : (done / progress.total) * 100;
  progressBar.style.width = `${ratio}%`;

  // Le bilan s'ouvre de lui-même une fois, quand plus rien n'attend.
  if (progress.pending === 0 && progress.total > 0 && !summaryShown) {
    summaryShown = true;
    showSummary(progress);
  }
}

// --- Divers -----------------------------------------------------------------

let toastTimer: number | undefined;

function notify(message: string) {
  toast.textContent = message;
  toast.hidden = false;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (toast.hidden = true), 2200);
}

async function reveal() {
  const path = await invoke<string | null>("photo_path", { index: current });
  if (path) await revealItemInDir(path);
}

/** Ouvre le Finder sur le dossier, en désignant une photo gardée s'il en reste. */
async function revealKept() {
  const kept = photos.findIndex((p) => p.verdict === "keep");
  const path = await invoke<string | null>("photo_path", {
    index: kept === -1 ? current : kept,
  });
  if (path) await revealItemInDir(path);
}

async function toggleFullscreen() {
  const window = getCurrentWindow();
  await window.setFullscreen(!(await window.isFullscreen()));
}

function toggleHelp() {
  shortcuts.hidden = !shortcuts.hidden;
}

// --- Mise à jour --------------------------------------------------------------

const update = el<HTMLElement>("update");
const updateLabel = el<HTMLElement>("updateLabel");
const updateGet = el<HTMLButtonElement>("updateGet");

/** Version proposée par le bandeau, retenue pour le téléchargement. */
let updateVersion = "";

void listen<string>("maj:disponible", ({ payload }) => {
  updateVersion = payload;
  updateLabel.textContent = `Version ${payload} disponible`;
  updateGet.textContent = "Télécharger";
  updateGet.disabled = false;
  update.hidden = false;
});

// Le DMG téléchargé est montré dans le Finder : le glisser dans Applications
// suffit, sans navigateur ni terminal.
void listen<string>("maj:telechargee", ({ payload }) => {
  update.hidden = true;
  void revealItemInDir(payload);
});

void listen("maj:erreur", () => {
  updateLabel.textContent = "Téléchargement impossible";
  updateGet.textContent = "Réessayer";
  updateGet.disabled = false;
});

updateGet.addEventListener("click", () => {
  updateGet.disabled = true;
  updateGet.textContent = "Téléchargement…";
  // Rendre le focus au tri : un bouton resté focalisé rejouerait le clic
  // sur Espace, qui fait avancer les photos.
  updateGet.blur();
  void invoke("download_update", { version: updateVersion });
});

el<HTMLButtonElement>("updateDismiss").addEventListener("click", () => {
  update.hidden = true;
});

// --- Clavier ----------------------------------------------------------------

window.addEventListener("keydown", (event) => {
  // Laisser passer les raccourcis système, sauf ceux qu'on revendique.
  const meta = event.metaKey || event.ctrlKey;

  // En comparaison, le clavier change de sens : les verdicts visent la droite.
  if (comparing) return compareKey(event, meta);

  if (meta && event.key.toLowerCase() === "o") {
    event.preventDefault();
    void chooseFolder();
    return;
  }
  if (meta && event.key.toLowerCase() === "z") {
    event.preventDefault();
    void undoLast();
    return;
  }
  if (meta) return;

  switch (event.key) {
    case "k":
    case "K":
    case "ArrowUp":
      event.preventDefault();
      void decide("keep");
      break;
    case "x":
    case "X":
    case "ArrowDown":
    case "Delete":
    case "Backspace":
      event.preventDefault();
      void decide("reject");
      break;
    case "ArrowRight":
    case " ":
    case "l":
      event.preventDefault();
      show(current + 1);
      break;
    case "ArrowLeft":
    case "h":
      event.preventDefault();
      show(current - 1);
      break;
    case "z":
    case "Z":
      event.preventDefault();
      togglePixelPerfect();
      break;
    case "0":
      fitToScreen();
      break;
    case "a":
    case "A":
      toggleAf();
      break;
    case "b":
    case "B":
      toggleBlown();
      break;
    case "p":
    case "P":
      event.preventDefault();
      void decide("pick");
      break;
    case "i":
    case "I":
      toggleChrome();
      break;
    case "]":
      event.preventDefault();
      gotoBurst(1);
      break;
    case "[":
      event.preventDefault();
      gotoBurst(-1);
      break;
    case "Enter":
      event.preventDefault();
      void keepOnly();
      break;
    case "c":
    case "C":
      event.preventDefault();
      enterCompare();
      break;
    case "s":
    case "S":
      // Rappelable à tout moment, pas seulement en fin de dossier.
      if (summary.hidden) showSummary(lastProgress);
      else summary.hidden = true;
      break;
    case "n":
    case "N":
      event.preventDefault();
      gotoPending();
      break;
    case "u":
    case "U":
      void undoLast();
      break;
    case "f":
    case "F":
      void toggleFullscreen();
      break;
    case "r":
    case "R":
      void reveal();
      break;
    case "?":
      toggleHelp();
      break;
    case "Escape":
      if (!summary.hidden) summary.hidden = true;
      else if (!shortcuts.hidden) shortcuts.hidden = true;
      else if (!update.hidden) update.hidden = true;
      break;
  }
});

window.addEventListener("resize", () => {
  layoutAf();
  applyTransform();
  if (comparing) {
    layoutPaneAf(panes.ref);
    layoutPaneAf(panes.chal);
    applyCompareTransform();
  }
});

el<HTMLButtonElement>("choose").addEventListener("click", () => void chooseFolder());
el<HTMLButtonElement>("help").addEventListener("click", toggleHelp);
el<HTMLButtonElement>("closeHelp").addEventListener("click", toggleHelp);
el<HTMLButtonElement>("sumClose").addEventListener("click", () => (summary.hidden = true));
el<HTMLButtonElement>("sumReveal").addEventListener("click", () => void revealKept());
el<HTMLButtonElement>("sumGroup").addEventListener("click", () => void groupSelection());

void listCards();

// Un dossier fourni au lancement ouvre le tri sans passer par le sélecteur.
void invoke<string | null>("initial_folder").then((folder) => {
  if (folder) void openFolder(folder);
});

// La vérification de mise à jour part une fois l'interface posée, en
// arrière-plan ; hors connexion elle s'éteint sans rien afficher.
window.setTimeout(() => void invoke("check_update"), 2000);

// Dépôt d'un dossier — ou d'un fichier, dont on prend le dossier parent.
void getCurrentWebview().onDragDropEvent((event) => {
  if (event.payload.type !== "drop") return;
  const [first] = event.payload.paths;
  if (!first) return;
  const folder = /\.[A-Za-z0-9]{2,5}$/.test(first)
    ? first.slice(0, first.lastIndexOf("/"))
    : first;
  void openFolder(folder);
});
