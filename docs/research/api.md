# Sources de données : carte temps réel des bus en Wallonie

Relevés du 23 décembre 2026, vers 19 h 50 – 20 h (période de vacances scolaires). Trois niveaux de preuve :

- **[Source]** : écrit par la source citée.
- **[Mesuré]** : constaté sur nos échantillons ou par quelques requêtes `curl`. Un seul créneau horaire a été observé.
- **[Déduit]** : notre interprétation, à valider.

## 0. À retenir

1. **L'accès anonyme est réservé aux essais : 100 requêtes/jour et 10/minute.** La production exige une clé gratuite (12 000/jour, 500/minute).
2. **Le flux trip-update décrit surtout le passé.** Il ne donne presque aucune prédiction pour les arrêts à venir : le backend doit calculer lui-même les heures d'arrivée.
3. **`vehicle.id` n'identifie pas un bus.** Il change à chaque course.
4. `HEAD` renvoie 404 sur les flux temps réel ; `GET` avec `If-None-Match` renvoie bien 304.
5. La vitesse est en **km/h** (la spécification GTFS-RT prévoit des m/s).
6. Aucune API publique de vente de tickets trouvée : renvoyer vers l'app officielle.

## 1. Exploitant, accès, licence

| Sujet | Constat | Preuve |
|---|---|---|
| Exploitant | Belgian Mobility Company (BMC), opérateur technique du portail `data.belgianmobility.io`. Chaque opérateur (LETEC, De Lijn, STIB-MIVB, NMBS-SNCB) reste concédant de ses données | [Source] [conditions][terms], art. 3 |
| Licence | CC BY 4.0, usage commercial compris | [Source] art. 3 |
| Attribution minimale | « Source: [PTO Name] – Open Data – [Date of dataset update] » | [Source] art. 4 |
| Données modifiées | Mention supplémentaire recommandée : données publiées par l'opérateur, modifiées par l'utilisateur | [Source] art. 4 |
| Garantie | Aucune sur l'exactitude ou la disponibilité ; pas de SLA hors niveau Gold | [Source] art. 5 et 6 |
| Droit | Belge, tribunaux de Bruxelles | [Source] art. 10 |

Conditions datées de décembre 2025, en vigueur le 1er janvier 2026.

| Niveau | Inscription | Quota indicatif |
|---|---|---|
| Anonyme | non | 100/jour, 10/minute |
| Standard | oui, gratuite | 12 000/jour, 500/minute |
| Gold | contrat de service | sur demande, éventuellement payant |

- Un dépassement peut renvoyer HTTP 429. [Source] Nous n'en avons pas reçu et n'avons vu aucun en-tête de quota. [Mesuré]
- Le [catalogue][data] précise que l'accès anonyme sert à explorer les flux SIRI et qu'il faut une clé pour les interroger en production. [Source]
- Avec clé : hôte `https://api.belgianmobility.io/api/...`, en-tête **`bmc-partner-key`** (et non `Ocp-Apim-Subscription-Key`). [Source] [FAQ][faq]. Non testé.
- La clé est personnelle et non transmissible : elle reste côté serveur, en variable d'environnement, jamais dans l'app ni dans le dépôt.
- **L'app mobile ne doit jamais appeler BMC directement.** Le backend interroge une fois et redistribue. [Déduit]
- La FAQ demande aussi de créditer « Belgian Mobility Company » avec un lien si possible. Texte proposé : « Source : LETEC – Open Data – 23/12/2026, via Belgian Mobility Company. Données modifiées. » La date doit suivre le jeu chargé. [Déduit]
- La licence des données ne donne pas de droit sur le logo ou la marque LETEC. [Déduit]

Suivi : [problèmes connus][issues], [état du service][status]. Contact : `opendata@belgianmobilitycompany.be` ; côté LETEC, `donnees@letec.be` ([transportdata.be][nap]).

## 2. Flux, cache et fréquence

Base : `https://api-management-discovery-production.azure-api.net/api` [Mesuré]

| Flux TEC | Brut | Gzip | Format |
|---|---|---|---|
| `gtfs/feed/tec/static` | – | 85,7 Mo (zip) | zip |
| `gtfs/feed/tec/rt/trip-update` | 7,3 Mo | 850–875 Ko | JSON |
| `gtfs/feed/tec/rt/vehicle-position` | 318 Ko | 44 Ko | JSON ; 102 Ko en protobuf non compressé |
| `gtfs/feed/tec/rt/alert` | 2,3 Mo | 185 Ko | JSON |
| `siri/feed/tec/estimated-timetable` | 8,6 Mo | 624 Ko | XML, JSON avec `?format=json` |

