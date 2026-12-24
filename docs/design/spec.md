# Spécification design : carte vivante des bus de Wallonie

Nom du produit : **Navibee**, choisi par le client le 23 décembre 2026. La mascotte, une abeille à casquette et écharpe bleu marine, sert aussi de logo.
Cible : Expo / React Native, iOS et Android ; web en complément. Interface en français.

Ce document se lit avec le code ouvert. Les noms de tokens, de composants et de clés sont en anglais. Les dimensions sont en pt (iOS) = dp (Android).

**À vérifier avant toute publication** : disponibilité du nom « Navibee » (marques Benelux et UE, stores, domaine). Rien n’a encore été vérifié pour ce nom.

---

## 0. Ce que disent les données, et ce que cela change

Mesuré dans le GTFS `tec.zip` (version 20261222) :

| Constat | Conséquence de design |
|---|---|
| Les **847 lignes ont toutes la même couleur** : `FFCD00`, texte `000000`. | La couleur ne distingue pas les lignes. C'est le **numéro** qui identifie. Le code lit quand même `route_color`, au cas où le flux évoluerait. |
| **135 numéros sont portés par plusieurs lignes.** Il existe sept lignes 25 (Charleroi, Liège, Dinant, Arlon…). | Un numéro n'apparaît jamais seul hors de la carte : toujours avec son parcours et sa zone. Les favoris sont liés à `route_id`, jamais au numéro. |
| Numéros de 1 à 5 caractères (`1`, `162a2`, `413/2`, `CityO`). | Le badge s'élargit ; pas de pastille ronde. |
| 46 531 entrées dans `stops`, dont 15 649 arrêts parents et environ 30 900 quais. | La recherche renvoie l'arrêt parent. Les quais se choisissent dans la fiche. |
| Noms en `LOCALITE Arrêt` (`POULSEUR Eglise`), jusqu'à 50 caractères environ. | Séparer localité et arrêt à l'affichage (§ 4.0). |
| 3 lignes de type métro et 1 de type tram. | Libellé selon `route_type` : bus, tram, métro. Le compteur dit « véhicules » quand il les mélange. |
| `wheelchair_accessible` vaut 1 pour **toutes** les courses ; `bikes_allowed` est toujours vide. | Ne rien promettre sur l'accès du véhicule ni sur les vélos. L'accessibilité des **quais** varie, elle, et s'affiche. |
| Aucune donnée d'occupation. | L'affluence est toujours attribuée aux voyageurs, avec son âge. |

---

## 1. Direction

**La carte se tait, la girouette parle.** La girouette est le panneau lumineux à l'avant du bus : numéro clair sur fond noir. C'est aussi l'objet qui montre une direction. Navibee en fait son seul signe graphique fort : le marqueur sur la carte, le badge de ligne dans les listes et le numéro en tête de fiche sont le même objet à trois tailles. Autour, tout recule : fond de carte gris pierre sans commerces ni pictogrammes, surfaces planes, une seule famille de caractères née de la signalétique d'une ville, et un seul accent, le **bleu marine** de la mascotte (il remplace le bruyère prévu au départ, dont les valeurs ci-dessous ne valent plus), réservé à ce qui concerne l'utilisateur (sa position, sa sélection, ses suivis, ses actions). Un bus à l'heure ne porte aucune marque ; seul un écart en ajoute une. L'attention va donc d'elle-même aux bus en retard, sans légende à apprendre.

- **Personnalité** : posée, précise, locale, franche. Elle exclut le spectaculaire, le ludique criard et le jargon.
- **Différence avec les apps de radar** : pas de carte sombre saturée d'icônes ; la densité se règle par le zoom, et l'âge de chaque donnée se voit.
- **Différence avec le TEC** : ni logo, ni aplats jaunes, ni jaune comme couleur d'interface. `FFCD00` n'entre que comme **donnée** (`route_color`), dans la girouette et le tracé d'une ligne.
- **Photo** : seules les photos de bus des contributeurs, en 4:3, non retouchées. Pas de banque d'images. Sans photo, on affiche une phrase, pas une illustration.
- **Icônes** : une seule bibliothèque, trait 1,75 pt, `lucide-react-native` ; SF Symbols acceptés dans la barre d'onglets native iOS. Jamais d'emoji.
- **Ce qui bouge** : les bus, et ce que le doigt déplace. Rien d'autre ne s'anime en continu.

---

## 2. Tokens

### 2.1 Couleurs

Les rapports sont calculés (formule WCAG 2.x) sur `surface.base` / `surface.raised` / `surface.sunken`. Seuils : 4,5 pour le texte, 3 pour les contours de contrôles et les pictogrammes.

| Token | Clair | Rapports | Sombre | Rapports | Rôle |
|---|---|---|---|---|---|
| `surface.base` | `#F3F5F6` | | `#111618` | | Fond d'écran |
| `surface.raised` | `#FFFFFF` | | `#1B2225` | | Feuille, barre, champ |
| `surface.sunken` | `#E4E9EB` | | `#0B0F10` | | Zone en creux, piste de curseur |
| `ink.primary` | `#141A1C` | 16,1 / 17,6 / 14,4 | `#EDF1F2` | 16,0 / 14,2 / 16,9 | Texte |
| `ink.secondary` | `#465257` | 7,4 / 8,1 / 6,6 | `#AEBABE` | 9,2 / 8,1 / 9,7 | Texte d'appoint. Pas de niveau plus pâle. |
| `line.control` | `#758287` | 3,6 / 4,0 / 3,2 | `#74838A` | 4,7 / 4,1 / 4,9 | Contour de champ, d'interrupteur |
| `line.subtle` | `#CBD3D6` | décoratif | `#333D41` | décoratif | Filet entre lignes de liste |
| `accent.base` | `#8E2A6B` | 7,1 / 7,8 / 6,4 | `#EBA0CC` | 9,1 / 8,0 / 9,6 | Action, sélection, position |
| `accent.on` | `#FFFFFF` | 7,8 sur accent | `#2B0A1F` | 9,0 sur accent | Texte sur accent |
| `accent.soft` | `#F5E4EF` | accent dessus : 6,4 | `#41203A` | accent dessus : 7,0 | Fond d'élément sélectionné |
| `status.late` | `#A23600` | 6,3 / 6,9 / 5,6 | `#FFA266` | 9,2 / 8,2 / 9,7 | Retard |
| `status.early` | `#1B5C9E` | 6,3 / 6,8 / 5,6 | `#90C2FF` | 9,9 / 8,7 / 10,4 | Avance |
| `status.ok` | `#1E6643` | 6,3 / 6,9 / 5,7 | `#84D3A5` | 10,3 / 9,1 / 10,9 | Envoi réussi, contribution confirmée |
| `status.danger` | `#AD231C` | 6,3 / 6,9 / 5,7 | `#FFA097` | 9,3 / 8,2 / 9,8 | Erreur, suppression, course supprimée |
| `past.base` | `#2C4A5E` | blanc dessus : 9,3 | `#B5D3E4` | `past.on` dessus : 10,4 | Mode Passé uniquement |
| `past.on` | `#FFFFFF` | | `#10222E` | | Texte sur `past.base` |
| `sign.body` | `#15181A` | | `#050607` | | Corps de la girouette, dans les deux thèmes |
| `sign.text` | `route_color` | `FFCD00` : 11,9 | `route_color` | 13,5 | Numéro |

« À l'heure » n'a pas de couleur : c'est `ink.primary`, sans signe.

**Fond de carte**

| Token | Clair | Sombre |
|---|---|---|
| `map.land` | `#EDF0EF` | `#1A2022` |
| `map.water` | `#C3D7E0` | `#0F2530` |
| `map.forest` | `#DDE6DC` | `#1B2822` |
| `map.road` | `#FFFFFF` | `#30393D` |
| `map.label` | `ink.secondary`, halo `map.land` 1,5 pt | idem |

