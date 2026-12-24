# Performance : RAM, CPU, réseau, stockage

Relevés du 23/12/2026, 19 h 50 – 20 h 05 (soir de vacances scolaires, 517 à 548 bus en ligne).
**[M]** = mesuré sur les données réelles. **[E]** = estimé par calcul. **[D]** = documentation citée. **[A]** = avis technique non mesuré ici.

## Décisions

| Sujet | Choix | Chiffre clé |
|---|---|---|
| GTFS en RAM | patrons + profils horaires + tracés simplifiés | environ 14 Mo [E, à partir de comptages M] |
| Lecture JSON | `serde_json` avec structures empruntées | 9,9 ms et 5,7 Mo de tas pour 7,3 Mo [M] |
| Appels amont | `If-None-Match` + gzip | 304 et 0 octet si inchangé [M] |
| Diffusion | WebSocket binaire, 8 octets par bus, trames partagées | environ 6,5 Ko/min sur une ville en pointe [E] |
| Historique | fichiers de blocs en colonnes, delta + zstd | 4,6 octets/position [M], environ 12 Mo/jour [E] |
| Données utilisateur | SQLite en WAL | PostgreSQL dès qu'il faut plusieurs instances |
| Carte | MapLibre, une source GeoJSON, couches natives | build de développement obligatoire [D] |

## 1. GTFS compact

### Mesures [M]

| Élément | Résultat |
|---|---|
| `stop_times` / courses | 5 636 979 / 180 152 |
| Suites d'arrêts distinctes | **5 690** (5 724 avec ligne, sens et règles de montée/descente) |
| Profils horaires relatifs distincts | **14 567** (14 892 couples patron + profil) |
| Arrêts cumulés dans les patrons / profils | 177 982 / 506 200 |
| Décalage maximal dans une course | 8 520 s, donc `u16` en secondes suffit |
| Passages avec arrivée ≠ départ | 12 165 (0,2 %) : à stocker comme exceptions |
| Tracés | 6 061, dont 5 819 géométries distinctes |
| Points après Douglas-Peucker à 5 m | **798 260 sur 5 303 982 (15,1 %)** |
| Points à 10 m | 549 183 (10,4 %) |
| Tracés à 5 m, deltas varint en 1e-5 degré | **2,37 Mo** (0,69 Mo avec zstd) |

### Taille estimée [E]

| Bloc | Mo |
|---|---|
| Patrons (arrêts `u32`, règles, en-têtes) | 1,0 |
| Profils (`u16`) | 1,1 |
| Courses : 24 octets chacune + index | 5,0 |
| Arrêts : 24 octets + noms et identifiants | 2,8 |
| Index arrêt vers patrons | 1,4 |
| Tracés + index | 2,4 |
| **Total** | **environ 14** |

À titre de comparaison, `stop_times` seul à 16 octets par ligne prend 90 Mo. Le total exclut l'allocateur, les tables de hachage et le graphe d'itinéraire.

### Pièges vérifiés [M]

- **Les lignes d'une course ne sont pas contiguës** dans `stop_times.txt` : 158 592 blocs supplémentaires. Regrouper par `trip_id`, puis trier par `stop_sequence` (277 courses sont dans le désordre).
- Le nombre au début de `trip_id` **n'est pas unique** : 106 008 valeurs pour 180 152 courses. La clé compacte est (`u32` numéro, `u16` suffixe), avec 290 suffixes.
- L'ordre des colonnes CSV est inhabituel : lire par nom d'en-tête.

### Recommandation

Tableaux plats (`Box<[T]>`) avec décalages, pas de `Vec<Vec<_>>` ni de `String` par objet. Garder 5 m : passer à 10 m ne gagne que 0,6 Mo.

**Mise à jour sans doubler la mémoire** : un processus séparé et court lit les CSV en flux et écrit un fichier binaire versionné. Le serveur le charge, puis échange un `ArcSwap`. Le pic (environ 90 Mo de lignes à trier [E]) disparaît avec le processus, et le serveur ne porte deux versions (2 × 14 Mo) que brièvement. Contrôler le nombre de lignes, d'arrêts et de courses avant l'échange, et garder la version précédente.

## 2. Lecture des flux temps réel