`?format=protobuf` est documenté et fonctionne sur vehicle-position. **À préférer** : pas d'analyse JSON coûteuse et pas d'objets `{low,high}`.

### Requêtes conditionnelles [Mesuré]

| Test | Résultat |
|---|---|
| `If-None-Match` (static, 3 flux GTFS-RT, SIRI ET) | 304, corps vide |
| `If-Modified-Since` (mêmes flux) | 304, corps vide |
| `HEAD` sur trip-update et vehicle-position | **404** |
| `HEAD` sur static | 200 |

- `Last-Modified` est au format ISO 8601 sur les flux temps réel, donc non conforme à HTTP. Une bibliothèque stricte échouera : **utiliser l'ETag**, renvoyé tel quel.
- L'ETag diffère entre les réponses gzip et non compressées : garder toujours le même `Accept-Encoding`.
- Nous ne savons pas si un 304 est décompté du quota : supposer que oui.

### Intervalles proposés (avec clé Standard)

| Flux | Rafraîchissement | Intervalle | Requêtes/jour |
|---|---|---|---|
| vehicle-position | 30 s annoncé, environ 15 s mesuré | 15 s | 5 760 |
| trip-update | 30 s annoncé | 30 s | 2 880 |
| alert | temps réel annoncé | 120 s | 720 |
| static | quotidien | 1 h (`HEAD` puis `GET` si changé) | 24 |
| **Total** | | | **≈ 9 400 sur 12 000** |

- Passer vehicle-position à 60 s entre 1 h 30 et 4 h laisse plus de marge.
- Une seule instance doit interroger l'API. Le développement doit rejouer des échantillons locaux ou utiliser une autre clé.
- Prévoir un délai aléatoire et un recul exponentiel sur 429 et 5xx.
- **En anonyme, aucune carte temps réel continue n'est possible** : 100 requêtes à 15 s durent 25 minutes.

SIRI n'est pas nécessaire : BMC le génère à partir du GTFS-RT ([FAQ][faq]).

## 3. Autres opérateurs

Identifiants exacts : `stibmivb`, `nmbssncb`, `delijn`. `stib`, `sncb` et `nmbs` renvoient 404. [Mesuré]

| Opérateur | GTFS statique | Trip-update | Positions | Alertes |
|---|---|---|---|---|
| De Lijn | 200, 141 Mo | 200, 5,5 Mo | absent du catalogue | catalogue |
| SNCB | 200, 7,6 Mo | 200, 108 Ko | absent du catalogue | catalogue |
| STIB | 200, 17 Mo | pas de GTFS-RT [Source] | JSON propre | JSON propre |

- STIB : `datasets/stibmivb/rt/{VehiclePositions,WaitingTimes,TravellersInformation}`. Chaque réponse est un tableau `results` dont les cellules contiennent du JSON écrit comme texte. [Mesuré]
- Le format varie : chez De Lijn, même `time` est un objet `{low,high,unsigned}`. Le protobuf évite cet écart.
- Les identifiants sont préfixés par opérateur (`gs:tec:`, `gs:nmbssncb:`) : fusion sans collision, mais les correspondances entre opérateurs sont à calculer par distance.

### Mesures sur l'enregistrement du 24 décembre 2026, vers 10 h [Mesuré]

| | TEC | STIB | De Lijn | SNCB |
|---|---|---|---|---|
| Arrêts (gares comprises) | 46 531 | 2 745 | 52 414 | 2 833 |
| Lignes | 847 | 87 | 2 063 | 928 |
| Courses | 180 152 | 91 147 | 275 007 | 48 460 |
| Courses du flux retrouvées dans l'horaire | 2 117 sur 2 117 | sans objet | 2 623 sur 2 623 | 427 sur 427 |
| Véhicules placés sur la carte | 743 mesurés | 582 sur 583, mesurés | environ 1 050, estimés | environ 250, estimés |

