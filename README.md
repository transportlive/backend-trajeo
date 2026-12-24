# Navibee : backend

Serveur de la carte des bus en temps réel de Wallonie : positions, passages, itinéraires, retour dans le passé, comptes, favoris, notifications, affluence, photos et données ouvertes. Un seul binaire Rust, un fichier SQLite, aucun autre service.

Application indépendante, sans lien avec LETEC. Données : LETEC, open data, CC BY 4.0.

## Démarrer

Il faut Docker, et des données dans `data/` (ignoré par git) :

- `data/gtfs/static.zip` : l'archive GTFS ;
- `data/replay/` : les échantillons enregistrés (`vehicles-*.json`, `trip-updates-*.json`, `alerts-*.json`).

- `data/addresses/addresses.idx`, facultatif : l'index des adresses (voir « Exploiter »). Sans lui, la recherche d'adresse répond 503 et le reste fonctionne.

```sh
docker compose up -d --build
curl http://localhost:8080/readyz
```

Au premier démarrage, le serveur convertit l'archive GTFS en un fichier compact (quelques secondes).

Le mode par défaut, `replay`, rejoue les échantillons en boucle et n'appelle jamais l'opérateur. L'horloge du service est alors celle de l'enregistrement : l'application lit l'heure dans l'en-tête `X-Service-Time`.

## Passer en direct

Copier `.env.example` vers `.env`, puis remplir :

- `FEED_MODE=live` et `BMC_PARTNER_KEY` (clé Belgian Mobility ; sans clé, le quota de 100 requêtes par jour ne suffit pas) ;
- `APP_ENV=production` et `JWT_SECRET` (au moins 32 caractères aléatoires).

En production, le serveur refuse de démarrer sans ces deux secrets, avec un secret répétitif, avec une adresse amont en `http://`, ou si `TRUSTED_PROXIES` n'est pas indiqué.

Le dossier `deploy/` contient une installation prête à adapter : nginx (TLS, délais d'en-têtes, plafonds par adresse, journaux sans paramètres, envois en cours sur un volume) et un fichier compose où seul le proxy est publié. Les erreurs critiques de nginx, rares, gardent une adresse IP entière : effacer ces journaux après 7 jours au plus. Remplacer `bus.example.org`, placer le certificat dans un dossier lisible par l'utilisateur 101, puis :

```sh
TLS_DIR=/chemin/du/certificat docker compose -f deploy/docker-compose.production.yml up -d --build
```

Sans archive GTFS fournie, le mode direct télécharge la première. Un seul serveur doit interroger l'opérateur par déploiement.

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
| `src/gtfs` | horaires compacts : construction, fichier, jours de service, recherche |
| `src/feed` | lecture des flux, en direct ou rejoués |
| `src/live` | état du réseau, retards estimés, trames binaires |
| `src/plan` | itinéraires (RAPTOR) |
| `src/history` | blocs de 15 minutes compressés, et leur index par lieu pour les zones |
| `src/stats` | statistiques par ligne, arrêt et heure ; tableaux de bord |
| `src/addresses` | recherche d'adresses dans un index local |
| `examples` | générateur d'historique de démonstration, absent de l'image |
| `src/store` | données des utilisateurs (SQLite) |
| `src/api` | routes HTTP et WebSocket |

## Exploiter

```sh
docker exec bus-backend /bus-backend set-moderator IDENTIFIANT            # affiche le compte
docker exec bus-backend /bus-backend set-moderator IDENTIFIANT --confirm
docker exec bus-backend /bus-backend set-moderator IDENTIFIANT --revoke --confirm
```

L'identifiant est celui de `GET /v1/me`, communiqué par la personne elle-même : les adresses e-mail ne sont pas vérifiées, n'importe qui peut donc avoir inscrit la sienne avant elle.

- Adresses : `scripts/update_addresses.sh data/addresses` télécharge le registre BeSt Address (CC BY 4.0) et remplace l'index ; le serveur ouvre le nouveau fichier sans redémarrer. À lancer une fois par semaine. Les recherches ne quittent jamais le serveur et ne sont pas journalisées.
- Statistiques : fichiers par jour pendant `HISTORY_DAYS`, puis regroupés par mois, sans les cases de moins de 5 passages, et gardés 25 mois. Compter environ 7 Mo par jour gardé 30 jours (mesuré sur des données synthétiques) ; les mois regroupés pèsent bien moins.
- Démonstration : en mode `replay`, tout ce qui est enregistré va dans `/data/demo`, à part des vraies mesures, et l'API répond `demo: true`. `scripts/demo_history.sh` fabrique 30 jours d'historique synthétique à copier dans ce dossier.
- Photos : désactivées tant que `PHOTOS_ENABLED` vaut `false`. Ne les activer qu'avec un modérateur désigné. **Rien ne détecte les visages ni les plaques** : le modérateur doit les masquer (rectangles `blur` de la décision) ou refuser la photo.
- Notifications : `PUSH_MODE=log` n'envoie rien. `expo` passe par le service d'Expo et demande `EXPO_ACCESS_TOKEN` et `EXPO_PROJECT` ; activer aussi la sécurité renforcée dans le projet Expo.
- Conservation : historique des positions 30 jours (`HISTORY_DAYS`), arrondies, sans vitesse ni identifiant stable, servies avec 15 minutes de retard en direct. Elles ne sont pas anonymes : voir « Time travel » dans le contrat. La purge est automatique. Le film du passé (replay du réseau et film d'un cercle) est coupé par défaut, `HISTORY_FILM=none`, par décision du propriétaire du 24 décembre 2026 ; les statistiques restent. `general` ne rallume que le replay du réseau, `all` rallume les deux : à ne faire qu'après l'analyse d'impact, voir `docs/legal/review.md`, section 3.
- Tickets : liens et tarifs dans `config/tickets.json`, remplaçables par `TICKETS_FILE`. Le service ne vend rien.
- Port 8080 : publié sur cette machine seulement. Pour un téléphone du même réseau, démarrer avec `BIND_ADDRESS=0.0.0.0`.
- Sauvegarde : le volume `bus-data` contient la base `bus.db`, l'historique et les photos.

## Limites connues

- Pas de vérification de l'adresse e-mail ni de réinitialisation du mot de passe : il faut un service d'envoi d'e-mails.
- La marche est estimée à vol d'oiseau × 1,3.
- Les retards calculés d'après la position s'écartent de ceux de l'opérateur (médiane 15 s plus tôt, de 3 min 30 plus tôt à 3 min 9 plus tard pour 90 % des bus de l'échantillon).
- En mode `replay`, l'horloge n'atteint jamais le lendemain : les points ne sont donc pas attribués.
