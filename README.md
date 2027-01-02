# Trajeo : backend

Serveur de la carte en temps réel des bus, trams, métros et trains de Belgique (TEC, STIB, De Lijn, SNCB) : positions, passages, itinéraires, retour dans le passé, comptes, favoris, notifications, affluence, photos et données ouvertes. Un seul binaire Rust, un fichier SQLite, aucun autre service.

Application indépendante, sans lien avec les opérateurs. Données : LETEC, STIB-MIVB, De Lijn, SNCB-NMBS et Infrabel, open data ; les mentions exactes sont dans `attributions` de `GET /v1/config`.

## Démarrer

Il faut Docker, et des données dans `data/` (ignoré par git) :

- `data/carriers/<id>/gtfs.zip` : l'archive GTFS de chaque opérateur (`tec`, `stib`, `delijn`, `sncb`) ;
- `data/carriers/<id>/replay/` : ses échantillons enregistrés, et `data/carriers/recording-log.txt`, l'heure de chacun. Les quatre réseaux sont rejoués ensemble.

Un opérateur sans archive, ou dont l'archive est abîmée, est laissé de côté ; les autres fonctionnent.

- `data/addresses/addresses.idx`, facultatif : l'index des adresses (voir « Exploiter »). Sans lui, la recherche d'adresse répond 503 et le reste fonctionne.

```sh
docker compose up -d --build
curl http://localhost:8080/readyz
```

Au premier démarrage, le serveur convertit chaque archive en un fichier compact, puis les réunit : une dizaine de secondes pour les quatre.

Le mode par défaut, `replay`, rejoue les échantillons en boucle et n'appelle jamais l'opérateur. L'horloge du service est alors celle de l'enregistrement : l'application lit l'heure dans l'en-tête `X-Service-Time`.

## Passer en direct

Copier `.env.example` vers `.env`, puis remplir :

- `FEED_MODE=live` ;
- `BMC_PARTNER_KEY`, la clé gratuite de Belgian Mobility. **Sans clé, le serveur démarre aussi**, avec 95 requêtes par jour : les positions ne s'affichent que quelques minutes à la fois, quand quelqu'un regarde, et l'horaire théorique le reste du temps ;
- `LIVE_REFRESH_SECONDS`, de 1 à 300, 5 par défaut : temps minimal entre deux demandes de positions. Le TEC publie toutes les 15 secondes environ et le serveur demande juste après : descendre à 1 ne gagne qu'une seconde au plus. `FEED_REFRESH_SECONDS` règle les autres flux un par un ;
- `DAILY_REQUESTS`, plafond du jour pour tous les opérateurs, jamais dépassé (11 500 avec une clé) ;
- `APP_ENV=production` et `JWT_SECRET` (au moins 32 caractères aléatoires).

Contact : contact@trajeo.be. En production, le serveur refuse de démarrer sans `JWT_SECRET`, avec un secret répétitif, avec une adresse amont en `http://`, ou si `TRUSTED_PROXIES` n'est pas indiqué.