- **STIB, positions** : « `distanceFromPoint` mètres après l'arrêt `pointId`, vers `directionId` », sans véhicule ni course. `lineid` est le numéro de la ligne (`route_short_name`), pas `route_id` : le métro 2 a `route_id` 4. `pointId` se retrouve dans `stops.txt` sans les zéros de tête ni la lettre finale ; `directionId` n'y est que pour 506 véhicules sur 583, donc le sens vient aussi des arrêts de la ligne. Sur douze relevés espacés d'environ 20 s : 99,7 % des véhicules placés, 98,6 % suivis d'un relevé au suivant.
- **STIB, temps d'attente** : `expectedArrivalTime` en ISO 8601. Le message « Temps théorique » signale un horaire et non une mesure ; « Ne pas embarquer », un véhicule sans voyageurs.
- **STIB, identifiants de course** : nombres de 18 chiffres, au-delà de 32 bits. Noms d'arrêts en capitales.
- **De Lijn** : `stop_times.txt` pèse 1,32 Go décompressé (7,96 millions de lignes). Les identifiants de course font environ 120 octets : nous gardons 64 bits de leur SHA-256, et la construction échoue en cas de collision (aucune). La plupart des arrêts du flux portent `NO_DATA`.
- **SNCB** : pas de tracé (`shapes`). Le quai est la fin de l'identifiant d'arrêt (`8841004_2`) ; un identifiant différent de celui de l'horaire annonce un changement de quai. Une alerte sans période est toujours en vigueur.
- **SNCB, `transfers.txt`** : environ 640 temps minimaux dans une même gare (300 s le plus souvent), utilisés ; environ 250 entre deux gares différentes, non utilisés (nous comptons la marche par la distance) ; le type 5 (rester assis) est ignoré.

## 4. Pièges du GTFS TEC

### 4.1 Statique [Mesuré]

| Élément | Valeur |
|---|---|
| Courses / passages | 180 152 / 5 636 979 |
| Lignes | 847 : 843 bus, 3 métros (M2, M3, M4), 1 tram (T1) |
| Arrêts | 30 882 points d'arrêt + 15 649 stations parentes |
| Tracés | 6 061, soit 5 303 982 points |
| Séquences d'arrêts distinctes | 5 690 |
| Courses actives | 16 664 (me. 23/12), 6 308 (25/12), 20 828 (ma. 12/01) |

- **Colonnes dans un ordre non standard** : lire par nom, jamais par position.
- **Espace initial dans `feed_info.txt`** (`" 20270305"`) : nettoyer avant de convertir.
- **Heures après minuit** : 15 128 passages, 783 courses, maximum `25:34:20`. Stocker en secondes. Selon la spécification GTFS, l'origine est « midi moins 12 h » en Europe/Brussels, ce qui compte lors des changements d'heure. Entre 0 h et 2 h, chercher aussi dans les services de la veille.
- **`shape_dist_traveled` est totalement vide** (et non clairsemé), dans `stop_times` comme dans `shapes`. Projeter chaque arrêt sur le tracé à l'import, en imposant une progression croissante pour gérer les boucles.
- **Lignes non triées** : dans `stop_times`, les passages d'une même course sont dispersés ; dans `shapes`, les points sont en désordre. Trier par `(trip_id, stop_sequence)` et `(shape_id, shape_pt_sequence)`.
- **`stop_sequence`** : ne pas supposer que les valeurs se suivent.
- **Calendriers** : 315 services dans `calendar`, périodes souvent courtes. `calendar_dates` contient 1 031 suppressions (type 2) et 14 ajouts (type 1). Appliquer période + jour, puis exceptions. Aucun service n'existe seulement dans `calendar_dates`.
- **Validité** : `feed_end_date` = 05/03/2027, mais `calendar` va jusqu'au 22/03/2027. Se fier à la première date.
- **`trip_id` et suffixe numérique de `route_id`** semblent liés à la version des horaires. [Déduit] Pour les favoris et l'historique, garder aussi le code court, le nom de la ligne et la date d'exploitation.
- **Numéro de ligne non unique** : 536 numéros pour 847 lignes ; « 25 » désigne 7 lignes. Afficher aussi le nom long.
- **Couleur identique pour toutes les lignes** (`FFCD00`) : elle ne permet pas de les distinguer.
- **Arrêts en double apparent** : 13 553 noms portés par plusieurs points d'arrêt, en général un par sens. C'est normal : regrouper par `parent_station`, toujours renseigné, jamais par nom seul.
- **`stop_code` est vide** : pas de code court à saisir.
- **Accessibilité** : `wheelchair_boarding` vaut 2 (non accessible) pour 26 730 arrêts et 1 pour 3 778. En revanche, `wheelchair_accessible` vaut 1 sur toutes les courses, donc peu informatif.
- Montée ou descente interdite sur environ 220 000 passages (`pickup_type` / `drop_off_type` = 1) : à respecter dans l'itinéraire.
- `transfers.txt` et les fichiers de tarifs sont absents.

