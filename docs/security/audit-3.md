# Audit de sécurité, troisième passage : Trajeo (phase 2, attaques exécutées)

Date : 24 décembre 2026. Suite de la phase 1, qui était une lecture. « Prouvé » veut dire : attaque ou test exécuté sur une image de cette version. Le reste est marqué « lu » ou « non vérifié ».

**Versions**

- V1 : `trajeo-try:1`, `trajeo-proxy-try:1`, `trajeo-web:test`, et le site construit depuis ses sources.
- V2 : service et proxy reconstruits après les corrections du jour (nouvelle base distroless, `apk upgrade`, mots de gare dans la recherche). Entre V1 et V2, le code du service ne change que pour la recherche. Les attaques sans mention ont été faites sur V1.

**Conditions** : conteneurs séparés sur un réseau interne, faux serveur d'opérateur, secrets jetables, limites de production (service 512 Mo et 2 processeurs, proxy 256 Mo). Machine de 12 processeurs, donc 12 processus nginx. Aucune requête vers un opérateur.

## 0. Suivi des corrections (24 décembre 2026)

Les sections 1 à 8 sont le rapport de l'auditeur, dans l'état **avant** ces corrections, sans changement. La lecture de la phase 1 (A1 à A16) est résumée en section 3. Ce suivi est écrit par le développeur ; l'auditeur ne l'a pas contre-vérifié.

| # | État | Correction | Preuve |
|---|---|---|---|
| F1 | Corrigé | Deux processus nginx au lieu d'un par processeur de la machine ; tampons réduits ; 2 500 connexions en direct au plus, comptées à part des requêtes ; 3 000 connexions par processus, y compris celles qui ne demandent rien et que `limit_conn` ne voit pas ; tampons du noyau bornés (`sysctls`) ; 384 Mo. Au-delà : 503 et `Retry-After` | Vrai nginx, TLS. Voir le tableau ci-dessous. L'attaque de l'audit rejouée : 5 000 connexions tentées, 2 500 ouvertes et gardées, 2 500 refusées (503), 104 requêtes sur 104 servies |
| F1 bis | Corrigé, **trouvé pendant la correction** | Des clients qui s'abonnent sans rien lire remplissaient le noyau : 2 900 suffisaient à faire tuer le proxy, même à 384 Mo. Coupés après 10 s, avec des tampons bornés | Avant : 2 processus tués. Après : 2 500 à la fois, pointe de 331 Mo, aucun tué |
| F1 ter | Corrigé, **trouvé pendant la correction** | Une adresse IPv6 sur 16 environ échappait au compte par /64 : l'expression ne lisait pas l'octet 0x0A. Un client pouvait choisir de telles adresses | 30 connexions d'un même /64 avec une limite d'essai de 20 : 30 admises avant, 20 après |
| F2 | Corrigé | Proxy : 60 pages puis 2 par seconde et par visiteur sur `/(fr\|nl\|en)/` et `/sitemaps/`. Service : réserve propre aux pages (600, puis 1 800 par minute), séparée des autres requêtes. Une page absente est gardée 10 minutes : c'était déjà le cas | Attaque `front` rejouée : 61 pages absentes servies, 639 refusées à leur auteur, les dix pages des autres répondent 200 ; `the_web_server_has_an_allowance_of_its_own` |
| F3 | **Accepté**, limite abaissée | `MAX_SOCKETS` vaut 8 000 par défaut au lieu de 10 000, la valeur que l'audit a vue tenir à 512 Mo avec une zone par client (303 Mo, rien de perdu). Derrière le proxy de `deploy/`, 2 500 au plus arrivent | Mesures de l'audit, section 2 ; pas rejoué |
| F4 | Corrigé | Caractères de contrôle, invisibles et de sens d'écriture retirés à la lecture des horaires et des alertes, une fois pour toutes les sorties. Un lien d'alerte avec un nom devant l'adresse est refusé | `alerts_show_what_they_hold`, `names_of_an_archive_show_what_they_hold`, `a_link_shows_where_it_leads`. Les quatre vraies archives n'en contiennent aucun |
| F5 | Corrigé | `absolute_redirect off;` | Attaque `front` rejouée : `/api/v1` renvoie vers `/api/v1/` |
| F6 | **Accepté** | Choix assumé : 30 demandes de participation, puis une toutes les deux minutes pour tout le monde. Une trentaine de réseaux peuvent donc fermer le formulaire un moment ; ils ne peuvent ni remplir la base ni noyer la personne qui lit. Le courriel reste ouvert | Mesure de l'audit |
| F7 | Inchangé | Paquet de l'application, sans effet constaté sur le web | Voir A14 |
| F8 | Corrigé | L'index est vérifié référence par référence, positions comprises ; plus aucune panique à rattraper | `a_wrong_index_with_a_right_checksum_never_panics` : chaque nombre d'un petit index remplacé par quatre valeurs fausses |
| F9 | Accepté | Voir section 2 | |
| A11 | Corrigé, essais ajoutés | Le test cité couvrait la limite de 200 000 lignes, mais pas les deux cas du constat | `lines_that_change_name_every_time_stop_at_the_limit` : cinq horaires de 55 000 lignes nouvelles, redémarrage après chacun. `a_list_beyond_the_limit_does_not_prevent_the_start` : fichier de 220 000 lignes laissé par une ancienne version, copies perdues |

