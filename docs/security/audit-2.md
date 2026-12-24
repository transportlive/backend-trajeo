# Audit de sécurité, second passage : backend Navibee

**Date : 23 décembre 2026.** Contre-vérification indépendante des corrections F1 à F17, audit du code ajouté depuis, essai de `deploy/`. Les essais portent sur une copie figée du code (branche `feature/live-bus-backend`, aucun commit), identique au dépôt à la fin de l'audit. Tout a tourné dans des conteneurs dédiés, sur `127.0.0.1`, avec les limites de production (512 Mo, 2 processeurs). Aucun appel à l'opérateur.

## 0. Suivi des corrections (24 décembre 2026)

Les sections 1 à 5 décrivent l'état **avant** correction. N1 à N11 et les réserves sur F6, F9, F12 et F13 sont corrigés ; N6 est réduit, le reste relève d'une décision du propriétaire. Chaque correction part d'un test vu en échec (`tests/abuse.rs`, douze tests, et des tests unitaires) ou d'un essai scripté sur l'ancienne image. Essais mémoire : conteneur seul, sans proxy, attaque lancée depuis un autre conteneur.

| # | État | Correction | Preuve |
|---|---|---|---|
| N1 | Corrigé | Segments ouverts ensemble mais décodés un à la fois ; une zone calculée une fois puis gardée 10 min ; deux places de lecture en tout | Avant : 10 réponses puis arrêt à 512 Mo. Après, limites de débit neutralisées : 28 147 réponses. Limites actives : pic de 173 Mo dans 384 Mo, de 192 Mo dans 512 Mo |
| N2 | Corrigé | `src/transfers.rs` : 32 Mo de réponses en cours, un quart au plus par client ; débit minimal de 16 Ko/s sur 30 s, puis coupure franche | 400 lecteurs lents. Avant : arrêt à la 138e réponse. Après : 30 servis, 370 refusés (503), tous coupés en 41 s, pic de 244 Mo dans 384 Mo, de 303 Mo dans 512 Mo. Voir aussi N2 bis |
| N2 bis | Corrigé, **trouvé pendant la correction** | Dix mille connexions (50 adresses) qui demandent de petites réponses sans les lire : ni N2 ni le budget ne les voient, la mémoire est dans le noyau. Bornes à la source : 512 connexions qui démarrent, 1 024 requêtes en traitement, 128 en attente. En dernier recours, `src/pressure.rs` surveille la mémoire du conteneur : à 65 %, coupe les connexions qui ne lisent pas ; à 75 %, refuse les nouvelles | 384 Mo, HTTP puis WebSocket, reconnexion continue pendant 45 s. Avant : arrêt. Après : pic de 300 à 331 Mo ; l'autre client reçoit 10 réponses sur 13 en HTTP, 15 sur 15 en WebSocket. Dans 512 Mo : 395 Mo au plus, 11 sur 12 et 15 sur 15 |
| N3 | Corrigé | 32 Ko par défaut, 6 Mo pour les seules photos ; 2 envois par client, 40 en tout, sur un volume ; plus aucune réponse rangée dans `/tmp` | Vrai nginx, 8 adresses. Avant : 160 lecteurs lents remplissent `/tmp`, une photo reçoit 500, 52 erreurs « No space left ». Après : `/tmp` vide, les autres clients servis |
| N4 | Corrigé | Chaque règle vaut aussi pour le /48, quatre fois plus large | Connexions depuis un /48 pendant 12 s : 1 963 mots de passe vérifiés avant, 87 après ; attente d'un autre client de 2,1 s à 0 |
| N5 | Corrigé | Tableau de bord limité aussi par adresse ; une zone non lue y compte comme une question de zone | `one_address_does_not_take_every_dashboard` ; pendant l'attaque N1, la victime reçoit toutes ses réponses |
| N6 | **Réduit** | Zone sur une grille de 250 m, heures entières, comptes par pas de cinq et absents sous cinq, partout ; la zone comptée est renvoyée. `HISTORY_FILM` retire le film | `a_single_bus_is_not_described`, `two_close_questions_have_the_same_answer`, `the_film_can_be_turned_off_without_the_statistics` (deux tests). Le film montre chaque bus : coupé par défaut (`none`) depuis la décision du propriétaire du 24 décembre 2026 |
| N7 | Corrigé | Journal d'erreurs limité aux erreurs critiques ; refus de débit non journalisés | Même rafale : 958 lignes avec adresse avant, 0 après |
| N8 | Corrigé | Poids d'au moins 0,6, donc une position vérifiée | `a_body_needs_someone_who_is_there` |
| N9 | Corrigé | Seul un vote avec position vérifiée entre dans les statistiques | `only_checked_reports_enter_the_statistics` ; collecte réelle non essayée |
| N10 | Corrigé | Après la durée des positions, un mois devient un seul bloc sans case de moins de 5 | `counters_of_a_single_passage_do_not_last`, `old_months_answer_like_their_days` |
| N11 | Corrigé | Plafonds par ligne, par champ et au total ; conteneur limité ; index entièrement relu avant d'être adopté | Fichier piégé de 1,5 Go : arrêt (137) avant, erreur claire après. Registre **synthétique** de 1,56 million d'adresses : 1,2 s dans 512 Mo |
| F6 | Corrigé | Essais comptés par /48. Après 100 échecs, un appareil nouveau attend 3 s, il n'est plus refusé | Depuis un /48 puis 130 réseaux : le propriétaire entre à chaque fois |
| F9 | Corrigé | Voir N4 | Voir N4 |
| F12 | Corrigé | Table pleine : l'entrée la moins utilisée cède sa place | `a_full_table_still_welcomes_newcomers` : 2 000 nouveaux venus sur 2 000 refusés avant, 0 après |
| F13 | Corrigé | Un signalement de chaque réseau avant le deuxième d'un autre | `every_network_is_heard_first` |