### 4.2 `scheduleRelationship` dans trip-update

Le même nombre a un sens différent selon le niveau ([référence GTFS-RT][gtfsrt]).

| Niveau | Valeur | Sens | Échantillon |
|---|---|---|---|
| Course | 0 | SCHEDULED | 1 648 |
| Course | 3 | **CANCELED** | 393 |
| Arrêt | 0 | SCHEDULED, avec heure et retard | 32 001 |
| Arrêt | 1 | **SKIPPED**, arrêt non desservi | 1 583 |
| Arrêt | 2 | **NO_DATA**, pas de temps réel | 21 063 |
| Arrêt | 3 | UNSCHEDULED selon la norme | jamais vu |

### 4.3 Contenu réel de trip-update [Mesuré]

- **Seules 292 des 32 001 heures données étaient dans le futur.** Les arrêts suivants sont presque toujours en `NO_DATA`. SIRI n'aide pas : 164 arrivées futures sur 9 726.
- Parmi les 545 bus positionnés, environ 155 n'avaient aucun arrêt avec heure.
- Calcul conseillé [Déduit] :
  1. prendre le dernier retard connu de la course ;
  2. sinon, comparer la position projetée sur le tracé à l'horaire ;
  3. propager ce retard aux arrêts suivants, sans départ avant l'heure prévue aux terminus ;
  4. afficher « estimé », distinct d'une donnée officielle.
- Retards extrêmes de -3 120 s à +6 780 s ; 90 % des valeurs entre -180 et +420 s. Écarter les valeurs aberrantes.
- **`startTime` faux pour 269 des 393 courses annulées** : décalage de 12 h dans les cas examinés (`05:53` au lieu de `17:53`). S'y ajoutent des doublons : 52 couples `tripId` + `startDate` apparaissent plusieurs fois, tous annulés. Clé à utiliser : `(tripId, startDate)`, en ignorant `startTime`.
- `tripUpdate.timestamp` = 0 et `tripUpdate.delay` = 0 dans les exemples lus : ne pas s'en servir.
- `startDate` peut être le lendemain (149 cas).

### 4.4 Positions [Mesuré]

- **Horodatage `{low, high, unsigned}`** : entier 64 bits découpé par la sérialisation JavaScript. Valeur = `high * 2^32 + low`, avec `low` lu en non signé. Accepter aussi un nombre simple.
- **Vitesse en km/h.** Sur 308 bus en mouvement entre `vp1` et `vp2`, vitesse annoncée / vitesse calculée en m/s = 3,63 (médiane 3,66), pour 3,6 attendu. Le protobuf porte vraisemblablement la même valeur : ne pas multiplier par 3,6. [Déduit]
- **Cap** : degrés, 0 = nord, sens horaire. Écart médian de 6° avec le déplacement réel, mais plus de 44° pour 10 % des bus, notamment en virage. Aucun cap nul avec une vitesse non nulle. À l'arrêt, conserver le dernier cap ou prendre celui du tracé.
- **Fraîcheur** : 2 s le plus souvent, jusqu'à 114 s. Griser au-delà de 60 s, retirer au-delà de 3 à 5 min. [Déduit]
- `odometer`, `occupancyStatus`, `licensePlate` et `label` ne sont pas exploitables. « Bus complet » doit venir des usagers.

**Identité des véhicules : `vehicle.id` n'est pas stable.**

- En 185 s, 510 identifiants étaient communs à deux relevés : aucun n'avait changé de course.
- Dans le même temps, 9 véhicules repris sur le même `block_id` avaient reçu un nouvel identifiant (ex. `V4241-3340` devenu `V4241-3349`).
- Ni la partie avant ni la partie après le tiret n'est unique à un instant donné.
- L'identifiant ne correspond donc pas à un numéro de parc. [Déduit]

Conséquences :

- clé d'une course en direct : `(tripId, startDate)` ;
- suivi d'un bus d'une course à la suivante : `block_id` + date, à titre indicatif (11 blocs avaient plusieurs véhicules simultanés) ;
- **photos** : les rattacher à une ligne, un arrêt ou un modèle, ou demander le numéro de parc peint sur le bus. Un album automatique par bus est impossible avec ce flux.

### 4.5 Alertes [Mesuré]