- En clair, le corps de la girouette donne 12:1 à 17,8:1 sur ces quatre fonds.
- **Le jaune ne touche jamais le fond clair** : 1,0:1 sur l'eau, 1,3:1 sur la terre. Il est toujours cerné de `sign.body`.
- En sombre, le corps disparaît dans la carte (1,2 à 1,7:1). On ajoute un **contour de 1,5 pt en `route_color`** (7,9:1 au moins).

**Règle si le flux change de couleurs** : soit `c = route_color`. Si le contraste de `c` sur `sign.body` atteint 4,5, le numéro est en `c` sur `sign.body`. Sinon, la girouette est remplie de `c`, le numéro est blanc ou noir (le meilleur contraste des deux) et le contour est blanc en thème sombre. Fonction unique et testée : `getSignColors(routeColor, scheme)`.

Le thème suit le système. Avec « Augmenter le contraste », `ink.secondary` devient `ink.primary` et `line.subtle` devient `line.control`.

### 2.2 Typographie

**Sofia Sans**, dessinée à l'origine pour la ville de Sofia, licence OFL. Une famille, deux largeurs :

- `@expo-google-fonts/sofia-sans` : 400, 600, 700. Tout le texte.
- `@expo-google-fonts/sofia-sans-extra-condensed` : 700, 800. Numéros de ligne, heures et minutes : de grands chiffres dans peu de place.

Ne charger que ces cinq fichiers.

| Token | Police / graisse | Taille / interligne | Usage |
|---|---|---|---|
| `type.signXL` | Extra Condensed 800 | 44 / 44 | Numéro en tête de fiche ligne ou véhicule |
| `type.minutes` | Extra Condensed 700 | 30 / 32 | Minutes avant passage, horloge du mode Passé |
| `type.title` | Sans 700 | 24 / 29 | Titre d'écran ou de fiche |
| `type.heading` | Sans 700 | 19 / 24 | Titre de section |
| `type.body` | Sans 400 | 17 / 24 | Texte courant |
| `type.bodyStrong` | Sans 600 | 17 / 24 | Nom d'arrêt, destination, bouton |
| `type.meta` | Sans 400 | 15 / 20 | Localité, âge de la donnée |
| `type.label` | Sans 600 | 13 / 17 | Étiquette de contrôle. Minimum hors carte. |
| `type.signM` | Extra Condensed 800 | 20 / 22 | Badge de ligne dans une liste |
| `type.signS` | Extra Condensed 800 | 15 / 16 | Marqueur sur la carte |

- Casse de phrase partout. Pas de capitales d'interface ni d'interlettrage ajouté.
- **Chiffres** : les minutes et l'horloge ne doivent pas trembler. Essayer `fontVariant: ['tabular-nums']` ; la présence de `tnum` n'a pas pu être confirmée. À défaut, chaque chiffre va dans une cellule de largeur fixe (`TickerDigits`).
- MapLibre ne lit pas les polices de l'app : générer les glyphes PBF de Sofia Sans et Sofia Sans Extra Condensed et les servir avec le style.
- Si la police n'est pas chargée, afficher tout de suite en police système. Ne jamais bloquer la carte pour cela.

### 2.3 Espacement, formes, profondeur

```ts
export const space  = { x1: 4, x2: 8, x3: 12, x4: 16, x5: 24, x6: 32, x7: 48 };
export const radius = { sign: 3, control: 10, sheet: 18, round: 999 };
export const size   = { touch: 48, row: 60, mapButton: 48, icon: 22, sheetGrabber: 36 };
export const edge   = 16; // screen gutter
```

- `radius.sign` (3) : la girouette est un objet presque carré. `radius.control` : boutons et champs. `radius.sheet` : haut de feuille. `radius.round` : position de l'utilisateur et interrupteurs seulement. Pas de bouton pilule.
- Les listes sont des lignes séparées par un filet, **pas des cartes**.
- Une seule ombre, `shadow.float` : `0 2 8 rgba(10,16,18,0.18)`, pour ce qui flotte au-dessus de la carte. En sombre : pas d'ombre, contour `line.subtle`.
- Cible tactile : 48 × 48 au minimum, 8 pt entre deux cibles.

### 2.4 Mouvement

| Token | Valeur | Usage |
|---|---|---|
| `motion.press` | 90 ms, `ease-out` | Réponse au toucher (opacité 0,7) |
| `motion.swap` | 180 ms, `ease-out` | Changement de contenu, apparition d'une étiquette |
| `motion.sheet` | ressort `damping 30, stiffness 300, mass 1` | Paliers de feuille, interruptible |
| `motion.camera` | 450 ms, `cubic-bezier(.2,0,0,1)` | Recentrage ; 0 ms si le trajet dépasse 3 écrans |
| `motion.bus` | linéaire, durée = écart entre deux relevés (borné à 5–30 s) | Déplacement d'un véhicule |

Haptique : légère à l'ouverture d'un véhicule et à chaque quart d'heure du curseur Passé ; « succès » quand un signalement est reçu. Rien d'autre.

---

## 3. Navigation

**Trois onglets, une carte toujours présente.**

```
Carte                        Trajet                    Suivis
├ Recherche                  ├ Départ / arrivée        ├ Lignes et arrêts suivis
├ Véhicule                   ├ Résultats               ├ Alertes qui me concernent
├ Ligne                      ├ Détail et guidage       ├ Règles de notification
├ Arrêt                      └ Titre de transport      └ Profil (en-tête, à droite)
├ Alertes du réseau                                       ├ Compte
├ Passé (mode)                                            ├ Mes contributions, badges
├ Vue en liste                                            ├ Carnet du réseau
└ Le réseau en direct                                     ├ Données ouvertes
   (données ouvertes, comprendre)                         └ Réglages, aide, mentions
```

| Fonction | Chemin le plus court depuis l'ouverture |
|---|---|
| Voir tous les bus | 0 geste |
| Voir une ligne | Toucher un bus, puis son numéro ; ou recherche |
| Signaler un bus complet | Toucher le bus, « Signaler » |
| Remonter dans le temps | Bouton horloge sur la carte |
| Alertes du réseau | Bouton Calques de la carte, ou onglet Suivis |
| Données ouvertes | Toucher le compteur « 545 véhicules en direct » |
| Acheter un titre | Onglet Trajet ; aussi en bas de chaque itinéraire |

- **Pourquoi trois** : regarder, aller quelque part, retrouver ce que je suis. Un onglet « Plus » serait un tiroir ; on accède au reste depuis ce qui le concerne.
- **Modèle de feuille** : une seule feuille, non modale, sur la carte. Véhicule → ligne → arrêt **remplace** le contenu et empile un retour ; jamais deux feuilles superposées. Paliers : `peek` (selon le contenu, environ 132 pt), `half` (50 %), `full` (haut de la zone sûre).
- **Liens profonds** : `/line/:routeId`, `/stop/:stopId`, `/vehicle/:tripId`, `/trip`, `/following`, `/network`, `/network/data`. Le mode Passé ajoute `?at=ISO8601`.
- **Tablette et web (≥ 840 pt)** : la feuille devient un panneau gauche de 380 pt, les onglets passent en tête du panneau, la carte occupe le reste. Mêmes composants et mêmes fonctions.

---

## 4. Écrans

Les heures, lignes, pourcentages et retards des schémas sont des exemples, pas des mesures.

### 4.0 Règles communes

**Badge de ligne `LineSign`** : fond `sign.body`, numéro `sign.text`, rayon 3, hauteur 28, largeur minimale 36, marge latérale 7. Toujours suivi du parcours. Si le numéro existe ailleurs dans le réseau, ajouter la zone, déduite de la lettre du `route_id` : B Brabant wallon, C Charleroi, H Hainaut, L Liège-Verviers, N Namur, X Luxembourg. Cette correspondance est déduite des parcours : à valider. Quinze numéros se répètent encore **à l'intérieur** du Hainaut : le parcours reste donc indispensable.

**Noms d'arrêt** : `formatStopName(raw)` sépare les premiers mots en capitales (localité) du reste. `POULSEUR Eglise` donne « Eglise » en `bodyStrong` et « Poulseur » en `meta`. Garder l'orthographe de la source, sans deviner les accents. Si la séparation échoue, afficher le nom brut.