**Ce qui reste possible.** Une centaine d'adresses peuvent occuper le budget de réponses : le replay répond alors 503 une vingtaine de secondes, le reste du service continue. Vingt adresses peuvent occuper les 40 places d'envoi de photos. Le film (N6) est coupé par défaut, par décision du propriétaire.

**Réglage de l'allocateur** (`_RJEM_MALLOC_CONF`, `Dockerfile`) : un supplément, pas la protection. Les premières preuves ont été faites sans lui. Il évite que les pics successifs s'additionnent. Le délai est d'une seconde : zéro, comme l'audit le proposait, coûte un tiers des requêtes par seconde.

**Sans régression**, 4 000 sockets et 40 clients HTTP, mesurés dans le réseau de Docker (la redirection de port du poste de développement fausse les longs essais) :

| Mesure | Avant (3 passages) | Après |
|---|---|---|
| Requêtes par seconde | 11 002 à 11 254 | 10 965 |
| Mémoire anonyme, pic | 134 à 143 Mo | 136 Mo |
| Départs d'un arrêt, médiane et 95 % | 3,0 à 3,3 et 6,3 à 6,5 ms | 3,0 et 6,6 ms |
| Itinéraire entre grandes villes, médiane et 95 % | 35 à 46 et 79 à 106 ms | 45 et 120 ms |

**Non essayé** : IPv6 réel derrière Docker, registre d'adresses réel avec les nouveaux plafonds, vrais flux, collecte réelle des statistiques.

## 1. Conclusion

Les corrections du premier audit tiennent pour l'essentiel : 12 constats sur 17 sont fermés, 5 le sont avec une réserve (F6, F9, F10, F12, F13). **Deux nouveaux défauts permettent encore d'arrêter le serveur, et doivent être corrigés avant l'ouverture au public** :

1. six comptes gratuits, depuis **une seule adresse**, tuent le serveur en une dizaine de secondes avec le tableau de bord (N1) ;
2. des clients qui lisent très lentement l'historique le tuent aussi quand il est joint directement (N2).

| # | Constat | Gravité | Preuve |
|---|---|---|---|
| N1 | Tableau de bord : arrêt par manque de mémoire | **Élevée** | Exécutée, deux fois |
| N2 | Lecteurs lents : réponses entières gardées en mémoire | **Élevée** sans proxy, à confirmer derrière nginx | Exécutée sans proxy |
| N3 | 23 envois lents bloquent toutes les photos au proxy | Moyenne | Exécutée |
| N4 | Limites coûteuses contournables depuis un seul /48 IPv6 | Moyenne | Exécutée |
| N5 | Une adresse prive les autres de tableau de bord | Moyenne | Exécutée |
| N6 | Seuil de 5 passages contournable ; un bus isolé reste observable | Moyenne (vie privée) | Exécutée |
| N7 | Journal d'erreurs de nginx : adresse IP entière et requête avec ses coordonnées | Moyenne (vie privée) | Exécutée |
| N8 | Une adresse fixe la carrosserie de presque tous les bus | Faible | Exécutée |
| N9 | Statistiques d'affluence alimentées par des votes non vérifiés | Faible | Lecture |
| N10 | Compteurs horaires d'un seul passage gardés 25 mois | Faible (vie privée) | Lecture |
| N11 | Conversion des adresses sans limite de mémoire ; index abîmé accepté | Faible | Exécutée |