- 1 409 alertes, dont **597 actives** au moment du relevé : filtrer sur `activePeriod`.
- La fin `7258114800` (année 2200) signifie « sans fin connue ».
- `severityLevel` vaut toujours 1 (inconnu) : il ne permet pas de trier par gravité.
- La plupart visent un couple ligne + arrêt ; 367 entrées visent une course.

## 5. Tickets

### Canaux officiels

| Canal | Lien | Constat |
|---|---|---|
| App TEC, iOS | <https://apps.apple.com/be/app/tec/id1438618535> | Vend des titres TEC et SNCB ; ticket à l'unité sans compte. Version 2.16.0. Éditeur : Opérateur de Transport de Wallonie |
| App TEC+, iOS | <https://apps.apple.com/be/app/tec/id6468770989> | Titres gratuits ou réduits via le code d'un partenaire |
| Site | <https://www.letec.be/> | Refuse la lecture automatisée (HTTP 402) : boutique non vérifiée |
| App TEC, Android | – | Lien Google Play non vérifié |

- **Aucune API publique ni programme de revente trouvés.** Cela ne prouve pas qu'il n'en existe pas : à demander à `mobile@letec.be`.
- OTW a publié un [marché de renouvellement de sa billettique][tender], avec paiement ouvert. Le paiement par carte à bord était annoncé pour 2027 ([Newmobility][newmob]).
- Aucun schéma d'URL ou lien profond documenté trouvé.
- **Recommandation** : bouton « Acheter dans l'app TEC » vers la boutique d'applications, avec le tarif affiché à titre indicatif. Ne pas simuler une vente ni encaisser sans accord écrit d'OTW.

### Tarifs

**Au 23/12/2026** (grille du 1er février 2026, source de presse du 24/10/2025, [Newmobility][newmob]) : Classic 1 voyage 2,80 € (90 min) ; Express 5,50 € ; abonnement annuel plein tarif 420 € (Classic) ou 710 € (Express) ; 12 € pour les 18-24 ans et les plus de 65 ans.

**À partir du 1er février 2027** ([grille officielle LETEC][grid], [page de la Wallonie][wal]) :

| Titre | Classic (hors lignes Express) | Express (tout le réseau) |
|---|---|---|
| 1 voyage | 2,80 € (3,30 € à bord) | 5,50 € (6,00 € à bord) |
| 6 voyages | 13,40 € (réduit 10,80 €) | 26,40 € (réduit 21,10 €) |
| 1 jour | 6,00 € (6,90 € à bord) | 11,00 € (13,00 € à bord) |
| 12-25 ans, mois / an | 15 € / 180 € | 15 € / 180 € |
| 26-64 ans, mois / an | 52,50 € / 525 € | 89 € / 890 € |
| 65 ans et plus, an | – | 120 € |
| BIM, an | – | 60 € |

- Gratuit avant 6 ans ; abonnement Express gratuit de 6 à 11 ans. Carte MOBIB : 10 €. Ligne A1 : 8 €.
- La Wallonie indique que les tickets unitaires et multivoyages gardent leur prix : ces montants valent donc déjà, sous réserve de vérification pour le « 1 jour ».
- Les abonnements changent dans moins de six semaines : stocker les tarifs avec une date de début et de fin, hors du code.

## 6. Moteur d'itinéraire

| Moteur | Licence | Mémoire | Avis |
|---|---|---|---|
| RAPTOR en Rust, dans le backend | crate [vulture][vulture] : Apache-2.0 | dizaines de Mo estimées pour quelques jours [Déduit] | **Recommandé** |
| [MOTIS][motis] | MIT | Pas de chiffre officiel ; un projet tiers indique [environ 10 Go][dtakt] pour importer l'Allemagne | Repli si l'intermodal devient prioritaire |
| [OpenTripPlanner][otp] | LGPL-3.0+ | Finlande un peu plus de 10 Go, Allemagne 95 Go | Trop lourd ici |
| [Valhalla][valhalla] | MIT | Non chiffrée ; tuiles chargées à la demande | Complément pour la marche |

**Choix : RAPTOR dans le processus Rust.**

- Le réseau tient en 5 690 séquences et environ 178 000 positions d'arrêt. Une journée compte au plus 21 000 courses environ, soit quelque 650 000 passages, donc 5 Mo d'heures sur 32 bits. Charger veille, jour et lendemain suffit.
- vulture annonce 1,2 ms pour Helsinki (8 400 stations) et 19 ms pour Paris (54 000), sur Apple Silicon. Il ne documente pas le temps réel et reste jeune (versions 0.x) : l'isoler derrière une interface.
- Trip-update marque les arrêts futurs en `NO_DATA`. Un moteur standard risque donc de les traiter comme à l'heure. Avec un moteur interne, on injecte nos propres retards. [Déduit]
- **Marche** : au départ, distance à vol d'oiseau × 1,3 à 4,5 km/h, plafonnée à 1 km environ. Ensuite, trajets piétons OSM précalculés entre arrêts proches. L'[extrait Belgique][geofabrik] pèse 702 Mo.