**Heures** : moins de 60 min : `4 min`. Au-delà : `14:32`. Heure prévue barrée seulement si elle diffère de l'heure estimée. Une heure non temps réel porte « prévu ».

**Écart affiché** (secondes → texte)

| État | Seuil | Texte | Repère visuel en plus de la couleur |
|---|---|---|---|
| `early` | < −60 | `2 min d'avance` | Chevron vers la gauche |
| `onTime` | −60 à 179 | `à l'heure` | Aucun |
| `late` | 180 à 599 | `6 min de retard` | Signe `+` et chiffre |
| `veryLate` | ≥ 600 | `14 min de retard` | `+` et chiffre, étiquette pleine |
| `unknown` | absent | `horaire prévu` | Contour en tirets |
| `canceled` | supprimée | `supprimé` | Texte barré et mot |

L'arrondi se fait vers le bas : on n'annonce pas un retard plus grand que la réalité, sinon le voyageur rate son bus.

**Fraîcheur `FreshnessLabel`**, d'après l'heure du relevé et non celle du téléchargement :

| Âge | État | Affichage |
|---|---|---|
| < 45 s | `live` | « il y a 12 s », texte normal |
| 45 s à 3 min | `aging` | « il y a 2 min » ; marqueur à 60 %, arrêté |
| 3 à 10 min | `stale` | « Dernière position il y a 6 min » ; marqueur en contour |
| > 10 min | `lost` | Retiré de la carte ; la fiche ouverte reste, avec une explication |

Un véhicule n'est **jamais extrapolé** au-delà de son dernier relevé. Il glisse du relevé précédent au dernier : l'image a donc un intervalle de retard (~15 s), et la page « Comprendre » le dit.

**États système communs**

| État | Traitement |
|---|---|
| `loading` | Lignes de texte grisées, fixes (sans balayage lumineux), après 300 ms. La carte s'affiche avant les bus. |
| `empty` | Une phrase et une action. Pas d'illustration. |
| `error` | Bandeau dans la zone concernée, avec « Réessayer ». Jamais plein écran si une partie marche. |
| `offline` | Bandeau `StatusBar` : heure des dernières données. Horaires, favoris et lignes en cache restent consultables. |
| `stale` | Bandeau si le flux entier a plus de 2 min : « Le TEC n'envoie plus de positions depuis 14:06. » |

### 4.1 Carte (accueil)

**But** : voir où sont les bus maintenant, et en ouvrir un en un geste.

```
┌──────────────────────────────────────┐
│ 545 véhicules en direct · il y a 8 s │  NetworkCounter (vers /network)
│                                      │
│        ┌────┐                        │
│        │ 48 ▶                  ┌───┐ │
│        └────┘ +6               │ ≡ │ │  Vue en liste
│   ┌───┐                        ├───┤ │
│   ◀ 1 │          ·             │ ◱ │ │  Calques
│   └───┘      ◉ moi             ├───┤ │
│                    ┌────┐      │ ◷ │ │  Passé
│                    │ E69 ▶     ├───┤ │
│                    └────┘      │ ➤ │ │  Me localiser
│ ┌──────────── ▂▂▂ ──────────────┐└──┘│
│ │ Ligne, arrêt ou adresse       │    │  SearchField
│ ├───────────────────────────────┤    │
│ │ [ 1 ] Gare Centrale     3 min │    │  NearbyDepartures (2 lignes)
│ │ [ 48] Sart-Tilman  6 min · +6 │    │
│ └───────────────────────────────┘    │
│    Carte        Trajet      Suivis   │
└──────────────────────────────────────┘
```

**Composants** : `LiveMap`, `NetworkCounter`, `MapControls`, `HomeSheet`, `SearchField`, `DepartureRow`, `StatusBar`.

- La recherche est **en bas**, sous le pouce, dans la feuille. Le haut ne porte que le compteur.
- Première ouverture : pas d'introduction. Carte sur la Wallonie entière ; la feuille propose « Voir les bus autour de moi », qui déclenche alors la demande de position. Ensuite, reprise de la dernière vue.
- **Calques** : bus en retard seulement, lignes suivies seulement, arrêts, alertes. Un filtre actif s'affiche à la place du compteur : « 38 véhicules en retard · Tout afficher ».
- L'attribution du fond de carte reste visible au-dessus de la feuille en `peek`.

**Gestes**

| Geste | Effet | Équivalent sans geste |
|---|---|---|
| Pincer, double toucher | Zoom | Boutons + et − (Réglages, ou d'office avec lecteur d'écran) |
| Toucher un véhicule | Sélection, fiche en `peek` | Vue en liste |
| Toucher plusieurs véhicules superposés (rayon 24 pt) | Petite liste « 3 véhicules ici » | Vue en liste |
| Appui long | « Partir d'ici », « Aller ici », « Arrêts proches » | Recherche d'adresse |
| Glisser la feuille | Paliers | Toucher la poignée |

Rotation et inclinaison de la carte désactivées : le nord reste en haut, et les nez des girouettes restent lisibles.

**États** : chargement : compteur « Recherche des véhicules ». Nuit : « Aucun véhicule en circulation. Premier départ près de vous à 04:52. » Position refusée : la feuille montre les lignes suivies et « Choisir un lieu ». Hors ligne : derniers véhicules en contour pendant 10 min, puis arrêts seuls.

### 4.2 Recherche

**But** : un seul champ pour lignes, arrêts et adresses. Feuille en `full`, clavier ouvert.

```
┌──────────────────────────────────────┐
│ 25                         Annuler   │
├──────────────────────────────────────┤
│ Lignes                               │
│ [ 25 ] Chênée - Sauheid - CHU…       │
│        Liège-Verviers · 4 véhicules  │
│ [ 25 ] Dinant - Beauraing            │
│        Namur · aucun en circulation  │
│ [ 25 ] Jodoigne - Gembloux           │
│        Brabant wallon · 2 véhicules  │
├──────────────────────────────────────┤
│ Arrêts                               │
│ …                                    │
└──────────────────────────────────────┘
```

- Tri : lignes suivies, puis proximité (centre de la carte), puis numéro exact. Insensible aux accents et à l'ordre des mots.
- L'index des lignes et arrêts est local et marche hors ligne ; les adresses demandent le réseau.
- Champ vide : recherches récentes, stockées sur l'appareil, avec « Effacer ».
- Aucun résultat : « Rien pour “ghlin eglse”. Essayez le nom de la localité seul. »

### 4.3 Véhicule

**But** : répondre dans l'ordre à : où va-t-il, est-il à l'heure, quand est-il à mon arrêt, y a-t-il de la place.

```
┌──────────────── ▂▂▂ ─────────────────┐
│ ┌──────┐ Sart-Tilman            ✕    │
│ │  48  │ 6 min de retard             │  peek
│ └──────┘ il y a 12 s · 30 km/h       │
│ [ Suivre la ligne ]  [ Signaler ]    │
├──────────────────────────────────────┤
│ Affluence                            │  half
│ ▮▮▯ Debout · 1 voyageur, il y a 3 min│
├──────────────────────────────────────┤
│ Prochains arrêts                     │
│ ┃                                    │
│ ◆ Opéra                      1 min   │
│ ┃ Liège                              │
│ ○ Place des Guillemins       7 min   │
│ ┃ Liège · votre arrêt suivi          │
│ ○ …                                  │
│ Voir les 14 arrêts précédents        │
├──────────────────────────────────────┤
│ Photo du véhicule                    │  full
│ [ image 4:3 ]     Photo : pseudonyme │
│ Ajouter une photo                    │
├──────────────────────────────────────┤
│ Partager · Où était-il avant ?       │
└──────────────────────────────────────┘
```

**Composants** : `VehicleHeader`, `DelayText`, `FreshnessLabel`, `CrowdingLine`, `StopTimeline`, `VehiclePhoto`, `PrimaryButton`, `SecondaryButton`.