## 2. Corrections du premier audit

« Tient » : ma preuve d'origine ne fonctionne plus et je n'ai pas trouvé de contournement.

| # | Verdict | Ce que j'ai constaté |
|---|---|---|
| F1 | Tient | 12 PNG 16 bits de 4000 x 4000 : douze refus 415, pas d'arrêt |
| F2 | Tient | 12 photos et 300 connexions, attendues ou abandonnées : pic à 371 Mo, aucun arrêt |
| F3 | Tient | Même rafale : 25 Ko reçus par socket, puis fermeture |
| F4 | Tient | Contre un faux service qui répond comme Expo le documente : une requête refusée, les 126 messages de chacun des trois clients sains arrivent. Sans la liste des jetons fautifs dans la réponse, 120 requêtes sont gaspillées et 124 à 126 messages arrivent |
| F5 | Tient | Sept appareils, une adresse : niveau 2, « à confirmer ». Trois réseaux suffisent toujours pour « complet », comme le contrat l'admet |
| F6 | **Réserve** | Depuis une adresse, la victime n'est plus bloquée. Depuis 26 réseaux /64 d'un même /48, 100 essais ratés suffisent (0,9 s) : la victime reçoit 429 sur un appareil **nouveau**. Un appareil connu passe. Voir N4 |
| F7 | Tient | Adresse e-mail refusée ; sans `--confirm`, rien ne change |
| F8 | Tient | Jeton refusé après déconnexion et après changement de mot de passe ; suppression impossible sans mot de passe |
| F9 | **Réserve** | En-tête falsifié sans effet, avec et sans proxy, et derrière le vrai nginx. Mais les règles coûteuses ne connaissent que le /64 (N4) |
| F10 | **Réserve** | Jointure exacte : 0. Avec le même arrondi, 460 bus sur 530 retrouvés seuls dans leur case. Décalage de 15 min non essayé. Voir N6 |
| F11 | Tient | Comptes neufs : aucun effet. Deux vieux comptes complices : -0,20 en cinq jours, au lieu de -1,00 |
| F12 | **Réserve** | 400 000 clés n'effacent plus la limite de la victime. Effet de la correction : table pleine, un nouveau venu partage un seau et peut être refusé. Le remplissage a été fait en test unitaire, pas par le réseau |
| F13 | **Réserve** | Trois signalements par réseau. Mais trois faux « on me voit », d'une seule adresse, occupent les trois places affichées de la photo : le vrai n'apparaît qu'après leur traitement (`openForPhoto` montre qu'il en reste) |
| F14 | Tient | 6 000 connexions inachevées : aucune ouverte après 35 s. Un lecteur qui avance d'un octet échappe à la limite (N2) |
| F15 | Tient | Périodes extrêmes : 200 vide ou 400, aucune panique |
| F16 | Tient | Aucun fichier publié pour le mois en cours. Le passage d'un mois à l'autre a été relu, pas exécuté |
| F17 | Tient | Archive piégée refusée avec une erreur claire |

**Correction conseillée pour F13** : dans `src/store/sqlite.rs:851-862`, classer par photo **et par réseau** (`ROW_NUMBER() OVER (PARTITION BY photo_id, network …)`), et montrer d'abord un signalement de chaque réseau.

## 3. Nouveaux constats

### N1. Tableau de bord : arrêt par manque de mémoire (élevée)

**Où** : `src/api/dashboards.rs:484-502` et `:537`, `src/history/zones.rs:220-236`, `src/main.rs:21-22` et `:44`.

**Preuve** : 30 jours d'historique fabriqué. Six comptes créés depuis une adresse, chacun avec 12 blocs `zoneActivity` de 5 km sur Liège, trois requêtes simultanées par compte. Mémoire relevée chaque seconde : 217, 226, 296, 304, 380, 435, 443, 496 Mo, puis arrêt (`OOMKilled=true`, code 137). Obtenu deux fois sur deux.