Banc Rust, arm64, Docker limité à 3 cœurs, 20 passages, trip-update de 7 304 089 octets, 2 041 courses et 54 647 passages [M] :

| Méthode | Médiane | Tas supplémentaire | Allocations |
|---|---|---|---|
| `serde_json::Value` | 41,7 ms | 87,8 Mo | 591 874 |
| **`serde_json`, structures empruntées** | **9,9 ms** | **5,7 Mo** | 9 172 |
| `simd-json`, structures empruntées | 12,4 ms | 109,7 Mo | 3 699 |

La ligne `simd-json` inclut la copie de l'entrée, car il modifie son tampon. Il n'apporte rien ici. À 9,9 ms toutes les 15 s, le coût est inférieur à 0,1 % d'un cœur. Un analyseur en flux est inutile. Résultat à confirmer sur x86-64.

- **Requêtes conditionnelles** : vehicle-position et trip-update ont répondu 304 avec 0 octet [M]. Garder l'`ETag` par flux.
- **gzip obligatoire** : trip-update passe de 7,3 Mo à 838 Ko, vehicle-position de 316 à environ 34 Ko [M]. Sans 304, trip-update représente environ 4,8 Go/jour [E].
- Réutiliser le tampon de réception, plafonner la taille décompressée (32 Mo), convertir tout de suite en identifiants `u32`, puis libérer.
- Ne garder que les retards : 54 647 × 4 octets, soit environ 0,2 Mo [E].
- Cadence : positions et retards à 15 s, alertes à 60 s. Un seul collecteur, avec attente croissante en cas d'erreur.
- `timestamp` arrive sous la forme `{low, high, unsigned}` et non comme un nombre [M].

## 3. Diffusion en direct

| | WebSocket | SSE | Interrogation |
|---|---|---|---|
| Binaire | oui | non (texte) | oui |
| Changer de zone | même connexion | nouvelle requête | à chaque requête |
| Cache CDN | non | non | **oui** |

**Choix : WebSocket**, avec en secours un instantané HTTP binaire (`ETag`, `max-age=10`). Le secours sert aussi aux réseaux qui bloquent WebSocket et au mode économie.

**Format [A]** : 8 octets par bus, soit emplacement `u16`, x `u16`, y `u16`, cap `u8`, vitesse `u8`. Les positions sont **relatives à la cellule de carte (z10)**, pas à la position précédente : précision d'environ 0,4 m, même taille qu'un delta, et une trame perdue ne crée aucune dérive. N'envoyer que les bus modifiés, plus les départs de cellule. Identité, ligne et course partent une seule fois, à l'entrée dans la zone.

**Diffusion** : chaque cellule est encodée une fois par cycle dans un `Bytes`, partagé entre tous les abonnés. `Message::Binary` d'axum prend directement un `Bytes` [D]. Canal `broadcast` court : un client lent reçoit `Lagged` sans être déconnecté [D] ; lui renvoyer un instantané. Au dézoom, utiliser un canal unique « tout le réseau ».

### Volume par client

Trames de 8 octets calculées sur 29 instantanés réels [M], quatre trames par minute. Pointe extrapolée à 1 620 bus, soit × 3,13 [E]. Hors TLS/TCP : ajouter environ 0,3 Ko/min.

| Zone | Bus vus | Trame [M] | Ko/min le soir | Ko/min en pointe [E] |
|---|---|---|---|---|
| Tout le réseau | 517 | 3 104 o | 12,4 | 39 |
| Liège, 10 × 10 km | 99 | 516 o | 2,1 | **6,5** |
| Charleroi | 50 | 303 o | 1,2 | 3,8 |
| Namur | 35 | 185 o | 0,7 | 2,3 |
| Zone rurale | 3 | 10 o | < 0,1 | 0,1 |
| *JSON d'origine en gzip* | 545 | 34 212 o | 137 | 430 |

Les cellules z10 (environ 25 km) débordent de l'écran : compter jusqu'à 2 à 4 fois la ligne « ville ». Instantané complet à 22 octets par bus : 12,0 Ko, 6,2 Ko avec zstd [M].