- À l'ouverture, la caméra **suit** le véhicule. Un déplacement manuel arrête le suivi ; « Recentrer » apparaît.
- Tracé de la ligne : 7 pt `sign.body` avec âme de 3 pt en `route_color`. Partie parcourue à 35 %. Les autres véhicules passent à 40 %, sauf ceux de la ligne.
- **Vitesse** : arrondie à 5 km/h, « à l'arrêt » sous 3 km/h. Pas de record, de moyenne ni de comparaison aux limitations : l'app montre un service, elle ne surveille pas un conducteur.
- `CrowdingLine` sans signalement : « Pas d'info sur l'affluence. Vous êtes à bord ? » avec « Signaler ». Pas de prévision tant qu'aucune donnée ne la fonde.

**États** : position perdue : « Ce bus n'envoie plus sa position depuis 14:06. Les heures ci-dessous sont celles de l'horaire. » Course terminée : « Arrivé à Sart-Tilman à 14:31 », avec « Voir la ligne ». Course supprimée : bandeau `status.danger` et prochain départ. Sans photo : une ligne de texte, pas de cadre vide.

**Gestes** : glisser vers le bas en `peek` ferme. Toucher le numéro ouvre la ligne, toucher un arrêt ouvre l'arrêt.

### 4.4 Signaler (affluence)

Feuille courte qui remplace la fiche. Deux gestes en tout.

```
┌──────────────── ▂▂▂ ─────────────────┐
│ Dans ce bus 48, il reste…       ✕    │
│ ┌──────────────────────────────────┐ │
│ │ ▮▯▯  Des places assises          │ │
│ ├──────────────────────────────────┤ │
│ │ ▮▮▯  Des places debout           │ │
│ ├──────────────────────────────────┤ │
│ │ ▮▮▮  Plus de place : bus complet │ │
│ └──────────────────────────────────┘ │
│ Votre position sert une fois, pour   │
│ vérifier que vous êtes près du bus.  │
│ Elle n'est pas conservée.            │
└──────────────────────────────────────┘
```

- Trois options de même taille et de même valeur en points. On demande un état, jamais « signaler un problème ».
- Toucher envoie, puis : « Merci, c'est envoyé » avec « Annuler » pendant 10 s (hors lecteur d'écran, où le bouton reste jusqu'à la fermeture).
- **Durée de vie** : 10 min, ou la fin de la course. L'âge est toujours affiché.
- **Poids** : 1 signalement : « Signalé complet par 1 voyageur ». 2 signalements concordants de personnes différentes : « Complet selon 2 voyageurs ». Avis contraires : « Avis partagés », avec le plus récent.
- Sans compte : autorisé, avec un identifiant d'appareil limité en débit, sans points.
- Position refusée : signalement accepté avec un poids moindre, noté « position non vérifiée », sans points.
- Trop loin du véhicule (> 200 m, à ajuster) : « Vous semblez loin de ce bus. Le signalement est réservé aux personnes à bord ou à l'arrêt. »
- Hors ligne : refus clair, pas de file d'attente. Un signalement d'affluence envoyé en retard serait faux.

### 4.5 Ligne

**But** : toute la ligne d'un coup d'œil, sur la carte et en schéma.

```
┌──────────────────────────────────────┐
│   carte : tracé, véhicules, arrêts   │
├──────────────── ▂▂▂ ─────────────────┤
│ ┌──────┐ Gare - Sart-Tilman     ✕    │
│ │  48  │ Liège-Verviers              │
│ └──────┘ 7 bus · 5 à l'heure         │
│ [ Suivre ]        [ Horaires ]       │
│ Vers Sart-Tilman | Vers la gare      │  SegmentedControl
├──────────────────────────────────────┤
│ ! Arrêt Opéra non desservi jusqu'au… │  AlertRow
├──────────────────────────────────────┤
│ ●  Gare des Guillemins               │
│ ┃▸ bus à l'heure                     │  LineDiagram
│ ●  Place du Général Leman            │
│ ┃                                    │
│ ●  Opéra                             │
│ ┃▸ bus, 6 min de retard              │
└──────────────────────────────────────┘
```