**Cause** : chaque question ouvre tous les segments de la période à la fois ; douze blocs refont douze fois la lecture ; l'allocateur garde les pages libérées par chacun des 16 fils de travail. Contre-épreuve : même attaque avec `_RJEM_MALLOC_CONF=dirty_decay_ms:0,muzzy_decay_ms:0`, pic à 229 Mo et aucun arrêt.

La même question anonyme (`/v1/history/zone`, 60 clients) reste à 211 Mo. Les requêtes abandonnées s'arrêtent bien.

**Correction** :
1. rendre la mémoire aussitôt : variable ci-dessus dans le `Dockerfile`, ou symbole `_rjem_malloc_conf` dans `src/main.rs` (essayé avec la variable) ;
2. lire un segment à la fois dans `passages` : garder les fichiers ouverts, décoder l'en-tête dans la boucle (non essayé) ;
3. calculer une seule fois une même zone, et partager une seule réserve de deux places entre `zone_slots` et `stats_slots` (`src/app.rs:123-124`) (non essayé).

### N2. Lecteurs lents (élevée sans proxy)

**Où** : `src/server.rs:78-85`, `src/api/history.rs:70-73`, `src/api/zones.rs:126-131`.

**Preuve** : une demi-heure de pointe pèse 1,8 Mo. 80 lecteurs à 2 Ko toutes les 12 s : +150 Mo, gardés plus de 45 s. 400 lecteurs depuis 22 adresses : arrêt vers la 200e réponse. La limite de 30 s ne joue qu'en l'absence totale de progrès.

**Portée** : en production, nginx lit la réponse à la place du client et la range dans `/tmp`, limité à 128 Mo. Le serveur est donc mieux protégé, mais cet espace se remplit (N3). Ce cas précis n'a pas été essayé.

**Correction** : limiter le total d'octets d'historique en cours d'envoi, par un sémaphore dont la place est rendue à la fin du corps, et exiger un débit minimal (par exemple 16 Ko/s en moyenne) dans `Guarded`.

### N3. Espace temporaire du proxy (moyenne)

**Où** : `deploy/nginx.conf:18`, `:43`, `:101`, `:125-126` ; `deploy/docker-compose.production.yml:24`.

**Preuve** : 23 connexions d'un client, sans compte, envoient presque 6 Mo puis un octet toutes les 8 s. Tant qu'elles durent, tout envoi de 3 Mo reçoit 500 (`No space left on device`). Les petites requêtes passent. Le conteneur est monté à 244 Mo sur 256.

**Correction** (non essayée) : `client_max_body_size 32k` par défaut et `6m` dans le seul bloc `/v1/photos` ; dans ce bloc, `limit_conn` de 2 par client et un plafond total de 15 ; dossier temporaire sur un volume, hors de la mémoire du conteneur.

### N4. Un /48 IPv6 contourne les limites coûteuses (moyenne)

**Où** : `src/api/extract.rs:74-78` : `Client::check` ne compte que le /64. Seule la règle générale compte le /48, à 150 requêtes par seconde.

**Preuve**, chaque fois depuis un seul /48 :
- connexion : environ 125 vérifications de mot de passe par seconde au plus. Avec 1 500 clients simultanés, la victime attend 11 à 13 s ;
- zone sur 30 jours : avec 400 clients, 1 046 réponses 503 sur 1 247, et environ 5 s d'attente pour les autres ;
- verrouillage d'un compte sur un appareil nouveau (F6).

**Correction** : pour `Credentials`, `Account`, `Zone`, `History`, `Plan`, `Geocode`, `TakenEmail` et `Notice`, vérifier aussi `client.site` avec une limite quatre fois plus large, comme pour les sockets. Compter `Account` par /48. Pour F6, au-delà de 100 échecs, ralentir au lieu de refuser, ou envoyer un code par e-mail quand ce sera possible.

### N5. Une adresse prive les autres de tableau de bord (moyenne)

**Où** : `src/api/dashboards.rs:537` : la limite est par compte, et les comptes sont gratuits.

**Preuve** : 2,2 s par réponse avec 12 blocs de zone. Avec N1 neutralisé, l'attaque à six comptes laisse à la victime une réponse sur cinq, les autres étant des 503. L'itinéraire reste à 0,16 s.

**Correction** : ajouter `client.check(&app, Rule::Dashboard)`, éventuellement plus large ; garder les résultats de zone quelques minutes.

### N6. Le seuil de 5 passages protège peu (moyenne, vie privée)