Le dossier `deploy/` contient une installation prête à adapter : nginx (TLS, délais d'en-têtes, plafonds par adresse, journaux sans paramètres, envois en cours sur un volume) et un fichier compose où seul le proxy est publié. Les erreurs critiques de nginx, rares, gardent une adresse IP entière : effacer ces journaux après 7 jours au plus. Le site et l'API ont une seule adresse, `https://trajeo.be` et `https://trajeo.be/api/v1` : changer ce nom dans `deploy/nginx.conf` pour un autre site. Les réglages de l'éditeur vont dans `web.env`, ignoré par git. Placer le certificat dans un dossier lisible par l'utilisateur 101, puis :

```sh
TLS_DIR=/chemin/du/certificat WEB_IMAGE=image-de-l-app SITE_URL=https://trajeo.be \
  API_URL=https://trajeo.be/api docker compose -f deploy/docker-compose.production.yml up -d --build
```

Sans archive GTFS fournie, le mode direct télécharge la première. Un seul serveur doit interroger la plateforme par déploiement.

Les autres réglages sont décrits dans `.env.example`.

## Développer

Rust n'est pas nécessaire sur la machine :

```sh
docker build -t bus-dev -f scripts/dev.Dockerfile scripts
scripts/dev.sh cargo test
scripts/dev.sh cargo fmt
scripts/dev.sh cargo clippy --all-targets -- -D warnings
scripts/dev.sh cargo deny check
```

Le contrat de l'API est dans `docs/api-contract.md` : le modifier avant le code. `GET /v1/openapi.json` liste les opérations.

| Dossier | Rôle |
|---|---|
| `src/core` | fondations : configuration, horloge, HTTP, base de données, limites |
| `src/carriers` | un dossier par opérateur ; lecture des flux, budget de requêtes, fusion des réseaux, positions estimées |
| `src/timetable` | horaires compacts : construction, fichier, jours de service |
| `src/modules` | un dossier par fonction (`vehicles`, `network`, `planner`, `history`, `accounts`...) |
| `examples` | générateur d'historique de démonstration, absent de l'image |

Chaque module a les mêmes cinq fichiers : `model`, `dto`, `response`, `service`, `controller`. Aucun fichier ne dépasse 500 lignes. `tests/structure.rs` vérifie ces règles, décrites dans `docs/architecture.md`.

**Ajouter un opérateur** : un dossier dans `src/carriers/` (son identité, ses flux, la lecture de ses formats) et une ligne dans la liste `ALL` de `src/carriers/mod.rs`. `tests/carriers.rs` le montre avec un opérateur inventé.

`tests/real_network.rs` utilise les vraies archives de `data/carriers` ; sans elles, il ne vérifie rien.

## Exploiter

```sh
docker exec bus-backend /bus-backend set-moderator IDENTIFIANT            # affiche le compte
docker exec bus-backend /bus-backend set-moderator IDENTIFIANT --confirm
docker exec bus-backend /bus-backend set-moderator IDENTIFIANT --revoke --confirm
docker exec bus-backend /bus-backend set-admin IDENTIFIANT                # affiche le compte
docker exec bus-backend /bus-backend set-admin IDENTIFIANT --confirm      # le premier administrateur
docker exec bus-backend /bus-backend contributions list new              # demandes de participation
docker exec bus-backend /bus-backend contributions export > demandes.jsonl
docker exec bus-backend /bus-backend contributions delete IDENTIFIANT
```

L'identifiant est celui de `GET /v1/me`, communiqué par la personne elle-même : une adresse e-mail non confirmée ne prouve rien, n'importe qui peut avoir inscrit la sienne avant elle.

- Comptes : quatre types, `user` (tous les comptes existants), `merchant`, `administration` et `admin`. Le premier administrateur se crée avec `set-admin`, sur un compte déjà inscrit dans l'app : il n'existe ni compte par défaut ni réglage pour cela. Les suivants aussi, l'app ne propose pas ce type. `--revoke --confirm` le retire, sauf au dernier. `set-moderator` reste à part : un administrateur ne modère pas les photos sans lui. Une suspension arrête tout de suite sessions, jetons d'API et écrans.
- Demandes d'administrations : elles attendent dans l'app, page « Administration de l'app ». Une adresse confirmée prouve seulement que la personne lit cette boîte : contacter l'organisation par une adresse trouvée ailleurs avant d'accepter. Avec les e-mails, la réponse part à l'adresse du compte et les administrateurs reçoivent un rappel par jour au plus.
- Conservation de ces données : journal des administrateurs 365 jours, totaux d'utilisation 731 jours, demandes 180 jours, liens d'affichage et télévisions inutilisés 365 jours, télévisions jamais allumées après connexion 1 jour, codes de connexion 10 minutes en mémoire seulement. La purge est automatique.
- Adresses : `scripts/update_addresses.sh data/addresses` télécharge le registre BeSt Address (CC BY 4.0) et remplace l'index ; le serveur ouvre le nouveau fichier sans redémarrer. À lancer une fois par semaine. Les recherches ne quittent jamais le serveur et ne sont pas journalisées.
- Statistiques : fichiers par jour pendant `HISTORY_DAYS`, puis regroupés par mois, sans les cases de moins de 5 passages, et gardés 25 mois. Compter au plus 6 Mo par jour avec les trois opérateurs qui publient des retards, gardés 30 jours (mesuré sur des données synthétiques où chaque course est mesurée), dont 3 Mo pour le TEC ; les mois regroupés pèsent bien moins.
- Démonstration : en mode `replay`, tout ce qui est enregistré va dans `/data/demo`, à part des vraies mesures, et l'API répond `demo: true`. `scripts/demo_history.sh` fabrique 30 jours d'historique synthétique à copier dans ce dossier.
- Trafic vu des bus (bêta) : `TRAFFIC_ENABLED=false` par défaut. Mettre `learn` environ trois semaines pour apprendre la vitesse habituelle des rues, puis `true` pour l'afficher. Voir `docs/traffic.md`.
- Photos : désactivées tant que `PHOTOS_ENABLED` vaut `false`. Ne les activer qu'avec un modérateur désigné. **Rien ne détecte les visages ni les plaques** : le modérateur doit les masquer (rectangles `blur` de la décision) ou refuser la photo.
- Demandes de participation : `CONTRIBUTIONS_ENABLED=true` et `PROJECT_URL` ouvrent le formulaire du site du projet. Elles se lisent dans l'app (rôle modérateur) ou avec la commande ci-dessus. Le fichier exporté contient des données personnelles : à effacer après usage. Suppression automatique après 6 mois sans réponse, 12 mois après la réponse.
- Notifications : `PUSH_MODE=log` n'envoie rien. `expo` passe par le service d'Expo et demande `EXPO_ACCESS_TOKEN` et `EXPO_PROJECT` ; activer aussi la sécurité renforcée dans le projet Expo.
- E-mails : `MAIL_MODE=off` par défaut. `smtp` envoie les liens de mot de passe oublié et de confirmation, les avis et les réponses. Réglages, DNS et vérifications : `docs/mail.md`.
- Notifications dans les navigateurs : `docker run --rm bus-backend new-web-push-key` affiche une ligne à copier dans `.env` (`WEB_PUSH_PRIVATE_KEY`, un secret, à ne plus changer) ; ajouter `WEB_PUSH_CONTACT` (`mailto:` ou `https:`), transmis à Google, Mozilla, Apple et Microsoft. Sans clé, le site n'en propose pas. Indépendant de `PUSH_MODE`.
- « Votre bus ne roule pas » : rien à régler. L'alerte ne part que si le transporteur annonce la suppression ; la STIB ne le fait pas. Les flux doivent être lus même quand personne ne regarde : avec la seule clé anonyme du portail, ils se reposent et les alertes se taisent.
- Conservation : historique des positions 30 jours (`HISTORY_DAYS`), arrondies, sans vitesse ni identifiant stable, servies avec 15 minutes de retard en direct. Elles ne sont pas anonymes : voir « Time travel » dans le contrat. La purge est automatique. Le film du passé (replay du réseau et film d'un cercle) est coupé par défaut, `HISTORY_FILM=none`, par décision du propriétaire du 24 décembre 2026 ; les statistiques restent. `general` ne rallume que le replay du réseau, `all` rallume les deux : à ne faire qu'après l'analyse d'impact, voir `docs/legal/review.md`, section 3.
- Tickets : pour le TEC, liens et tarifs vérifiés de `config/`, remplaçables par `<CARRIERS_DIR>/<id>/tickets.json`. Pour les autres, seulement le site officiel donné dans leurs données. Le service ne vend rien.
- Port 8080 : publié sur cette machine seulement. Pour un téléphone du même réseau, démarrer avec `BIND_ADDRESS=0.0.0.0`.
- Sauvegarde : le volume `bus-data` contient la base `bus.db`, l'historique et les photos. Avec eux, `detours/current.json`, `detours/habits.zst` et `traffic/references.bin` évitent de réapprendre les habitudes des lignes et les vitesses usuelles.
- **Avant chaque mise à jour, copier `bus.db`** (service arrêté, avec `bus.db-wal` s'il existe). La base est convertie au premier démarrage, et l'ancienne version refuse ensuite de l'ouvrir : sans copie, pas de retour en arrière.

## Tests, fusion et publication (GitHub)

| Workflow | Quand | Ce qu'il fait |
|---|---|---|
| `ci.yml` | chaque branche et chaque pull request vers `main` | format, clippy, tests, dépendances, image et ses failles connues, recherche de secrets ; le contrôle `CI passed` les résume |
| `merge.yml` | étiquette `merge` posée sur une pull request, ou fin de CI | fusionne dans `main` si l'étiquette est là **et** si `CI passed` est vert |
| `publish.yml` | nouveau commit sur `main`, ou étiquette de version `v1.2.3` | refait tous les contrôles, construit pour amd64 et arm64, publie sur Docker Hub |

Noms publiés : `edge` et `sha-…` depuis `main`, `1.2.3` et `1.2` depuis une version. Jamais `latest`. L'image ne contient que le programme : ni horaires, ni clé, ni donnée d'usager.

À régler une fois dans GitHub :

1. Settings > Environments : créer `docker-hub`, limité à la branche `main` et aux étiquettes `v*`. Y mettre les variables `DOCKERHUB_IMAGE` (par exemple `compte/trajeo-backend`) et `DOCKERHUB_USERNAME`, et le secret `DOCKERHUB_TOKEN`, un jeton d'accès Docker Hub limité à la lecture et à l'écriture. Jamais dans un fichier.
2. Settings > Rules : protéger `main` (pull request obligatoire, contrôle `CI passed` exigé, pas de push direct) et interdire tout push sur `latest`.
3. Dans Docker Hub : créer le dépôt en public.

## Limites connues

- Sans `MAIL_MODE=smtp`, pas de confirmation d'adresse ni de mot de passe oublié. Une boîte pleine ou un message classé indésirable n'est pas signalé : le service ne lit pas les retours.
- Dépôts : les données ouvertes ne relient aucune ligne ni aucun véhicule à un dépôt. Sur une vigie, un dépôt est un lieu nommé, un rayon et les lignes choisies par la personne.
- La marche est estimée à vol d'oiseau × 1,3, aussi entre deux opérateurs. Les temps de marche que la SNCB donne entre deux gares voisines ne sont pas utilisés : presque tous valent 4 minutes, la marge déjà comptée avec un train, en plus de la marche.
- De Lijn et la SNCB ne publient pas de positions : elles sont estimées d'après l'horaire et le dernier retard connu, et signalées comme telles. Les trains suivent les voies publiées par Infrabel (CC0), par le chemin le plus court entre leurs gares, et une ligne droite au-delà de la frontière.
- La part observée des statistiques (`observedShare`) est commune à tous les opérateurs : si un seul se tait, elle ne baisse pas. Les statistiques du réseau, elles, la comptent par opérateur.
- Les retards calculés d'après la position s'écartent de ceux de l'opérateur (médiane 15 s plus tôt, de 3 min 30 plus tôt à 3 min 9 plus tard pour 90 % des bus de l'échantillon).
- En mode `replay`, l'horloge n'atteint jamais le lendemain : les points ne sont donc pas attribués.

## Licence

Code : [AGPL-3.0](LICENSE). Qui modifie ce code et l'offre en ligne doit publier ses changements. Elle ne couvre ni le nom Trajeo, ni l'abeille, ni les données des transporteurs.