- `LineDiagram` : la ligne à la verticale, les bus entre deux arrêts, mis à jour par pas (pas d'animation continue). C'est aussi la **meilleure vue pour lecteur d'écran** : elle dit la même chose que la carte.
- Carte cadrée sur le tracé ; les autres lignes disparaissent. Retour : elles reviennent.
- Variantes de parcours : montrer la plus fréquente du jour et « 2 autres parcours ».
- Sens : utiliser le terminus (`trip_headsign`), jamais « aller » ou « retour ».
- Aucun bus : « Aucun bus sur la ligne pour l'instant. Prochain départ à 16:10 de Gembloux. »

### 4.6 Arrêt

**But** : le prochain bus utile, vu depuis l'abri.

```
┌──────────────── ▂▂▂ ─────────────────┐
│ Opéra                      ☆    ✕    │
│ Liège · 240 m · quai accessible      │
│ Tous les quais | Quai A | Quai B     │
├──────────────────────────────────────┤
│ [ 48 ] Sart-Tilman             3 min │
│        6 min de retard · debout      │
│ [ 1  ] Coronmeuse              5 min │
│        à l'heure                     │
│ [ 12 ] Jupille                 14:52 │
│        horaire prévu                 │
│ Départs suivants                     │
├──────────────────────────────────────┤
│ [ Aller à cet arrêt ]                │
└──────────────────────────────────────┘
```

- Tri par heure estimée. Filtre par ligne si plus de 4 lignes desservent l'arrêt.
- Toucher un départ ouvre le véhicule s'il circule, sinon la ligne.
- **Accessibilité du quai** : `1` « quai accessible », `2` « quai non accessible en fauteuil », vide ou `0` « accessibilité non renseignée ». Préciser que l'information vient du TEC.
- Vide : « Plus de départ aujourd'hui. Premier départ demain à 05:41. »
- Hors ligne : horaires en cache, tous marqués « prévu ».

### 4.7 Passé (mode de la carte)

**But** : revoir la carte à une heure passée ; comprendre une attente ou un trou dans le service.

```
┌──────────────────────────────────────┐
│▓ Passé · mardi 22 décembre      ✕   ▓│  PastBanner (past.base)
│▓                                    ▓│
│        carte, girouettes figées      │
│                                      │
│ ┌──────────────────────────────────┐ │
│ │ 17:42           [ Revenir au     │ │
│ │                   direct ]       │ │
│ │ ┈┈┈┈┈┈┈┈╎┈┈┈┈●┈┈┈┈╎┈┈┈░░░┈┈┈┈┈   │ │  TimeScrubber
│ │ 06      12        18       24    │ │
│ │ [ −1 min ] [ Lire ] [ +1 min ]   │ │
│ │ Vitesse : 10×      Autre jour    │ │
│ └──────────────────────────────────┘ │
└──────────────────────────────────────┘
```

- **Impossible à confondre avec le direct** : bandeau `past.base` plein, cadre de 3 pt autour de la carte, horloge permanente, mot « Passé ».
- Piste : heures de 4 h à 4 h (journée de service). Hauteur = nombre de véhicules en circulation ; ce n'est pas décoratif, elle sert de repère. Trous de collecte hachurés : « Pas de données entre 13:10 et 13:25 ».
- Glisser : la carte se met à jour en continu si les données sont là, sinon au relâchement. S'écarter verticalement du curseur affine à la minute. Vitesses : 1×, 10×, 60×.
- Depuis une fiche véhicule ou ligne, « Où était-il avant ? » ouvre le mode **filtré sur la course ou la ligne**.
- Actions sans objet masquées : signaler, suivre, itinéraire, achat.
- Profondeur d'historique : valeur `history.maxAge` fournie par le serveur. Proposition : 30 jours, **à valider avec le volet RGPD**, car un historique par véhicule peut révéler l'activité d'un conducteur. Aucun identifiant de conducteur, ni parcours d'un véhicule sur plusieurs jours.
- Chargement : garder la dernière image, horloge à 60 %. Hors ligne : seules les tranches déjà vues.

### 4.8 Vue en liste

**But** : alternative complète à la carte, et non une version réduite. Bouton `≡`, et ouverture par défaut proposée quand un lecteur d'écran est actif.

```
┌──────────────────────────────────────┐
│ Autour de moi                 Carte  │
│ Arrêts | Véhicules | Lignes          │
├──────────────────────────────────────┤
│ Opéra · 240 m au nord                │
│ [ 48 ] Sart-Tilman             3 min │
│ [ 1  ] Coronmeuse              5 min │
│ Place Cathédrale · 310 m à l'est     │
│ …                                    │
└──────────────────────────────────────┘
```

Chaque élément ouvre la même fiche que la carte. Distance et direction en mots. Rafraîchissement sans déplacer les lignes sous le doigt : l'ordre ne change qu'au retour en haut ou sur « Actualiser ».

### 4.9 Trajet

**But** : de porte à porte, avec les heures réelles.

```
┌──────────────────────────────────────┐
│ De   Ma position                  ⇅  │
│ À    Adresse, arrêt ou lieu          │
│ Partir maintenant ▾     Options ▾    │
├──────────────────────────────────────┤
│ 14:36 → 15:12                 36 min │
│ marche 4 · [48] 22 · marche 3        │
│ Départ dans 6 min · bus à l'heure    │
├──────────────────────────────────────┤
│ 14:41 → 15:20                 39 min │
│ marche 4 · [1] 9 · [25] 14 · marche 2│
│ 4 min pour changer : c'est court     │
└──────────────────────────────────────┘
```

**Détail** : même `StopTimeline` que la fiche véhicule, carte au-dessus.

```
│ 14:36  Marcher 4 min jusqu'à Opéra   │
│ 14:42  [ 48 ] vers Sart-Tilman       │
│        6 min de retard               │
│        11 arrêts · descendre à CHU   │
│ 15:09  Marcher 3 min                 │
│ 15:12  Arrivée                       │
│ [ Suivre ce trajet ]                 │
│ Titre de transport            Voir   │
```

- Trois résultats au plus, puis « Plus tard ». Tri : arrivée la plus tôt. Un seul mot distingue un résultat si utile : « le plus rapide », « sans changement », « moins de marche ».
- Options : marche maximale, éviter les changements, quais accessibles seulement. Avec cette dernière, dire quand l'information manque.
- **Suivre ce trajet** : notification quand il faut partir, avant la descente, et si une correspondance est menacée. Position traitée sur l'appareil. Trajet effacé à l'arrivée.
- **Limite à dire** : « Itinéraires en bus, tram et métro du TEC. Les trains ne sont pas inclus. » Le cas échéant, renvoyer vers un planificateur multimodal.
- Aucun résultat : « Pas de trajet TEC à cette heure. Premier possible demain à 05:41. » Hors ligne : dernier trajet consulté, avec son heure de calcul.

### 4.10 Titre de transport

**But** : aider à acheter, sans laisser croire que l'app vend.

```
┌──────────────────────────────────────┐
│ ‹  Titre de transport                │
│                                      │
│ Navibee ne vend pas de titres.       │
│ L'achat se fait chez le TEC, dans    │
│ son app ou sur son site.             │
│                                      │
│ Votre trajet : Opéra → CHU, ligne 48 │
│ [ Ouvrir l'app TEC ]                 │
│ Aller sur letec.be                   │
│                                      │
│ Navibee ne reçoit ni votre paiement  │
│ ni votre titre.                      │
└──────────────────────────────────────┘
```

- La fiche App Store de l'app TEC annonce la vente de titres TEC et SNCB et la recharge MOBIB par NFC. Les liens viennent de la configuration du serveur, pour être corrigés sans nouvelle version.
- **Aucun prix** tant qu'une source officielle ne les fournit pas. Pas de faux panier, ni de bouton « Acheter ».
- App TEC non installée : le bouton devient « Installer l'app TEC ». Hors ligne : « L'achat demande une connexion. »
- Si un accord ouvre la vente, l'écran devient le point d'entrée ; l'emplacement ne change pas.

### 4.11 Suivis et notifications

**But** : l'état de mes lignes en un regard, et des notifications qui ne lassent pas.

```
┌──────────────────────────────────────┐
│ Suivis                      Profil   │
├──────────────────────────────────────┤
│ [ 48 ] Gare - Sart-Tilman            │
│ 6 min de retard à Opéra              │
│ Lun–ven, 07:30–08:30                 │
│ [ 1  ] Coronmeuse - Gare             │
│ Rien à signaler                      │
├──────────────────────────────────────┤
│ Opéra · Liège                        │
│ [ 48 ] 3 min   [ 1 ] 5 min           │
├──────────────────────────────────────┤
│ Alertes sur vos lignes           2   │
│ Toutes les alertes du réseau         │
└──────────────────────────────────────┘
```

**Régler une ligne (`FollowRuleEditor`)** : arrêt (facultatif) ; jours et plage horaire ; me prévenir de : retard à partir de 5 / 10 / 15 min, course supprimée, alerte, bus complet confirmé. Par défaut : jours ouvrables, plage à choisir, retard de 10 min, suppression et alerte activées.

- La permission système est demandée **au premier suivi**, après le choix de la plage. Refus : le suivi reste actif dans l'app, et une ligne l'explique.
- **Sans compte** : tout marche avec un jeton d'appareil. Le compte ne sert qu'à synchroniser.
- Limites : une notification par course et par motif ; un nouvel avis seulement si le retard s'aggrave de 5 min ; 4 par jour et par ligne ; regroupement au-delà. Niveau « urgent » d'iOS réservé à « il faut partir » et à une suppression dans l'heure.
- Actions sur la notification : « Voir le bus », « Silence aujourd'hui ».
- Glisser une ligne vers la gauche : « Ne plus suivre », annulable 6 s. Même action dans le menu `⋯`.
- Vide : « Suivez une ligne pour voir ici son état et être prévenu d'un retard. » avec « Chercher une ligne ».

### 4.12 Alertes

- Environ 1 400 alertes : ne jamais ouvrir sur la liste brute. Ordre : mes lignes, autour de moi, puis tout, groupé par zone et par ligne. Filtres : maintenant / à venir.
- Ligne : badge(s), première phrase, période. Détail : texte intégral du TEC, arrêts touchés sur la carte, source et heure de publication. **Ne pas réécrire le texte officiel.**
- Au-delà de 3 lignes : 3 badges et « + 5 lignes ».
- Sur la carte : tracé en tirets pour un tronçon dévié si la géométrie existe ; croix sur un arrêt non desservi. Sinon, rien d'inventé.
- Vide : « Aucune alerte sur vos lignes. »

### 4.13 Photos

Parcours : « Ajouter une photo » → appareil ou photothèque → contrôle → envoi → en attente.

- Écran de contrôle : aperçu, floutage automatique des visages et plaques (corrigeable au doigt), confirmation du véhicule. Texte : « Prenez la photo depuis le trottoir ou l'arrêt, jamais depuis la chaussée. »
- Avant l'envoi : métadonnées et position retirées, 1 600 px au plus.
- Compte requis : il faut pouvoir répondre d'une photo et la retirer.
- Modération avant publication. Statuts : `pending` « En vérification », `accepted` « Publiée », `rejected` « Non retenue : un visage reste visible ». Le motif est toujours donné, et une nouvelle photo est possible.
- **Publication décalée d'au moins 24 h**, avec le mois seulement : une photo datée à la minute situerait son auteur.
- Photo rattachée à l'identifiant public du véhicule s'il est stable dans le flux ; sinon, à la ligne. **À vérifier côté données.** Une photo publiée porte `⋯` : signaler, et supprimer si j'en suis l'auteur.

### 4.14 Compte et profil

- Accès par « Profil » dans Suivis, jamais au lancement. Le compte n'est proposé que pour une photo, une synchronisation ou les points.
- Écran d'accroche : ce qu'il apporte en trois lignes, « Se connecter avec Apple », « … avec Google », « Recevoir un lien par e-mail », et « Continuer sans compte » à taille égale.
- Pseudonyme proposé par défaut, sans nom réel. Aucun profil public.
- Réglages : thème (système), taille des repères de la carte, zoom par boutons, notifications, données et confidentialité.
- « Données et confidentialité » : ce qui est gardé, exporter, supprimer le compte (dans l'app, deux étapes). Les photos publiées sont supprimées ou anonymisées, au choix.

### 4.15 Le réseau en direct, données ouvertes

**But** : montrer le réseau qui respire, expliquer d'où vient l'information, la donner. Deux publics : curieux d'abord, développeurs ensuite.

```
┌──────────────────────────────────────┐
│ ‹  Le réseau en direct               │
│ 545                                  │
│ véhicules roulent, dont 71 % à       │
│ l'heure, à 14:32                     │
│ [ courbe du jour : véhicules/heure ] │
│ Retards par zone         voir tableau│
├──────────────────────────────────────┤
│ Comprendre                           │
│ 1 Le bus envoie sa position          │
│ 2 Le TEC la publie                   │
│ 3 Navibee la compare à l'horaire     │
│ 4 Votre carte se met à jour          │
├──────────────────────────────────────┤
│ Réutiliser les données               │
│ API publique · Téléchargements       │
│ Licence et sources                   │
└──────────────────────────────────────┘
```

- **Comprendre** est vivant : les quatre étapes suivent **un vrai bus en circulation**, avec l'heure du relevé, de la publication et de l'affichage. On voit le délai au lieu de le lire.
- **Statistiques** : véhicules, ponctualité, lignes actives, signalements confirmés. Toujours avec l'heure, la définition (« à l'heure : moins de 3 min de retard ») et le nombre de courses mesurées. Chaque graphique a un tableau équivalent. Une seule teinte (`ink.primary`), l'accent pour « maintenant ».
- **Pas de classement** des lignes ou des dépôts « les pires ».
- **API** : exemple de requête copiable, limites, documentation (ouverte dans le navigateur). **Téléchargements** : nom, période, format, taille, date, licence. Les données des voyageurs n'y figurent qu'agrégées, par ligne et par tranche horaire, avec un seuil minimal de contributeurs.
- Source et licence affichées : données TEC, statut « app indépendante, sans lien avec le TEC » tant que c'est le cas.

---

## 5. Marqueurs de véhicule

**Pas de regroupement en bulles chiffrées.** 545 points s'affichent sans peine, et « 37 » dans un rond ferait disparaître ce qu'on vient voir : des bus qui bougent. La densité se règle en trois formes.

| Zoom | Forme | Contenu | Retard |
|---|---|---|---|
| < 9,5 (Wallonie) | `dot` : rond de 7 pt, `sign.body`, cœur `route_color` 3 pt | Présence | `late` et plus : **losange** de 10 pt |
| 9,5 à 12 (agglomération) | `wedge` : flèche de 14 × 12 pt orientée, contour `sign.body`, cœur `route_color` | Direction | `late` : la flèche porte une **barre** à l'arrière |
| ≥ 13 (24 décembre 2026 ; ≥ 12 si sélectionné) | `picture` : dessin du bus, du tram ou du métro (48 × 40 pt), girouette dessous, flèche en orbite autour | Mode, ligne, direction | Étiquette `+6` et flèche barrée |
| 12 à 13 (ville) | `sign` : girouette 24 pt de haut, numéro `signS`, **nez** triangulaire de 7 pt sur le bord du cap | Ligne et direction | Étiquette `+6` accolée |
| Non réalisé | `signFull` : `sign` et destination dessous (18 caractères au plus) | Ligne, cap, terminus | Étiquette `+6` ; `▮▮▮` si complet confirmé |

```
 dot      wedge     sign        sign, retard     très en retard   avance
                   ┌────┐       ┌────┬────┐      ┌────┬────┐      ┌────┬────┐
  ●        ▲       │ 48 ▶       │ 48 ▶ +6 │      │ 48 ▶▓+14▓│      │ 48 ▶ ‹2 │
                   └────┘       └────┴────┘      └────┴────┘      └────┴────┘
  ◆        ▲
 retard    ▬                     fond clair       fond plein       fond clair

 sans écart connu          position ancienne          sélectionné
 ┌╌╌╌╌┐                    ┌────┐                     ╔════╗
 ╎ 48 ▶                    │ 48 │ contour, sans nez   ║ 48 ▶  halo accent 3 pt
 └╌╌╌╌┘                    └────┘                     ╚════╝  échelle 1,25
```

- **Étiquette** : fond `surface.raised`, texte `status.late` (`+6`) ou `status.early` (`‹2`), 13 pt. `veryLate` : fond `status.late`, texte `surface.raised`. Signe, chiffre et forme portent le sens ; la couleur le renforce.
- **Le numéro reste droit** ; seul le nez tourne, par pas de 45° autour du rectangle. Sans `bearing`, déduire le cap du déplacement ; à l'arrêt, garder le dernier.
- **Chevauchement** : la couche `wedge` contient toujours tous les véhicules. La couche `sign` se pose par-dessus avec détection de collision : si deux girouettes se gênent, la moins prioritaire reste une flèche. Priorité : sélection, ligne suivie, retard, reste. **Aucun bus ne disparaît.**
- **Déplacement** : `motion.bus`, le long du tracé (`shape`) si le point en est à moins de 40 m, sinon en ligne droite. Saut de plus de 800 m : fondu, pas de glissade.
- **Changement de forme** : fondu de 180 ms autour du seuil, sur 0,3 niveau de zoom.
- **Fréquence** : n'animer que les véhicules visibles. Sous le zoom 12, une mise à jour par seconde suffit à l'œil ; au-dessus, viser 20 à 30 images/s. Animation suspendue en arrière-plan, en économie d'énergie et quand la feuille est en `full`.
- **Arrêts** : dès le zoom 14, carré de 6 pt `ink.secondary` ; nom dès 15,5. Arrêt suivi : contour accent, dès 12.
- **Moi** : disque accent de 14 pt, bord blanc 3 pt, cercle de précision accent à 12 %.
- **Tram et métro** : même girouette avec un filet double sous le numéro ; le mot « tram » ou « métro » figure dans la fiche.

Implémentation MapLibre : `CircleLayer` pour `dot`, `SymbolLayer` pour le reste ; corps de girouette étirable (`icon-text-fit`) ; huit sprites de nez ; étiquettes en sprites étirables. Pas de `View` React par véhicule.

---

## 6. Contribution, jeu et apprentissage

### 6.1 Principes

1. On récompense ce qui a **aidé quelqu'un**, pas l'activité.
2. Rien ne pousse à se déplacer, à se presser ou à sortir son téléphone sur la chaussée.
3. Rien n'est public. Personne ne peut déduire où et quand quelqu'un voyage.
4. On peut tout ignorer : un réglage masque points et badges, sans rien perdre d'autre.

### 6.2 Points

| Action | Points | Condition |
|---|---|---|
| Signalement d'affluence confirmé | 5 | Concordant avec au moins une autre personne, même course, dans les 10 min |
| Avoir confirmé un signalement | 5 | Même règle : premier et second gagnent pareil |
| Photo acceptée | 15 | Première photo du véhicule |
| Photo de remplacement acceptée | 5 | La précédente a plus d'un an |
| Page du Carnet terminée | 3 | Une fois par page |

**Contre les faux signalements**

- « Complet » ne rapporte pas plus que « Des places assises ». Rien à gagner à exagérer.
- Un signalement non confirmé vaut 0, **sans pénalité ni reproche**.
- Quatre signalements récompensés par jour ; au-delà, ils restent utiles mais ne rapportent rien. L'app ne l'annonce pas comme un objectif.
- Confirmations entre deux mêmes comptes : au plus une fois par semaine. Délai minimal entre deux signalements sur des courses différentes, selon la distance.
- Fiabilité interne (`trustScore`), invisible, qui pèse dans l'agrégation. Contredit de façon répétée : poids nul, sans message accusateur ni sanction automatique du compte.
- Points crédités **le lendemain matin, en une fois** : pas de réflexe de machine à sous, pas d'heure de trajet dans l'historique.

**Exclus** : séries quotidiennes, classement de personnes, défis à durée limitée, points par kilomètre, par trajet ou par arrêt visité, récompenses en argent, notifications de relance.

### 6.3 Niveaux

| Niveau | Clé | Seuil | Effet |
|---|---|---|---|
| Passager | `passenger` | 0 | |
| Habitué | `regular` | 40 | Choix de l'icône de l'app |
| Repère | `landmark` | 150 | Peut proposer une correction de nom d'arrêt |
| Correspondant | `connector` | 400 | Avis consultatif sur les photos en attente |
| Vigie | `lookout` | 1 000 | Accès aux nouveautés en test |

Les niveaux ne se perdent pas. Aucun ne donne plus de poids visible à un signalement.

### 6.4 Badges

| Badge | Clé | Règle |
|---|---|---|
| Premier coup de main | `first_help` | 1 signalement confirmé |
| À deux, c'est sûr | `second_voice` | 10 confirmations de signalements d'autrui |
| Bonne nouvelle | `seats_left` | 10 signalements « places assises » confirmés |
| Portraitiste | `portraitist` | 5 photos acceptées |
| Album de famille | `family_album` | Photos acceptées sur 3 modèles de bus, si le modèle est connu |
| Lecteur de girouette | `sign_reader` | Page « Lire une girouette » terminée |
| Tour de Wallonie | `six_areas` | Une ligne découverte dans chacune des 6 zones |
| Bout de ligne | `terminus` | 10 lignes découvertes en entier |
| Bout du monde | `far_corner` | Une ligne qui passe la frontière découverte |
| Données en main | `open_hand` | Page « D'où viennent les données » terminée |

Forme : un badge est une girouette, titre en `sign.text`. Pas de médaille ni de confettis. Annonce : une ligne dans le profil, sans interrompre.

**Lignes découvertes** : une ligne est découverte quand on a parcouru sa **fiche du Carnet**, depuis son canapé si on veut. **Il n'est pas nécessaire de la prendre.** On peut cocher « Je l'ai prise », sans preuve ni point. La liste vit **sur l'appareil seulement** ; avec un compte, une copie chiffrée est possible sur demande. Les trois badges de découverte sont calculés sur l'appareil.

**Progrès collectif** : par ligne et par semaine, « Sur la ligne 48, 120 voyageurs renseignés par vos signalements », affiché à partir de 5 contributeurs différents. C'est le seul chiffre partagé.

### 6.5 Carnet du réseau (apprendre)

Fiches de moins d'une minute, dans le Profil et « Le réseau en direct ». Chacune part d'une donnée réelle du moment.

| Fiche | Ce qu'on comprend | Support |
|---|---|---|
| Lire une girouette | Numéro, terminus, nez, écart | Vrai bus proche |
| Pourquoi sept lignes 25 | Les numéros se répètent d'une zone à l'autre | Les sept tracés sur la carte |
| D'où viennent les données | Relevé, publication, délai | Le trajet d'un relevé |
| Pourquoi le bus « saute » | 15 s entre deux relevés, tunnels, pertes | Démonstration ralentie |
| Naissance d'un retard | Il grandit et se résorbe d'arrêt en arrêt | Une course d'hier, rejouée |
| Une journée du réseau | Pointe du matin, creux, dernier bus | Mode Passé à 60× |
| E comme Express | Longues distances, peu d'arrêts | Lignes E |
| Lire une ligne | Parcours, variantes, zone, terminus | Fiche par ligne (`line_page`) |

Moments dans l'usage, une fois chacun et toujours fermables : première position ancienne rencontrée, premier `+6` ouvert, première ligne au numéro partagé.

---

## 7. Accessibilité

Niveau visé : WCAG 2.1 AA, HIG et Material. **À tester avec VoiceOver et TalkBack réels** ; ce document fixe les règles, il ne remplace pas un audit.

**Texte agrandi**
- `allowFontScaling` partout, sans `maxFontSizeMultiplier` dans les feuilles et listes. Exceptions plafonnées à 1,3 : barre d'onglets et boutons de carte (libellé complet au lecteur d'écran).
- Au-delà de 1,5× : `DepartureRow` passe sur deux lignes (badge et minutes, puis destination) ; boutons côte à côte empilés ; `peek` mesure son contenu, sans dépasser 60 % de l'écran.
- Girouettes de carte : trois tailles (100, 130, 160 %) qui suivent le texte système. L'étiquette de retard suit.
- Un nom d'arrêt passe à la ligne ; il n'est jamais tronqué dans une fiche.