- **Pas de `permessage-deflate`** : zstd ne gagne que 17 % sur la trame complète [M] et la compression coûte de la mémoire par connexion.
- 10 000 clients sur Liège en pointe : environ 9 Mbit/s [E]. Étaler l'envoi sur 1 à 2 s.
- **Piège mémoire** : les tampons de lecture et d'écriture valent 128 Kio par défaut, et celui de lecture est alloué d'emblée [D], soit 1,3 Go pour 10 000 clients. Régler `read_buffer_size(4096)`, `write_buffer_size(0)`, et plafonner les messages entrants à 4 Ko.

## 4. Historique

### Mesures [M]

29 instantanés sur 445 s, 600 véhicules, 14 260 positions distinctes. Les deux échantillons fournis ne suffisaient pas pour juger des deltas, j'ai donc relevé cette série.

| Format | Octets/position |
|---|---|
| **Colonnes delta + zstd 19, en-têtes compris** | **4,6** |
| Même format, zstd 3 | 4,8 |
| JSON complet, zstd 19 | 20,5 |
| SQLite, une ligne par position | 29,3 |
| PostgreSQL, une ligne par position | environ 80 [E] |

PostgreSQL ajoute 23 octets d'en-tête et 4 octets de pointeur par ligne [D], avant données et index. TimescaleDB compresse aussi en colonnes, mais ajoute un serveur ; non mesuré.

### Volume [E]

Heures de véhicule tirées des horaires : 12 985 h un mercredi scolaire, 9 823 h/jour en moyenne du 22/12 au 05/03 ; pointe de 1 620 courses simultanées à 7 h 40 [M]. Hypothèses : 240 relevés/h, 95 % de positions distinctes [M], 15 % de marge pour les battements.

| Format | Mo/jour | Go/an |
|---|---|---|
| **Blocs compressés** | **11,7** (15,5 un jour scolaire) | **4,3** |
| JSON zstd | 53 | 19 |
| SQLite | 75 | 28 |
| PostgreSQL | 206 | 75 |

La mesure porte sur 7 min un soir calme. Prévoir **10 Go/an** et refaire le calcul après une semaine complète.

### Recommandation

- Un bloc par 15 min : en-tête, table des véhicules et courses, puis colonnes (temps, longitude, latitude, cap, vitesse, arrêt), chacune en delta varint et compressée. Un fichier par jour avec index en fin de fichier.
- Bloc en cours en mémoire, avec journal ajouté toutes les 15 s pour survivre à un arrêt. zstd 3 en direct ; le niveau 19 ne gagne que 4 %.
- Retour dans le passé : envoyer le bloc au téléphone, qui le décompresse et l'anime. Blocs immuables, donc cache CDN illimité. Un bloc de pointe pèse environ 0,45 Mo [E] : le découper par zone.
- **Rétention** : 15 s pendant 90 jours (environ 1,1 Go), puis 60 s pendant 2 ans (environ 1,1 Go/an), puis seulement des agrégats par ligne, arrêt et heure. Un historique de véhicule peut révéler le travail d'un conducteur : durée à valider côté RGPD.

## 5. Données utilisateur et photos

**SQLite en WAL** pour comptes, favoris, signalements et points. La charge est faible, avec peu d'écritures concurrentes, et la base ne demande aucun serveur. SQLite recommande ce choix sous le téraoctet avec peu d'écrivains, et un moteur client/serveur si plusieurs machines ou de nombreux écrivains accèdent à la base [D].

- Une connexion d'écriture, 4 en lecture, `synchronous=NORMAL`, `busy_timeout`, écritures groupées.
- Base personnelle séparée de l'historique, sauvegarde continue.
- **Passer à PostgreSQL** dès la deuxième instance d'API ou si la haute disponibilité est exigée, ce qui est probable pour une application officielle. Isoler l'accès aux données derrière une interface dès le départ.

**Photos** [A sauf mention] :