**F1, proxy de 384 Mo et 2 processeurs, une minute d'attaque chacun**

| Essai | Pointe | Processus tués | Autres clients |
|---|---|---|---|
| 2 500 en direct, puis 2 500 de plus qui réessaient sans fin | 179 Mo | 0 | 275 requêtes sur 275 ; les 2 500 restent ouvertes |
| 10 en direct, puis 12 000 connexions qui ne demandent rien | 212 Mo | 0 | 275 sur 275 |
| 100 en direct, puis 2 400 abonnés qui ne lisent pas | 292 Mo | 0 | 276 sur 276 |
| 2 500 abonnés qui ne lisent pas | 331 Mo | 0 | non mesuré |

**Ce qui reste possible.** Treize adresses peuvent prendre les 2 500 places en direct (200 chacune) : les nouveaux venus reçoivent alors 503, le reste du site répond. Une vingtaine d'adresses peuvent encore épuiser la réserve des pages publiques ; les pages en cache restent servies.

**Non essayé** : le vrai serveur, un vrai réseau mobile, IPv6 hors de Docker.

## 1. Conclusion

- **Un constat élevé reste ouvert : le proxy manque de mémoire entre 5 000 et 6 000 connexions en direct, et coupe tout le monde** (F1).
- Un constat moyen : un seul client peut rendre les pages publiques illisibles pour les autres (F2).
- Aucun accès aux données d'un autre, aucune élévation de droits, aucune injection dans les pages, aucun secret trouvé.
- A1 à A15 : corrigés selon les preuves de la section 3, avec des réserves pour A11 et A14. A16 : la plupart des points sont prouvés, trois ne le sont pas.
- Images V2 du service et du proxy : aucune faille corrigeable connue.

## 2. Constats ouverts

| # | Constat | Gravité |
|---|---|---|
| F1 | Le proxy est tué par manque de mémoire | **Élevée** |
| F2 | Pages publiques épuisées par un seul client | Moyenne |
| F3 | 10 000 zones différentes : le service atteint sa protection de mémoire | Faible à moyenne |
| F4 | Caractères de contrôle et de sens d'écriture dans les noms et alertes de l'API | Faible |
| F5 | `/api/v1` renvoie vers le port 8443 | Faible, fonctionnel |
| F6 | Le formulaire de participation se ferme avec une trentaine de réseaux | Faible, choix assumé |
| F7 | `decode-uri-component` 0.2.2 reste livré | Faible |
| F8 | Un index d'adresses abîmé fait paniquer sa lecture | Faible, contenu |
| F9 | Autres compromis acceptés | Faible |

### F1. Mémoire du proxy (élevée)

`deploy/docker-compose.production.yml` donne 256 Mo au proxy ; `deploy/nginx.conf` accepte 12 000 connexions.

| Connexions en direct, TLS | Mémoire permise | Résultat |
|---|---|---|
| 3 000 | 256 Mo | tient, mais la limite est atteinte |
| 4 000 et 5 000 | 256 Mo | tient, limite atteinte |
| 6 000 | 256 Mo | 12 processus tués, **6 000 connexions coupées** |
| 8 000 | 256 Mo | 12 processus tués, 6 004 coupées |
| 10 000 | 256 Mo | processus tués, 5 484 coupées |
| 10 000 | 1 Go | tient, pointe de 765 Mo, aucune coupure |