**Lecteur d'écran**

| Élément | Lecture |
|---|---|
| Départ | « Ligne 48, vers Sart-Tilman, dans 3 minutes, 6 minutes de retard. Bouton. » |
| Véhicule | « Bus ligne 48 vers Sart-Tilman, prochain arrêt Opéra dans 1 minute, position d'il y a 12 secondes. » |
| Badge | « Ligne 48 », jamais « quarante-huit image » |
| Affluence | « Affluence : debout, selon 1 voyageur, il y a 3 minutes. » |
| Curseur Passé | Réglable : « 17 heures 42, mardi 22 décembre ». Balayage : ± 5 minutes |
| Poignée de feuille | « Fiche, à moitié ouverte. Réglable. » |
| Carte | « Carte, 14 véhicules visibles. » Action : « Ouvrir la vue en liste » |

- Une ligne de liste est **un** élément, avec actions personnalisées (`accessibilityActions`) pour suivre et signaler.
- Les noms en capitales sont remis en casse normale **avant** lecture, sinon ils peuvent être épelés.
- Mises à jour : aucune annonce automatique à chaque relevé. Annoncer (`polite`) seulement : passage hors ligne, arrivée à moins de 1 min du véhicule suivi, envoi réussi ou échoué.
- À l'ouverture d'une fiche, le focus va au titre ; à la fermeture, il revient à l'élément d'origine.