- Téléphone : réduire à 1 600 px et exporter en WebP avec `expo-image-manipulator` (JPEG, PNG et WebP pris en charge [D]).
- Serveur : refuser au-delà de 5 Mo ou 16 mégapixels (64 Mo décodés), 2 traitements simultanés au maximum. **Toujours réencoder**, ce qui retire aussi l'EXIF et la position GPS ; le vérifier par un test.
- Garder 1 280 px (environ 200 Ko) et 320 px (environ 20 Ko), pas l'original. 100 000 photos : environ 22 Go [E].
- **WebP plutôt qu'AVIF** : l'encodage AVIF coûte beaucoup plus de CPU. L'encodeur WebP de la crate `image` est sans perte uniquement [D] : utiliser une liaison `libwebp`.
- Fichiers nommés par empreinte, sur disque ou stockage objet, jamais en base.

## 6. Réglages Rust

```toml
[profile.release]
lto = "fat"
codegen-units = 1
strip = true
# Keep the default panic = "unwind": a panic in one request must not stop the server.
```

- **Tokio** : par défaut, un fil par cœur et jusqu'à 512 fils bloquants [D]. Fixer 2 à 4 fils de travail et 8 bloquants, puis mesurer. Lecture JSON, zstd et images dans `spawn_blocking`.
- **Allocateur** : `tikv-jemallocator`, pour limiter la fragmentation d'un processus long [A]. Le gain n'est pas mesuré : comparer le RSS sur 24 h avec glibc, et garder glibc s'il est équivalent.
- **axum 0.8** avec `tower-http` : délai maximal, taille de corps, limite de concurrence, compression pour le JSON seulement (pas pour WebSocket, WebP ou blocs zstd).
- **Image** : construction dans `rust:1-bookworm`, exécution dans `gcr.io/distroless/cc-debian13`, sans root. La variante `static` fait environ 2 Mio [D], mais impose musl, dont l'allocateur est plus lent [A].
- **Budget cible [E]** : 80 à 120 Mo de RSS à vide, plus 10 à 20 Ko par client WebSocket. À vérifier par un test de charge à 10 000 connexions.

## 7. Application mobile

### Compatibilité