- **Qui** : une vingtaine d'adresses (300 connexions chacune), ou simplement le succès de l'application.
- nginx relance ses processus : le service revient, mais tous les téléphones se reconnectent ensemble.
- **Correction** : 1 Go pour le proxy, ou un `limit_conn in_total` bien plus bas. À 256 Mo, 3 000 touche déjà la limite et n'est donc pas une valeur sûre. Mesurer de nouveau sur le serveur réel : le nombre de processus dépend de ses processeurs.

### F2. Pages publiques (moyenne)

L'image web lit les pages dans le service, qui la compte comme un seul client : 300 demandes par minute pour tous les visiteurs. Un client qui demande 700 adresses de pages inconnues use cette réserve. Les pages absentes du cache répondent alors 429 à tous, moteurs de recherche compris. L'application, l'API et les pages en cache répondent toujours. Reproduit sur V1 et V2.

**Correction** : dans le proxy, une limite par visiteur sur `/(fr|nl|en)/` et `/sitemaps/` ; une réserve propre à l'image web ; garder les 404 quelques minutes.

### F3. Mémoire du service (faible à moyenne)

Limite de 512 Mo, vraies données rejouées, connexions directes au service :

| Connexions | Mémoire du processus | Résultat |
|---|---|---|
| 10 000, une zone commune ou tout le réseau | 286 Mo | rien de perdu |
| 6 000, une zone chacune | 232 Mo | rien de perdu |
| 8 000, une zone chacune | 303 Mo | rien de perdu |
| 10 000, une zone chacune | 342 à 356 Mo | 24 et 252 connexions coupées selon l'essai ; dans l'un des deux, 18 passages sur 105 d'un autre client refusés |

Jamais tué. Après le premier essai de 10 000 zones, une nouvelle vague de 10 000 connexions a été refusée en entier. Annoncer 8 000 plutôt que 10 000 à 512 Mo, ou donner plus de mémoire.

### F4 à F9

- **F4** : `/v1/alerts` et les noms d'arrêts gardent par exemple U+202E. Les pages, le MCP et les notifications nettoient. L'application pourrait montrer un texte inversé ; son affichage n'a pas été testé. Un lien d'alerte `https://nom:x@site` est aussi accepté. Correction : nettoyer à la lecture du flux.
- **F5** : `https://trajeo.be/api/v1` renvoie vers `https://trajeo.be:8443/api/v1/`, port non publié. Correction : `absolute_redirect off;`.
- **F6** : 30 demandes acceptées, puis une toutes les deux minutes pour tout le monde.
- **F7** : voir A14. L'exception est écrite dans le contrôle des dépendances.
- **F8** : la panique est rattrapée, l'index est refusé, le reste du service répond.
- **F9** : les voisins d'un même /48 IPv6 partagent une limite ; 25 appareils de 25 réseaux décident d'une affluence sans position ; 3 000 connexions qui ne lisent rien, directement sur le service, provoquent une coupure d'un instant pour les autres (2 demandes sur 120) ; des redémarrages répétés consomment environ 6 à 8 demandes chacun, donc vite les 95 par jour sans clé.

## 3. A1 à A16