**Mouvement réduit** : les véhicules changent de place par fondu à chaque relevé ; caméra instantanée ; feuille sans rebond ; lecture du Passé en pas de 1 min. Aucune information perdue.

**Couleur** : toute couleur de statut a un signe ou un mot (§ 4.0 et 5). Vérifier les captures en niveaux de gris.

**Gestes et durée** : chaque geste a un équivalent en bouton (§ 4.1). Aucune action ne dépend du temps avec un lecteur d'écran actif.

**Clavier (web, iPad)** : ordre recherche, feuille, boutons, carte. Focus : contour accent 3 pt, décalé de 2 pt. `Échap` ferme la fiche, `/` ouvre la recherche, flèches sur le curseur : ± 1 min.

---

## 8. Textes

Vouvoiement. Phrases courtes, présent, sans point d'exclamation. « Bus » dans l'usage courant, « véhicule » dès que tram et métro sont mêlés. Dire ce qu'on sait, d'où on le tient, et de quand cela date. Pluriels gérés par ICU.

```json
{
  "tabs.map": "Carte",
  "tabs.trip": "Trajet",
  "tabs.following": "Suivis",
  "map.counter": "{count, plural, one {# véhicule en direct} other {# véhicules en direct}}",
  "map.counter.loading": "Recherche des véhicules",
  "map.counter.none": "Aucun véhicule en circulation",
  "map.filter.late": "{count} véhicules en retard",
  "map.filter.clear": "Tout afficher",
  "map.nearMe": "Voir les bus autour de moi",
  "map.openList": "Ouvrir la vue en liste",
  "map.recenter": "Recentrer",
  "map.overlap": "{count} véhicules ici",
  "search.placeholder": "Ligne, arrêt ou adresse",
  "search.empty": "Rien pour « {query} ». Essayez le nom de la localité seul.",
  "delay.onTime": "à l'heure",
  "delay.late": "{min} min de retard",
  "delay.early": "{min} min d'avance",
  "delay.unknown": "horaire prévu",
  "delay.canceled": "supprimé",
  "freshness.seconds": "il y a {s} s",
  "freshness.stale": "Dernière position il y a {min} min",
  "vehicle.lost": "Ce bus n'envoie plus sa position depuis {time}. Les heures ci-dessous sont celles de l'horaire.",
  "vehicle.stopped": "à l'arrêt",
  "vehicle.ended": "Arrivé à {stop} à {time}",
  "vehicle.before": "Où était-il avant ?",
  "vehicle.report": "Signaler",
  "crowding.none": "Pas d'info sur l'affluence. Vous êtes à bord ?",
  "crowding.seats": "Des places assises",
  "crowding.standing": "Des places debout",
  "crowding.full": "Plus de place : bus complet",
  "crowding.source": "{count, plural, one {# voyageur} other {# voyageurs}}, il y a {min} min",
  "crowding.mixed": "Avis partagés",
  "report.title": "Dans ce bus {line}, il reste…",
  "report.privacy": "Votre position sert une fois, pour vérifier que vous êtes près du bus. Elle n'est pas conservée.",
  "report.sent": "Merci, c'est envoyé.",
  "report.tooFar": "Vous semblez loin de ce bus. Le signalement est réservé aux personnes à bord ou à l'arrêt.",
  "report.offline": "Pas de connexion. Un signalement envoyé plus tard serait faux, il n'est donc pas gardé.",
  "line.follow": "Suivre",
  "line.following": "Suivie",
  "line.none": "Aucun bus sur la ligne pour l'instant. Prochain départ à {time} de {stop}.",
  "stop.none": "Plus de départ aujourd'hui. Premier départ demain à {time}.",
  "stop.access.yes": "Quai accessible",
  "stop.access.no": "Quai non accessible en fauteuil",
  "stop.access.unknown": "Accessibilité non renseignée",
  "past.title": "Passé",
  "past.back": "Revenir au direct",
  "past.gap": "Pas de données entre {from} et {to}",
  "trip.from": "De",
  "trip.to": "À",
  "trip.leaveIn": "Départ dans {min} min",
  "trip.tightTransfer": "{min} min pour changer : c'est court",
  "trip.scope": "Itinéraires en bus, tram et métro du TEC. Les trains ne sont pas inclus.",
  "trip.none": "Pas de trajet TEC à cette heure. Premier possible à {time}.",
  "ticket.honest": "Navibee ne vend pas de titres. L'achat se fait chez le TEC, dans son app ou sur son site.",
  "ticket.openApp": "Ouvrir l'app TEC",
  "ticket.openSite": "Aller sur letec.be",
  "following.empty": "Suivez une ligne pour voir ici son état et être prévenu d'un retard.",
  "following.calm": "Rien à signaler",
  "notif.late.title": "Ligne {line} : {min} min de retard",
  "notif.late.body": "Passage à {stop} vers {time}, vers {headsign}.",
  "notif.canceled.title": "Ligne {line} : départ de {time} supprimé",
  "notif.canceled.body": "Départ suivant à {next}.",
  "notif.leave.title": "Partez dans {min} min",
  "notif.full.title": "Ligne {line} : bus signalé complet",
  "notif.full.body": "Selon {count} voyageurs. Bus suivant à {next}.",
  "alerts.empty": "Aucune alerte sur vos lignes.",
  "photo.safety": "Prenez la photo depuis le trottoir ou l'arrêt, jamais depuis la chaussée.",
  "photo.pending": "En vérification",
  "photo.accepted": "Publiée",
  "photo.rejected": "Non retenue : {reason}",
  "account.why": "Un compte sert à retrouver vos suivis sur un autre appareil, à ajouter des photos et à garder vos points.",
  "account.skip": "Continuer sans compte",
  "account.delete": "Supprimer mon compte",
  "status.offline": "Hors ligne. Données de {time}.",
  "status.feedStale": "Le TEC n'envoie plus de positions depuis {time}.",
  "error.generic": "Le chargement a échoué.",
  "error.retry": "Réessayer",
  "about.independent": "Navibee est une app indépendante, sans lien avec le TEC. Données : TEC.",
  "permission.location": "Navibee utilise votre position pour montrer les arrêts et les bus proches, et pour vérifier un signalement au moment où vous l'envoyez.",
  "permission.camera": "Navibee utilise l'appareil photo pour ajouter une photo de bus."
}
```