**Où** : `src/stats/report.rs:102-161`, `src/api/zones.rs:111-132`, `src/history/recorder.rs:365-431`.

**Preuve**, sur l'historique fabriqué :
- de 23 h à 23 h 30, 23 lignes sur 41 n'ont qu'un seul bus. Cercle de 100 m, 10 minutes : `passages: 1`, ligne nommée, retard masqué. La même question à `/v1/history/zone/frames` donne ce retard ;
- deux périodes qui diffèrent d'un passage : la différence des `onTimeShare` dit si ce bus-là était à l'heure (8 cas sur 8) ;
- les identifiants changent à chaque réponse, mais une image commune à deux réponses suffit à les relier : un bus suivi 53 minutes. À l'heure de pointe, 549 bus sur 549 étaient distinguables sans identifiant.

**Portée** : aucun nom ni matricule n'est publié. Mais qui connaît un planning de service peut lire les retards d'un conducteur pendant 30 jours.

**Correction** : décision du responsable de traitement, à inscrire dans l'AIPD. Techniquement : masquer le compte et la ligne sous 5 passages ; arrondir `onTimeShare` à 5 % et les périodes à l'heure ; dans l'historique, retirer le retard quand une ligne n'a qu'un bus sur la demi-heure. Tant que l'historique donne le retard de chaque bus, le seuil des zones n'est pas une protection et ne doit pas être présenté comme telle.

### N7. Journal d'erreurs de nginx (moyenne, vie privée)

**Où** : `deploy/nginx.conf:7`. Le format court ne vaut que pour `access_log`.

**Preuve** : 1 200 requêtes au-delà de la limite ont écrit 900 lignes contenant l'adresse IP entière et `GET /v1/vehicles?bbox=4.86,50.46,…`. Les erreurs d'écriture de N3 contiennent aussi l'adresse et la requête.

**Correction** : `error_log /dev/stderr crit;`, `limit_req_log_level info;`, `limit_conn_log_level info;`. Les erreurs critiques gardent l'adresse : prévoir une durée de conservation courte.

### Constats faibles

| # | Où | Constat | Correction |
|---|---|---|---|
| N8 | `src/bodies.rs:38-51` | Une adresse, sans compte ni position : 57 bus sur 58 déclarés « articulé », pour 4 h | Exiger un poids d'au moins 0,6, donc une position ; sinon garder « inconnu » |
| N9 | `src/api/contributions.rs:120-123` | Un vote anonyme et sans position entre dans les statistiques d'affluence du tableau de bord. Inactif en rejeu, donc lu et non exécuté | Ne compter que si `checked` |
| N10 | `src/stats/day.rs:264` | Compteurs par jour, arrêt, ligne et heure. Avec un seul passage, l'horaire désigne la course, pendant 25 mois | Regrouper par mois après 30 jours, ou effacer les cases de moins de 5 |
| N11 | `scripts/update_addresses.sh:20`, `src/addresses/format.rs:204-207` | Une archive de 1,5 Mo fait dépasser 512 Mo à la conversion, et le script ne fixe aucune limite. Un index bien signé mais incohérent est accepté, puis chaque recherche répond 500. Il faut une source compromise | `--memory 512m --pids-limit 64` dans le script ; plafond par champ CSV, comme pour l'horaire ; une recherche d'essai avant d'adopter un index |

## 4. Ce qui est sain

- **Accès aux données d'autrui** : lecture, changement et suppression de zones et de trajets d'un autre compte : 404. Un bloc qui désigne la zone d'un autre ne renvoie rien. Sans jeton : 401.
- **Quotas** : 30 créations simultanées de zones : 10 acceptées, pas une de plus.
- **Journaux du service** : aucune coordonnée, recherche, adresse e-mail ou jeton après tous les essais, y compris après une panique. Adresses IP raccourcies.
- **Export et suppression** : zones, trajets et tableau de bord présents dans l'export. Après suppression du compte, aucune trace dans le fichier de base ni dans son journal.
- **Recherche d'adresse** : 8 à 18 ms pour les pires requêtes essayées ; caractères étranges sans effet ; refusée en `GET`.
- **Générateur de démonstration** : absent de l'image de production ; les données de rejeu sont rangées à part et marquées `demo`.
- **Déploiement** : TLS 1.2 et 1.3 seulement, nom inconnu refusé, `/readyz` fermé même avec des variantes de chemin, en-tête d'adresse remplacé, WebSocket correct. La production refuse de démarrer sans la liste des proxys. Sans réseau, le mode réel démarre et reste sain.