| # | Verdict | Preuve exécutée |
|---|---|---|
| A1 | Corrigé, prouvé | Lecteurs lents sur des mois de 0,9 et 3,8 Mo compressés : les autres clients servis à 100 %, 15 Mo de mémoire |
| A2 | Corrigé, prouvé | Dates de demain et en millisecondes : l'historique continue, aussi après redémarrage |
| A3 | Corrigé, prouvé | Calendrier de 400 jours, date de 1970, 70 000 lignes : à l'installation (sauf 70 000 lignes), en mise à jour, après redémarrage |
| A4 | Corrigé, prouvé | Sept flux géants ou imbriqués, 65 Mo de pointe relevés au plus |
| A5 | Corrigé, prouvé | 21 lectures hostiles, 95 % des réponses sous 6 ms |
| A6 | Corrigé, prouvé | Passages hostiles : première réponse en 2 ms. Rejoué sur V1 après correction de l'attaque |
| A7 | Corrigé, prouvé | 16 adresses sur lignes et départs, vraies données : 95 % des réponses à un autre client sous 21 ms |
| A8 | Corrigé, prouvé | Statistiques de plusieurs années (exemple généré) : question neuve 42 ms au plus, sous 7 ms pour un autre client |
| A9 | Corrigé, prouvé | Mois 2019 et 2031 envoyés : aucun gardé ; témoin : le mois présent est bien écrit. La purge des vieux mois n'a pas été attaquée |
| A10 | Corrigé, prouvé | Le service démarre pendant un téléchargement sans fin. La durée maximale elle-même n'a pas été attendue |
| A11 | Corrigé, prouvé par le test du projet seulement | `a_flood_of_lines_does_not_prevent_the_next_start`. Mon attaque n'atteignait pas 200 000 lignes : non valable |
| A12 | Corrigé, prouvé | Dix minutes d'identifiants toujours nouveaux : 17 et 18 Mo de pointe, 7 Mo à la fin |
| A13 | Corrigé, prouvé | Déconnexion, nouveau mot de passe, suppression : téléphone désabonné |
| A14 | Sans effet constaté sur le web ; paquet toujours présent | Huit liens hostiles dans un navigateur sur l'image web : jamais plus de 0,1 s de blocage, aucun script exécuté. Les deux plus longs en paramètre sont arrêtés par nginx (414). **Liens profonds iOS et Android non testés** |
| A15 | Corrigé, prouvé | L'image web refuse `http://` et sept autres adresses fausses ; tests du projet pour l'application |
| A16 | Voir ci-dessous | |

**A16, point par point**

- Prouvé par attaque : modifications simultanées du profil (V2), aucune trace d'un compte supprimé dans les fichiers.
- Prouvé par les tests du projet : segment abîmé, foule d'arrêts à la réunion des horaires, places de calcul (abandon et départ du client), jeton volé, textes des notifications, suivis entre deux comptes.
- Vu dans l'export : la rubrique `moderationDecisions` existe ; son contenu pour un modérateur n'a pas été contrôlé.
- **Non prouvé** : trousseau iOS après réinstallation (lu, à vérifier sur un appareil) ; foule d'arrêts à la construction d'un horaire ; attente sans borne propre dans `slots.rs`.

**N11, index d'adresses** : 38 index faux avec une somme de contrôle juste. Le service démarre et répond toujours ; index refusé, ou utilisé sans erreur 500.

Tests du projet : 524 réussis sur V1, 527 sur V2, aucun échec, quatre ignorés sur V2.

## 4. Nouvelle surface

| Sujet | Résultat | Preuve |
|---|---|---|
| Droits | Tient | 80 routes, 7 rôles : personne, voyageur, modérateur, jeton, jeton révoqué, jeton expiré, session expirée |
| Jeton présenté comme une session | Tient | 21 façons, toutes refusées. Jeton absent des journaux et du disque |
| Limites des jetons | Tient | 64 demandes à la fois : exactement 60 servies. Après un arrêt brutal, 57 servies et 101 comptées : jamais moins que le réel |
| MCP | Tient | Environ 5 400 appels hostiles, sur V1 et V2 ; aucune erreur 500, 0,21 s au plus. Huit et six appels sans réponse : l'attaquant a été coupé pendant l'envoi, avec des corps d'environ 500 Ko et plus dans les cas relevés (limite 16 Ko) |
| Pages, JSON-LD, plan du site, MCP | Tient | 260 pages, dont 99 avec des noms hostiles, V1 et V2 |
| Host et X-Forwarded-* | Tient | Ni repris, ni gardés en cache ; nom étranger refusé, V1 et V2 |
| Confusion de chemins | Tient | 35 écritures, `/readyz` et `/pages` jamais exposés |
| Requête cachée dans une autre | Tient | 5 variantes |
| Cache des pages | Tient | Paramètres, HEAD, Range, If-None-Match |
| Participations | Tient, sauf F6 | Texte nettoyé, retours toujours vers le site du projet, origine étrangère refusée |
| Site `transportlive.be` | Tient | 10 noms, 22 chemins, 3 en-têtes : redirections toujours vers le site |
| Démarrage de l'image web | Tient | 9 adresses fausses ou vides refusées, nom d'éditeur hostile échappé |
| Horaires abîmés | Tient | 24 fichiers de transporteur modifiés sous une somme juste : refusés et reconstruits, ou acceptés sans erreur |
| Demandes aux opérateurs | Tient | 60 spectateurs et 5 arrêts brutaux : 40 envoyées pour 40 permises, 52 pour 95. Avec 300 permises, la limite n'a pas été approchée |
| Recherche avec mots de gare (V2) | Tient | 328 requêtes, jusqu'à 100 000 caractères, par trois entrées : 0,105 s au plus, aucune erreur 500, rien dans les journaux |