- MapLibre React Native **11.5.2** (01/12/2026) : Expo ≥ 54, React Native ≥ 0.80, nouvelle architecture seulement [D].
- **Expo Go ne fonctionne pas** : il faut un build de développement et le plugin de configuration [D].
- Expo actuel : **SDK 58** (58.1.5, React Native 0.88). La plage déclarée l'accepte, mais le paquet est développé avec Expo 56.0.8 et React Native 0.85.3 [D]. Aucune confirmation officielle trouvée pour le SDK 58 : **tester un build iOS et Android dès le premier jour**, avec repli sur le SDK 56.
- Ticket ouvert [#1738](https://github.com/maplibre/maplibre-react-native/issues/1738) : une exception lors d'une mise à jour de `GeoJSONSource` ferme l'app sur iOS. Valider les données avant l'envoi.

### Affichage des bus

**Une `GeoJSONSource` et des couches natives**, pas une vue par bus. La documentation conseille les couches de symboles pour les performances [D]. Réserver `Marker` au bus sélectionné.

La bibliothèque convertit `data` avec `JSON.stringify` à chaque changement [D]. Coût dans Node [M] (V8 sur Mac ; Hermes sur téléphone sera plus lent, non mesuré) :

| Bus | Taille par image | Temps | Débit à 60 i/s |
|---|---|---|---|
| 100 | 11,7 Ko | 0,02 ms | 0,7 Mo/s |
| 500 | 59 Ko | 0,08 ms | 3,5 Mo/s |
| 1 600 | 190 Ko | 0,24 ms | **11,4 Mo/s**, à relire côté natif |

Animer 1 600 bus à 60 i/s serait du gaspillage. Un bus à 50 km/h parcourt en effet peu de pixels [E] :

| Zoom | Pixels/s | Mise à jour conseillée |
|---|---|---|
| 11 | 0,6 | 1 par s |
| 13 | 2,3 | 4 par s |
| 15 | 9 | 10 par s |
| 17 | 36 | 30 par s, peu de bus visibles |

Le déplacement et le zoom de la carte restent à la fréquence de l'écran, car le rendu est natif. Seul le bus suivi est animé à 60 i/s.

- Positions dans des tableaux typés **hors de l'état React**. Une boucle unique met à jour la source par `getAnimatableRef()`, prévu pour Reanimated [D]. Aucun `setState` par image. Prototype à valider.
- Faire glisser le bus **le long du tracé** vers la nouvelle position en 15 s. Au-delà de 60 s sans nouvelle, le figer et le griser. Afficher l'âge de la donnée.
- N'animer que les bus visibles ; icônes dans un atlas, rotation par expression ; regrouper sous z10.

### Batterie, données, listes

- Fermer le WebSocket dès l'arrière-plan et passer par les notifications push. La radio reste active après chaque transfert : en 3G typique, trois petits transferts par minute suffisent à la garder éveillée [D]. Regrouper donc tout dans la trame de 15 s.
- Mode économie : une mise à jour par 60 s, sans animation. L'activer si le système est en économie d'énergie.
- GPS en précision moyenne, seulement si la carte est visible.
- Fond de carte : PMTiles, un seul fichier lu par requêtes partielles, pris en charge par MapLibre Native (Android 11.8, iOS 6.10). Limite : **ni cache ni téléchargement hors ligne** [D]. Pour économiser les données, servir plutôt des tuiles classiques avec cache long.
- Arrêts et tracés : chargés par zone, mis en cache par version GTFS.
- Listes : FlashList 2 (conçue pour la nouvelle architecture [D]), hauteurs stables, lignes mémorisées, vignettes de 320 px.

## À mesurer ensuite

1. RSS réel du serveur avec le GTFS chargé.
2. 10 000 clients WebSocket : mémoire, CPU, latence de diffusion.
3. Une semaine d'historique.
4. Android d'entrée de gamme : images/s et batterie sur 30 min.
5. Build Expo SDK 58 + MapLibre 11.5.2.

## Sources

- MapLibre React Native : [prérequis](https://maplibre.org/maplibre-react-native/docs/setup/getting-started/), [Expo](https://maplibre.org/maplibre-react-native/docs/setup/expo/), [GeoJSONSource](https://maplibre.org/maplibre-react-native/docs/components/sources/geo-json-source), [code source](https://cdn.jsdelivr.net/npm/@maplibre/maplibre-react-native@11.5.2/src/components/sources/geojson-source/GeoJSONSource.tsx), [Marker](https://maplibre.org/maplibre-react-native/docs/components/annotations/marker/), [versions](https://github.com/maplibre/maplibre-react-native/releases), [paquet npm](https://registry.npmjs.org/@maplibre/maplibre-react-native/latest)
- Expo : [SDK 58](https://expo.dev/changelog/sdk-58), [builds de développement](https://docs.expo.dev/develop/development-builds/introduction/), [ImageManipulator](https://docs.expo.dev/versions/latest/sdk/imagemanipulator/)
- PMTiles : [format](https://docs.protomaps.com/pmtiles/), [MapLibre Android](https://maplibre.org/maplibre-native/android/examples/data/PMTiles/), [annonce iOS/Android](https://maplibre.org/news/2025-02-03-maplibre-newsletter-january-2025/)
- Rust : [axum Message](https://docs.rs/axum/latest/axum/extract/ws/enum.Message.html), [WebSocketUpgrade](https://docs.rs/axum/latest/axum/extract/ws/struct.WebSocketUpgrade.html), [WebSocketConfig](https://docs.rs/tungstenite/latest/tungstenite/protocol/struct.WebSocketConfig.html), [broadcast](https://docs.rs/tokio/latest/tokio/sync/broadcast/index.html), [runtime Tokio](https://docs.rs/tokio/latest/tokio/runtime/struct.Builder.html), [profils Cargo](https://doc.rust-lang.org/cargo/reference/profiles.html), [simd-json](https://github.com/simd-lite/simd-json/blob/main/README.md), [jemallocator](https://docs.rs/tikv-jemallocator/latest/tikv_jemallocator/), [WebPEncoder](https://docs.rs/image/latest/image/codecs/webp/struct.WebPEncoder.html), [distroless](https://github.com/GoogleContainerTools/distroless/blob/main/README.md)
- Bases : [quand utiliser SQLite](https://www.sqlite.org/whentouse.html), [pages PostgreSQL](https://www.postgresql.org/docs/current/storage-page-layout.html)
- Mobile : [radio et batterie Android](https://developer.android.com/develop/connectivity/network-ops/network-access-optimization), [FlashList](https://shopify.github.io/flash-list/docs/)