---

## 9. Ordre de construction

**Lot 1 : la carte utile, sans compte**
1. Tokens, polices, `LineSign`, `DelayText`, `FreshnessLabel`, `getSignColors`, `formatStopName`, avec tests.
2. Carte, quatre formes de marqueur, interpolation, fraîcheur, hors ligne.
3. Fiches véhicule, ligne (avec `LineDiagram`), arrêt ; recherche locale.
4. Vue en liste et accessibilité : dans ce lot, pas après.
5. Suivis sur l'appareil, alertes, « Titre de transport » (renvoi).

**Lot 2 : prévenir et participer**
6. Notifications avec jeton d'appareil.
7. Signalement d'affluence et agrégation. Sans points d'abord : il faut mesurer le taux de confirmation avant de récompenser.
8. Mode Passé (l'**enregistrement** des positions commence dès le lot 1 si le volet RGPD l'autorise).
9. Itinéraire porte à porte.
10. « Le réseau en direct » : compteur, « Comprendre », sources.

**Lot 3 : communauté et ouverture**
11. Compte, synchronisation, photos avec modération (prévoir qui modère, et le délai).
12. Points, niveaux, badges, Carnet.
13. API publique et téléchargements.
14. Suivi de trajet en direct, activité en direct iOS, widget « prochain départ ».

**Plus tard, sous condition** : vente intégrée (accord avec le TEC), affluence prévue (après plusieurs mois de signalements), néerlandais, allemand et anglais, trains.

**Critères de fin du lot 1**
- Un bus proche s'ouvre en un geste, et son retard se lit sans légende.
- Une personne qui ne voit pas la carte trouve son prochain bus par la vue en liste.
- Captures en gris, en sombre et en texte 200 % : aucune information perdue ni coupée.
- À l'arrêt, au soleil, le numéro d'un bus se lit au zoom 13.

**À trancher hors design** : nom ; durée d'historique (RGPD) ; stabilité de l'identifiant de véhicule ; seuils de distance et de confirmation, à régler sur de vraies données ; lettre du `route_id` comme zone ; liens d'achat du TEC (`letec.be` n'a pas pu être consulté automatiquement, la source est la fiche App Store).

## 10. Quatre transporteurs (24/12/2026)

Cette section prime sur les précédentes là où elles diffèrent. Portée : « Carte vivante des transports en Belgique : trains, métros, trams et bus. »

- **Transporteur.** Étiquette de texte : nom court sur la couleur du transporteur, contraste d'au moins 4,5:1, bord fin. Jamais de logo. Rien n'est écrit dans l'app : tout vient de `GET /v1/carriers`.
- **Filtre (4.1).** Bouton entonnoir dans la colonne. Pastilles de 48 pt, transporteurs puis moyens de transport ; coche et bord épais quand elles sont choisies. Sans choix, tout est affiché. La carte d'état indique le nombre de filtres et propose « Tout afficher ». Choix gardé sur l'appareil, distinct de celui du trajet.
- **Arrêt (4.6).** « Voie » pour un train, « Quai » sinon. Sous l'heure : « heure annoncée par X » ou « heure estimée par Navibee ».
- **Trajet (4.9).** Ligne de résumé : marche, étiquette quand le transporteur change, dessin, numéro. Plusieurs transporteurs : « Un titre de transport par transporteur ».
- **Titre (4.10).** Une section par transporteur, ceux du trajet d'abord, lien officiel, pas de prix sans relevé vérifié.
- **Position estimée (5).** « ~ » devant le numéro, forme creuse, cercle en pointillé de près, dessin à 75 % ; la girouette reste opaque. Jamais de vitesse ni « à l'arrêt ». Vue du pays : points de 1,3 à 2,4 pt selon le zoom, losange pour un retard.
- **Badge (6.4).** « Tour des réseaux » remplace « Tour de Wallonie ».