`network.bin` est refait à chaque démarrage depuis les fichiers des transporteurs. Un fichier faux posé là est donc remplacé ; sa lecture en place n'est prouvée que par les tests du projet. Une modification du fichier pendant que le service tourne n'a pas été testée.

## 5. Vie privée

- **Au-delà de la carte en direct** : le film du passé est fermé par défaut (404, prouvé). Aucune route réservée aux jetons ou au MCP ne donne de position passée (lu, et liste des routes testée).
- **Détours** : au moins 3 courses, heures arrondies à 5 minutes (lu ; tests du projet pour le seuil). **Trafic** : au moins 3 courses (lu).
- **Statistiques de zone** : heures entières, grille de 250 m, échantillon minimal. Deux questions proches ont la même réponse (tests du projet). Mon attaque par différence n'a trouvé aucune donnée dans la zone : **non valable**.
- **Reste possible** : suivre un véhicule en enregistrant soi-même la carte en direct. Une petite ligne peut n'avoir qu'un conducteur, et sa ponctualité datée est gardée. À inscrire dans l'AIPD.
- **Export** : contient les jetons (nom, début, dates, usage), jamais leur valeur ni leur empreinte. Prouvé.
- **Suppression** : jeton refusé aussitôt ; nom, adresse, identifiant et empreinte absents de tous les fichiers, avant et après l'arrêt. Prouvé.
- Les participations ne sont pas liées à un compte : supprimer son compte ne les efface pas. Durées écrites dans le code : 183 jours sans réponse, 365 après une réponse. À dire dans la page de confidentialité si ce n'est pas fait.

## 6. Images

Outil : grype 0.124.0, base du 23 décembre 2026.

| Image | Corrigeables | Sans correction publiée |
|---|---|---|
| Service V2 | 0 | 25 (6 élevées, dans gcc-14 ou libc6) |
| Proxy V2 | 0 | 0 |
| Web V1 | 0 | 0 |
| Site | 0 | 0 |

- V1 avait des failles corrigeables, dont une critique (zlib) dans le proxy ; elles ont disparu.
- `nginx:1.30.9-alpine-slim` : l'empreinte existe et correspond à l'étiquette officielle. Le proxy V2 démarre avec la configuration du projet, sans droits, en lecture seule.
- Utilisateurs : 65532 (service), 101 (les autres). Aucun fichier suid. Aucun secret trouvé par gitleaks dans les fichiers ni dans les textes du programme. Les couches et l'historique ont été contrôlés sur V1.
- Le programme garde ses protections (PIE, BIND_NOW).
- Quelques fichiers de l'application ont changé après l'image web testée ; elle n'a pas été reconstruite.

## 7. Non vérifié

- Applications iOS et Android sur appareil : liens profonds, trousseau, affichage de textes inversés.
- Vrai serveur, vrai certificat, IPv6 à travers le proxy, vraies clés d'opérateur.
- Charge de plusieurs heures ; plus de 10 000 connexions.
- Enregistrements d'historique forgés avec une somme juste : seuls les fichiers coupés, vidés, altérés ou gonflés ont été testés.
- Lecteurs lents derrière nginx : aucune réponse n'a débordé sur le disque, donc la limite de cette zone n'a pas été éprouvée.
- Un lecteur sous environ 20 Ko/s ne reçoit pas `/v1/routes` sans compression (751 Ko) : coupé après 30 s. Compressée, la réponse fait 80 Ko.

## 8. Rejouer

`attacks/run.sh`, avec `IMG`, `PROXY_IMG`, `WEB_IMG`, `SRC` et un `ID` par pile. Résultats dans `attacks/out` et `attacks/results`. Dans les journaux, `conns` affiche HOLDS pour des essais où des connexions ont été coupées : sa règle était trop large, elle est corrigée depuis. Les tableaux ci-dessus suivent les nombres, pas ce mot.