Si l'app ajoute vite SNCB, STIB et De Lijn, réévaluer MOTIS : API REST, GTFS-RT, SIRI et marche OSM inclus. Mesurer d'abord sa mémoire sur la Belgique.

## 7. Fonds de carte

| Solution | Conditions | Usage |
|---|---|---|
| [OpenFreeMap][ofm] | Sans clé ni limite de vues, commercial autorisé. Aucun SLA, arrêt possible sans préavis ([conditions][ofmtos]). Hors ligne : 3 000 tuiles et 50 Mo par téléchargement, `User-Agent` propre à l'app | **Démarrage** |
| [Protomaps][pm] | Données ODbL, code BSD. Planète d'environ 120 Go, extraction régionale par `pmtiles extract`. Lien direct vers leurs fichiers déconseillé | **Production** : extrait Wallonie auto-hébergé |
| [MapLibre React Native][mlrn] | v11 : nouvelle architecture obligatoire, React Native ≥ 0.80 conseillé | Rendu mobile |

- Styles OpenFreeMap : Positron, Bright, Liberty, Dark, Fiord. Positron et Dark laissent bien ressortir les bus.
- MapLibre contient du code natif : prévoir un build de développement Expo, pas Expo Go. [Déduit]
- L'URL du style doit venir du backend, pour changer de fournisseur sans republier l'app.
- Les schémas diffèrent (OpenMapTiles contre Protomaps) : changer de fournisseur implique de changer de style.

Attribution visible sur la carte :

- OpenFreeMap : « OpenFreeMap © OpenMapTiles Data from OpenStreetMap », avec liens ; la mention OpenFreeMap est facultative.
- Protomaps : au minimum « © OpenStreetMap ».
- Dans les deux cas, ajouter la source LETEC de la section 1.

## 8. Non vérifié

- Fonctionnement réel avec une clé (aucun compte créé), décompte des 304, délai d'obtention.
- Comportement des flux en heure de pointe et en période scolaire ; stabilité de `vehicle.id` sur plusieurs jours.
- Boutique web LETEC, app Android, liens profonds, conditions de revente.
- Mémoire de MOTIS, Valhalla et vulture sur ce réseau : à mesurer.
- Contenu du journal des problèmes connus de BMC.

[terms]: https://data.belgianmobility.io/en/terms.html
[data]: https://data.belgianmobility.io/en/data.html
[faq]: https://data.belgianmobility.io/en/faq.html
[issues]: https://belgianmobility.notion.site/ebd/3d7b20d378a580109dd4fce7d14f9a35
[status]: https://bmc-open-data-portal.instatus.com
[nap]: https://transportdata.be/dataset/tec-gtfs
[gtfsrt]: https://gtfs.org/documentation/realtime/reference/
[tender]: https://op.europa.eu/en/web/public-procurement/procurement-details/-/procurement/00f7a9e5-2a88-4de7-bcd0-e88b4a67ab81
[newmob]: https://newmobility.news/en/2025/10/24/new-fares-at-tec-in-wallonia-from-february/
[grid]: https://www.wallonie.be/sites/default/files/2026-12/tarifs-2027-tec_18-12-26.pdf
[wal]: https://www.wallonie.be/fr/actualites/nouveaux-tarifs-du-tec-partir-du-1er-fevrier-2027
[vulture]: https://docs.rs/crate/vulture/latest
[motis]: https://github.com/motis-project/motis
[dtakt]: https://awesome.ecosyste.ms/projects/github.com%2Fschaerfo%2Fdtakt-fahrplan
[otp]: https://docs.opentripplanner.org/en/latest/System-Requirements/
[valhalla]: https://github.com/valhalla/valhalla
[geofabrik]: https://download.geofabrik.de/europe/belgium.html
[ofm]: https://openfreemap.org/
[ofmtos]: https://openfreemap.org/tos/
[pm]: https://docs.protomaps.com/basemaps/downloads
[mlrn]: https://maplibre.org/maplibre-react-native/docs/setup/getting-started