## 5. Non essayé

- vrais flux de l'opérateur, vrai service Expo, certificat public, IPv6 réel derrière Docker ;
- décalage de 15 minutes de l'historique et collecte réelle des statistiques ;
- lecteurs lents à travers nginx ; corrections proposées, sauf le réglage de l'allocateur ;
- fichier de composition tel quel : ports, nom d'image et mode ont été remplacés pour ne toucher à rien d'existant ;
- migration d'une base ancienne contenant des comptes, intégration continue.

## 6. Contre-vérification finale

Rejeu indépendant des attaques du second passage contre le backend corrigé. Les
affirmations de la section 0 ont été traitées comme des hypothèses à éprouver.

**Dispositif.** Copie gelée de la source, image construite localement
(`navibee-audit:r3`, sha256 df39acb). Conteneurs dédiés sur 127.0.0.1, limites de
production (512 Mo, 2 CPU, `--read-only`, pids 128, nofile 65536), mode `replay`
plus un volume d'historique de démonstration de 30 jours régénéré avec le
générateur de r3. Les attaques mémoire ont aussi été rejouées derrière le vrai
nginx (compose de production `deploy/`, nginx-unprivileged, SNI `bus.example.org`,
certificat auto-signé et secrets jetables générés à l'exécution). Mémoire mesurée
par le cgroup (`memory.peak`, `anon` de `memory.stat`).

### 6.1 Verdicts par point

| Point | Verdict | Preuve mesurée |
|---|---|---|
| **N1** (dashboards/zones, mémoire) | **tient** | 1 adresse, 6 comptes, inondation dashboard : 714/824 → 429 (règle `DashboardNetwork`). Mémoire plate 156–178 Mo, aucun OOM. Victime : dashboard 0,0–0,3 s, plan 0,13 s tout du long. (r2 : 2/2 OOM en 9 s.) |
| **N2** (lecteurs lents) | **tient, réserve** | 400 lecteurs lents d'une réponse de 1,79 Mo : 30 servis, 370 × 503, pic 443 Mo, pas d'OOM, retombe à 176 Mo. Victime : `/v1/history` 503 pendant ~5 s puis servie ; `/v1/config` jamais touché. Le point des grosses réponses reste momentanément refusable à un client honnête tant que ~30 adresses tiennent le budget de 32 Mo (résidu déjà annoncé). |
| **N2 bis HTTP** (petites réponses non lues) | **corrigé** | 3000 connexions laissant `/v1/config` non lu : mémoire plate 165 Mo, victime 0,01 s, pas d'OOM. |
| **N2 bis WebSocket** | **corrigé** | 800 abonnements « tout le réseau » jamais lus : mémoire plate 140 Mo, victime rapide. |
| **transfers (fuite de place sur abandon)** | **corrigé** | 300 téléchargements avortés (RST) puis 20 lecteurs honnêtes : tous 200, réponse complète de 807 Ko. Aucune place fuie (libérée au `Drop`). |
| **watchdog / client lent honnête** | **pas de régression normale** | Lecteur à 30 Ko/s : termine en 28 s. À 8 Ko/s : termine aussi (106 s), non coupé — bénin car la mémoire est bornée par le budget. Le watchdog ne se déclenche qu'au-dessus de ~333 Mo (jamais atteint en charge normale ; mesuré uniquement pendant N2). |
| **N3** (uploads) | **tient** | 40 uploads de 3 Mo bloqués à mi-corps : mémoire plate ~160 Mo, victime 200. |
| **N4 / limites /48** | **tient** | Inondation login depuis tout un /48 : 305 000 × 429 ; victime (autre compte) 0,0 s. |
| **N6** (différenciation, isolement d'un bus) | **corrigé (résidu mineur)** | Sonde 100 m / 10 min → `passages: null`, `routes: []`. Rayons 100/250/300 → même cellule 250 m, réponse identique ; centres voisins rabattus sur la même grille ; comptes toujours multiples de 5, lignes < 5 absentes : aucune soustraction n'isole un bus. Résidu : `medianDelay`/quantiles restent exacts à la minute, mais seulement pour des groupes ≥ 5. |
| **F6** (verrouillage de compte) | **tient** | Un attaquant : 5 × 401 puis 429 ; inondation d'un /48 entier : seulement 5 vérifications de mot de passe. Propriétaire jamais verrouillé (nouvel appareil et appareil connu : 200). |
| **F9** (XFF forgé) | **tient** | XFF gauche forgé derrière 1 proxy ignoré : 180 × 429, le /64 réel est compté. |
| **F12** (table de limitation pleine) | **tient (revue + test)** | `a_full_table_still_welcomes_newcomers` ; éviction du moins actif, jamais de celui déjà limité. |
| **F13** (avis de signalement) | **corrigé (revue)** | SQL réordonné « un avis par réseau d'abord » (`ROW_NUMBER … PARTITION BY photo_id, COALESCE(network,id)`). Non rejoué pour respecter la contrainte « aucun appel opérateur ». |
| **N7** (journaux) | **corrigé** | Le journal de requête ne contient plus que méthode, route (sans requête ni bbox), statut, ms et un réseau client masqué (`198.51.100.0` pour une source `.231`). Plus d'IP complète ni de bbox. |

### 6.2 HISTORY_FILM

- `none` : `/v1/history` → 404 et `/v1/history/zone/frames` → 404 ; les statistiques
  de zone (`/v1/history/zone`) restent 200. Toutes les voies vers des positions
  individuelles sont fermées.
- `general` : `/v1/history` → 200, `/v1/history/zone/frames` → 404, stats 200.

### 6.3 Régressions et intégrité

- Accès inter-utilisateurs, validation d'entrée, quotas, export et suppression
  RGPD : inchangés et sains (zones/commutes d'autrui → 404 ; après suppression la
  base ne contient plus ni les noms, ni l'e-mail, ni le jeton de l'appareil).
- Derrière nginx : réponses > 32 Ko diffusées sans aucun fichier temporaire
  (`proxy_max_temp_file_size 0` respecté : 0 fichier sous 300 lecteurs TLS lents) ;
  mémoire backend plate ~65 Mo, proxy ~106 Mo (limite 256). Le volume
  `proxy-temp` est bien accessible en écriture à l'uid 101.
- Source du dépôt réel identique à la copie gelée ; aucun fichier du code modifié.

### 6.4 Nouveaux constats

1. **[Moyen] `HISTORY_FILM=general` n'empêche pas le suivi individuel.**
   `/v1/history` accepte une bbox arbitrairement petite : une bbox d'environ 800 m
   a renvoyé 24 identifiants de véhicules distincts avec leurs positions image par
   image. En réduisant la bbox à une rue, on reconstitue exactement le « film de
   cercle » que le réglage est censé retirer. Seul `none` ferme réellement cette
   voie. Recommandation : sous `general`, borner l'aire de la bbox (ou
   sous-échantillonner les positions), ou documenter que seul `none` protège la
   vie privée au niveau d'un point.
2. **[Faible] `medianDelay` et quantiles exacts** à la minute par ligne/heure/zone
   pour des groupes ≥ 5 — résidu de différenciation marginal, n'isole pas un
   individu.
3. **[Info] Réserve N2** : le point des grosses réponses (`/v1/history`, exports)
   reste momentanément refusable (503, ~5–20 s) à un client honnête quand ~30
   adresses retiennent le budget de 32 Mo. Dégradation bornée, sans effondrement
   mémoire.

### 6.5 Faut-il encore bloquer la mise en ligne ?

Les vecteurs de déni de service par épuisement mémoire qui étaient critiques au
second passage (N1, N2, N2 bis HTTP et WebSocket) sont **fermés** : le serveur
survit, la mémoire reste bornée sous 512 Mo et aucun OOM n'a été provoqué. Aucun
constat critique restant. **Rien ne bloque la mise en ligne, à condition de
déployer avec `HISTORY_FILM=none`** (ou d'accepter et documenter que `general`
laisse le suivi position par position via une petite bbox). Le constat 6.4.1 est
le seul point d'attention de niveau moyen.

### 6.6 Non éprouvé ce tour-ci

API opérateur amont réelle ; preuves F7/F13 dépendantes de l'opérateur (revue de
code seulement) ; rejeu de N8/N9/N10/N11 (revus ; index hostile N11 non relancé) ;
push Expo ; comportement de jemalloc sur longue durée et réglage `dirty_decay` en
charge soutenue ; exactitude de la purge mensuelle des statistiques sur une vraie
rétention ; TLS/certificat de production ; IPv6 derrière un réseau réel (hors
Docker).
