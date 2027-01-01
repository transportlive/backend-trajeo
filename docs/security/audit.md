# Audit de sécurité : backend Trajeo

**Date : 23 décembre 2026.** Audit défensif demandé par le propriétaire, sur une copie figée du code (branche `feature/live-bus-backend`, aucun commit). Les numéros de ligne renvoient à cette copie ; ils peuvent bouger si le code est corrigé en parallèle.

## 0. Suivi des corrections (23 décembre 2026)

Les sections 1 à 7 décrivent l'état **avant** correction. Les 27 constats ont reçu une réponse : 24 corrigés, 1 réduit sans pouvoir disparaître (F10), 2 acceptés comme l'audit le proposait, avec une limite en plus (F18, F23).

Preuves : `tests/security.rs` contient un test par constat testable (préfixe `fN_`). Quinze de ces tests et quatre tests unitaires ont été vus en échec sur le code audité ; les autres ont été écrits avec la correction. Les essais de charge ont été refaits avec le même outil sur les deux versions, limites de débit neutralisées, 512 Mo et 2 processeurs. La mémoire indiquée est la mémoire anonyme du conteneur, relevée toutes les 10 ms.

| # | État | Correction | Preuve |
|---|---|---|---|
| F1 | Corrigé | Image refusée au-delà de 64 Mo décodés, réduite avant rotation, une seule à la fois | 2 PNG 16 bits : arrêt par manque de mémoire avant ; deux réponses 415 et pic à 92 Mo après |
| F2 | Corrigé | `src/slots.rs` : la place appartient au travail, pour les cinq appelants | Test `abandoned_work_keeps_its_place`. 12 images avec clients qui coupent : 415 Mo avant, 193 après. 300 connexions coupées : 274 avant, 195 après |
| F3 | Corrigé | Par socket : 10 instantanés puis 2 par seconde, regroupés sans fermer ; 60 messages puis 10 par seconde, ensuite code 1008. Volume borné par adresse | Même attaque, 12 s : 1 826 Mo reçus avant, moins de 0,1 Mo après, sockets fermées |
| F4 | Corrigé, **non essayé avec le vrai service** | Chaque lot est indépendant ; un lot refusé est coupé jusqu'au jeton fautif ; ce qui n'est pas parti est réessayé ; jeton d'accès Expo exigé en production | Tests de `src/push.rs` contre un faux service : 248 messages sur 248 arrivent malgré deux mauvais jetons |
| F5 | Corrigé | `src/votes.rs` : les anonymes d'une adresse forment une seule source, poids total plafonné ; « complet » demande un poids de 1,5 et deux sources | `one_address_cannot_announce_a_full_bus`. Reste possible avec trois réseaux distincts, tant que personne ne contredit |
| F6 | Corrigé | Essais comptés par compte et adresse, plafond global de 100, appareils connus à part | `nobody_can_lock_the_account_of_someone_else`. Reste : une attaque depuis de nombreuses adresses peut freiner le propriétaire sur un appareil **nouveau** |
| F7 | Corrigé | `set-moderator` prend l'identifiant du compte, l'affiche, et n'agit qu'avec `--confirm` | `an_email_does_not_designate_a_moderator`, commande essayée en conteneur. Second facteur : non fait |
| F8 | Corrigé | Jeton lié à sa session, vérifiée à chaque requête ; mot de passe exigé pour supprimer le compte, changer d'adresse ou de mot de passe | `a_stolen_access_token_is_worth_little`, `a_password_change_ends_every_access_token` (deux tests) |
| F9 | Corrigé | Port lié à `127.0.0.1` ; la production refuse un réglage absent ou ambigu ; l'en-tête n'est lu que s'il vient des adresses du proxy ; `ip:port` compris ; `deploy/nginx.conf` remplace l'en-tête | `a_proxy_that_writes_the_port_is_understood`, démarrages refusés constatés, configuration essayée avec un vrai nginx et un certificat d'essai |
| F10 | **Réduit** | Avant écriture : 0,001 degré, une image toutes les 30 s, heure de l'image, retard à la minute, cap à 30 degrés. 15 min de décalage en direct. Anciens blocs réécrits | Jointure de l'audit refaite : 532 sur 532 avant, **0 sur 530** après. Mais qui a enregistré le direct et applique le même arrondi retrouve encore 502 bus sur 522. Le contrat le dit |
| F11 | Corrigé | Perte de 0,2 par jour au plus, plancher à 0,3 ; témoins de plus de 7 jours ; complices comptés une fois | `an_honest_rider_cannot_be_silenced` |
| F12 | Corrigé | Une table bornée par règle ; au-delà, seaux partagés au lieu d'un effacement ; plafond par /48 | `a_flood_of_addresses_does_not_reset_the_limits`, `a_full_table_is_bounded_and_keeps_its_limits` |
| F13 | Corrigé | Motifs « personne visible » d'abord, trois par photo à l'écran, vraie pagination, trois par réseau, décision pour toute la photo | `a_person_on_a_photo_is_seen_first` |
| F14 | Corrigé | `src/server.rs` : 15 s pour les en-têtes, 30 s pour lire une réponse, plafonds total et par adresse ; 10 s au proxy | 6 000 connexions inachevées : toutes ouvertes après 20 s avant, aucune après. 150 lecteurs lents : jamais fermés avant, tous après 15 s |
| F15 | Corrigé | Période vide si elle finit avant de commencer | `a_period_before_the_recording_is_empty`, `any_period_can_be_asked` (64 périodes extrêmes) |
| F16 | Corrigé | Un mois est publié une fois, dès le 2 du mois suivant | `the_month_in_progress_is_not_published`, `a_month_is_published_once_and_only_when_finished` |
| F17 | Corrigé | 1 Go par fichier (le plus gros du TEC en fait 500), 12 millions de lignes, 4 Mo par ligne, 5 min ; l'enfant est tué avant le serveur | Archive piégée de 6 Mo : code 137 avant, erreur claire après |
| F18 | Accepté, limité (voir `mail.md`) | 5 réponses `email_taken` par adresse, puis une toutes les 10 minutes. Disparaîtra avec l'envoi d'e-mails | `addresses_cannot_be_probed_in_series` |
| F19 | Corrigé | Export complété (fait lors des tests), appareils connus ajoutés ; courses notifiées gardées 2 jours | `the_export_holds_every_kind_of_data_kept_about_a_user` |
| F20 | Corrigé | Coordonnées : 180 jours après décision, 365 au plus ; signalements et journal : 365 jours | `personal_data_of_notices_expires`. Durées à valider avec l'AIPD |
| F21 | Corrigé | 20 photos en attente par compte ; refus sous 1 Go libre | `an_account_cannot_fill_the_disk_with_waiting_photos`. Seuil de disque non essayé |
| F22 | Corrigé | Fichiers effacés si la photo a disparu pendant le masquage ; nettoyage quotidien | `files_without_a_row_are_found`. La course elle-même n'est pas reproduite |
| F23 | Accepté | Le jeton ne peut plus apparaître dans les journaux (`Debug` masqué) | Lecture |
| F24 | Corrigé | `https://` exigé en production | `production_refuses_weak_or_ambiguous_settings` |
| F25 | Corrigé | Secret répétitif refusé ; mots de passe courants refusés | Même test, et `common_passwords` |
| F26 | Corrigé | `umask 077`, base en 0600 même si elle existait ; archive montée hors de `/data` | `the_database_is_private`, constaté sur une copie du volume réel |
| F27 | Corrigé, **CI non exécutée** | Images et actions épinglées, `cargo-deny` (`deny.toml`), analyse d'image, passage hebdomadaire, Dependabot. `chrono` et `chrono-tz` remplacés par `jiff`, sans exception | `cargo deny check` : quatre contrôles réussis |

**Sans régression, 4 000 sockets et 40 clients HTTP** (même machine, à la suite) :

| Mesure | Avant (2 passages) | Après (2 passages) |
|---|---|---|
| Mémoire au repos, pic | 85 Mo | 68 Mo |
| Mémoire, pic à 4 000 sockets | 139 et 135 Mo | 147 et 140 Mo |
| Requêtes par seconde | 11 317 et 13 274 | 13 008 et 12 769 |
| Itinéraire, médiane | 9,7 et 8,8 ms | 8,4 et 8,2 ms |
| Itinéraire, 95 % | 24,2 et 19,2 ms | 23,8 et 25,7 ms |

**Reste à faire hors du code** : licence du projet (choix du propriétaire) ; essai avec le vrai service Expo, les vrais flux et un certificat réel ; second facteur des modérateurs ; vérification des adresses e-mail ; protection de la branche `main` ; attaque répartie de grande ampleur, qui relève de l'hébergeur. Derrière Docker, une adresse IPv6 peut arriver masquée au proxy : le vérifier chez l'hébergeur, sinon ces clients partageraient leurs limites.

## 1. Conclusion (avant correction)

Le socle est sain : jetons, contrôle d'accès, SQL, chemins de fichiers, retrait des métadonnées et rotation des sessions ont résisté aux essais. **Les faiblesses concernent surtout la disponibilité et la fiabilité des signalements.**

À corriger avant toute ouverture au public :

1. deux petites images suffisent à tuer le serveur (F1) ;
2. les limites de travaux simultanés tombent quand le client coupe la connexion (F2) ;
3. quatre sockets d'une seule adresse font sortir environ 265 Mo/s (F3) ;
4. un seul jeton étranger peut priver tout le monde de notifications (F4).

F1 ne joue que si `PHOTOS_ENABLED=true`, F4 que si `PUSH_MODE=expo`. Les deux sont désactivés par défaut.

| # | Constat | Gravité | Preuve |
|---|---|---|---|
| F1 | Limite mémoire des images inopérante | Élevée | Exécutée |
| F2 | Places de calcul libérées à la déconnexion | Élevée | Exécutée |
| F3 | Aucune limite de messages sur le WebSocket | Élevée | Exécutée |
| F4 | Un jeton d'un autre projet bloque les notifications | Élevée | Exécutée contre un faux service |
| F5 | Affluence falsifiable sans compte | Moyenne | Exécutée |
| F6 | Verrouillage du compte d'autrui | Moyenne | Exécutée |
| F7 | Rôle modérateur donné à une adresse non vérifiée | Moyenne | Exécutée |
| F8 | Suppression du compte sans mot de passe, jeton valable après déconnexion | Moyenne | Exécutée |
| F9 | Adresse du client faussée par la configuration du proxy | Moyenne | Exécutée |
| F10 | Historique rattachable au direct à 100 % | Moyenne | Exécutée |
| F11 | Confiance d'un usager détruite par deux faux comptes | Moyenne | Test unitaire |
| F12 | Compteurs de débit effacés par saturation | Moyenne | Test unitaire |
| F13 | Signalements légitimes noyés | Moyenne | Exécutée |
| F14 | Connexions inachevées jamais fermées | Moyenne si exposé sans proxy | Exécutée |
| F15 à F27 | Constats faibles | Faible | Voir section 4 |

## 2. Méthode et limites

- Image construite depuis la copie, conteneurs dédiés sur `127.0.0.1`, mêmes limites que `docker-compose.yml` (512 Mo, 2 processeurs, lecture seule, sans capacité). Mode `replay` : aucun appel à l'opérateur.
- Le conteneur `bus-backend` n'a pas été touché.
- « Exécutée » : attaque menée contre un conteneur. « Test unitaire » : fonction réelle appelée directement. « Lecture » : déduit du code, non exécuté.
- **Non testé** : mode `live` et vrais flux ; vrai service Expo ; vrai proxy TLS ; attaque répartie sur de vraies adresses (les adresses étaient simulées par `X-Forwarded-For`) ; plusieurs jours d'historique ; image AMD64 (essais sur ARM64) ; application mobile ; hébergeur.

## 3. Constats élevés et moyens

### F1. Deux images tuent le serveur (élevée, si les photos sont actives)

`src/photos.rs:48-59`

`Limits::max_alloc` (80 Mo) n'est pas appliqué au tampon final : le code passe par `into_decoder` puis `DynamicImage::from_decoder`. Un PNG RGBA 16 bits de 4000 × 4000 pixels respecte la limite de pixels mais occupe 128 Mo une fois décodé, puis une copie RGB s'y ajoute.

| Envois simultanés de ce PNG | Résultat |
|---|---|
| 1 | accepté, pic à 316 Mo |
| 2 | `oom=true`, code 137 |

Deux requêtes normales suffisent, sans déconnexion. Un compte gratuit peut les envoyer.

**Impact** : arrêt complet, répétable à chaque redémarrage.

**Correctif**, après `ensure!(width.min(height) >= MIN_SIDE, ...)` :

```rust
ensure!(decoder.total_bytes() <= 64_000_000, "too many bytes once decoded");
```

Vérifié : les 12 envois reçoivent 415, pic à 116 Mo. Passer aussi `image_slots` à 1 (`src/app.rs:99`) : même corrigé, 12 JPEG ordinaires de 16 mégapixels montent à 457 Mo sur 512 avec deux places. Ajouter un test avec un PNG 16 bits.

### F2. Les places de calcul sont rendues avant la fin du travail (élevée)

`src/api/photos.rs:175-177`, `src/api/accounts.rs:88-96`, `src/api/plan.rs:50-56`, `src/api/history.rs:61-66`, `src/api/moderation.rs:113-117`

`_slot` appartient à la requête. Si le client coupe, ou après 20 secondes, la requête est abandonnée et la place rendue, mais `spawn_blocking` continue. La vraie limite devient 16 fils.

| Essai | Client qui attend | Client qui coupe |
|---|---|---|
| 12 JPEG ordinaires | pic 444 Mo, 12 × 201 | **arrêt par manque de mémoire** |
| 12 PNG unis (56 Ko) | pic 492 Mo, 12 × 201 | **arrêt par manque de mémoire** |
| 300 connexions à un compte | pic 162 Mo | pic 351 Mo |

La troisième ligne ne demande ni compte ni photos. Elle n'a pas suffi seule à arrêter le serveur. `plan` et `history` ont le même défaut (lecture, non mesuré).

**Correctif** : déclarer les sémaphores en `Arc<Semaphore>` et donner la place à la tâche.

```rust
let slot = app.image_slots.clone().acquire_owned().await?;
tokio::task::spawn_blocking(move || {
    let _slot = slot;
    save_upload(&image, &dir, &file_id)
})
```

Appliquer aux cinq endroits. Vérifié sur les photos et les mots de passe : plus d'arrêt (pics de 346 et 366 Mo), et 195 Mo au lieu de 351 pour les connexions.

### F3. Inondation par le WebSocket (élevée)

`src/api/ws.rs:170-188`

Chaque message `subscribe` renvoie un instantané complet. Rien ne limite leur nombre, et `Rule::General` ne compte que l'ouverture.

**Preuve** : 4 sockets d'une même adresse, 12 secondes, 26,7 Mo envoyés, **3 184 Mo reçus** (facteur 119, environ 265 Mo/s). 50 sockets par adresse sont permis.

**Impact** : lien réseau saturé et facture de trafic, sans compte.

**Correctif** : dans `serve`, un `subscribe` au plus toutes les 250 ms, avec une réserve de 10 ; au-delà, fermer avec le code 1008. Compter aussi les autres trames (ping compris). Le client doit regrouper les déplacements de carte. Ajouter un test.

### F4. Un jeton étranger coupe les notifications de tous (élevée, si Expo est actif)

`src/push.rs:80-101`, `src/notify.rs:203-226`

`is_expo_token` ne contrôle que la forme. Selon la documentation d'Expo, une requête qui mélange des jetons de projets différents est refusée en bloc (`PUSH_TOO_MANY_EXPERIENCE_IDS`). Une erreur sur un lot interrompt tous les suivants. Les messages sont déjà marqués comme envoyés : ils sont perdus.

**Preuve**, avec un faux service local qui applique cette règle : trois comptes sains reçoivent leurs lots. Après l'ajout d'un compte avec un jeton étranger, le premier lot est refusé, les lots suivants ne partent pas, et le journal indique `push service answered 400`. **Le comportement du vrai service n'a pas été testé.**

**Correctif** :

1. dans `ExpoSender::send`, traiter chaque lot séparément : une erreur donne `Outcome::Failed` pour ce lot, puis on continue ;
2. sur une réponse 400, couper le lot en deux et réessayer jusqu'à isoler le jeton fautif, puis le supprimer ;
3. activer la sécurité renforcée d'Expo (jeton d'accès, lu dans l'environnement).

### F5. Affluence falsifiable (moyenne)

`src/api/contributions.rs:57-95`, `src/crowding.rs:48-70`

La position du bus est publique : il suffit de la recopier pour obtenir `positionChecked: true`. `X-Device-Id` est choisi par le client, et une adresse peut voter 6 fois de suite.

**Preuve** : 6 identifiants aléatoires, une adresse, position copiée depuis `/v1/vehicles`. Résultat : niveau 3, `reports: 6`, `mixed: false`.

**Impact** : n'importe quel bus peut être annoncé complet. Le total (6 × 0,6 = 3,6) dépasse celui de trois voyageurs honnêtes connectés.

**Correctif** :

- un seul vote anonyme par réseau, course et jour : dériver l'électeur du réseau du client (HMAC avec la clé existante) au lieu de `X-Device-Id` ;
- plafonner le poids anonyme total à 0,6 par niveau dans `summarize` ;
- n'afficher « complet » qu'avec un compte ou deux réseaux distincts ; sinon, « à confirmer ».

Aucune mesure ne prouve la présence à bord : l'interface doit parler de signalements.

### F6. Verrouillage du compte d'autrui (moyenne)

`src/api/accounts.rs:198` et `:273`, `src/ratelimit.rs:36`

La limite par compte ne tient pas compte de l'adresse. **Preuve** : 5 essais erronés, puis la victime, avec le bon mot de passe et depuis une autre adresse, reçoit 429. Une requête par minute prolonge le blocage.

**Correctif** : clé `email|réseau` pour la limite actuelle, et seconde limite par compte nettement plus haute (par exemple 100, puis 60 par heure). Utiliser une règle distincte pour le changement de mot de passe d'un utilisateur déjà connecté.

### F7. Prise du rôle modérateur par une inscription anticipée (moyenne)

`src/main.rs:68-77`, `src/store/sqlite.rs:232-238`

Les adresses ne sont pas vérifiées et `set-moderator` désigne un compte par son adresse. **Preuve** : un tiers inscrit l'adresse avant la personne désignée ; la commande de l'administrateur lui donne le rôle. Il lit alors les coordonnées des plaignants et les photos en attente.

**Correctif** : accepter l'identifiant du compte (visible dans `GET /v1/me`) au lieu de l'adresse, et afficher nom et date de création avant de confirmer. À terme, vérifier les adresses et exiger un second facteur pour les modérateurs.

### F8. Pouvoir d'un jeton volé (moyenne)

`src/api/accounts.rs:238-247`, `:281-295`, `src/api/extract.rs:82-90`

**Preuve** : le jeton d'accès répond encore 200 après `logout` et après un changement de mot de passe, malgré le commentaire « a thief loses access ». Avec ce même jeton, `DELETE /v1/me` renvoie 204 sans mot de passe. La fenêtre est de 15 minutes.

**Correctif** :

- demander `currentPassword` pour `DELETE /v1/me` (mettre à jour le contrat et l'application) ;
- ajouter `users.token_version`, copié dans le jeton et comparé dans `Auth` ; l'augmenter au changement de mot de passe ;
- pour `logout`, ajouter la famille de session au jeton et vérifier qu'elle existe.

Prévoir la migration : `SCHEMA_VERSION` vaut 1 et aucune mise à niveau n'existe.

### F9. Adresse du client et proxy (moyenne)

`docker-compose.yml:7-8`, `src/config.rs:118`, `src/api/middleware.rs:19-31`

| Configuration | Résultat observé |
|---|---|
| `TRUSTED_PROXIES=1`, port joignable en direct | 400 requêtes sur 400 passent avec un en-tête inventé |
| Derrière un proxy, `TRUSTED_PROXIES=0` | toute la clientèle partage un seau (99 refus sur 200) |
| Proxy qui écrit `ip:port` | l'adresse n'est pas lue, repli sur le seau commun (180 refus sur 300) |

Le fichier compose publie le port sur toutes les interfaces.

**Correctif** :

- publier `127.0.0.1:${PORT:-8080}:8080` ;
- en production, refuser de démarrer si `TRUSTED_PROXIES` n'est pas défini explicitement ;
- accepter la forme `ip:port` (`parse::<SocketAddr>()` en second essai) et journaliser le repli ;
- faire **remplacer** l'en-tête par le proxy, et non le compléter.

### F10. L'historique se rattache au direct (moyenne, vie privée)

`src/history/recorder.rs:260-283`

Les identifiants changent à chaque réponse, mais la latitude, la longitude et l'heure à la seconde restent identiques à celles du direct.

| Essai | Résultat |
|---|---|
| Bus d'une trame d'historique retrouvés dans `/v1/vehicles`, avec leur `tripId` | **519 sur 519**, aucune ambiguïté |
| Bus reliés entre deux réponses | 516 sur 516 |
| Vitesse recalculable entre deux trames | 480 sur 516 |

La phrase du contrat « history must not let anyone follow a driver » n'est donc pas tenue. Quelqu'un qui connaît le planning peut rattacher une course passée à un chauffeur, et estimer sa vitesse. Le direct étant public, un tiers peut aussi constituer sa propre archive : le risque ne peut pas être annulé ici.

L'enchaînement des courses d'un même bus au terminus n'a pas été démontré : l'échantillon ne dure que quelques minutes.

**Correctif** : dans `query`, arrondir la position à 3 décimales (environ 100 m), remplacer l'heure du véhicule par celle de la trame, arrondir le retard à la minute. Réduire la conservation à la durée justifiée dans l'AIPD. Corriger le contrat et l'information aux chauffeurs. L'arrondi réduit la précision, il n'anonymise pas.

### F11. Confiance et points manipulables (moyenne)

`src/progress.rs:56-104`

**Preuve** : deux faux comptes contredisent un usager honnête sur 5 courses. Il perd 1,00 de confiance, donc tout son poids ; les faux comptes gagnent chacun 0,25 et 5 points. Le niveau affiché étant public, un second compte peut aussi le recopier pour « confirmer ».

**Correctif** : limiter la perte à 0,2 par jour et par usager, avec un plancher de 0,3 ; ne compter que des comptes de plus de 7 jours ; ignorer un groupe de comptes qui se confirment souvent entre eux. Les points n'ont pas de valeur, l'enjeu est la fiabilité.

### F12. Saturation du limiteur (moyenne)

`src/ratelimit.rs:96-103`

À 200 000 entrées récentes, tout est effacé, y compris la limite par compte. **Preuve** : 200 101 clés ajoutées en 33 ms, le compte bloqué redevient attaquable. Un bloc IPv6 /48 contient 65 536 réseaux /64, et 400 requêtes sur 400 passent en changeant de /64. Le nombre de requêtes nécessaire rend l'attaque visible.

**Correctif** : une table par règle, afin que `General` n'efface jamais `Account` ni `Credentials` ; retirer d'abord les seaux pleins, puis les plus anciens ; ajouter un plafond par /48.

### F13. Signalements légitimes noyés (moyenne, si les photos sont actives)

`src/api/photos.rs:262-309`, `src/api/moderation.rs:137-150`, `src/store/sqlite.rs:576-579`

La file montre les 100 plus anciens, sans page suivante. **Preuve** : après 100 faux signalements (adresses simulées), un signalement « On me voit » n'apparaît pas. Risque de manquer une obligation du DSA (article 16).

**Correctif** : vraie pagination ; regrouper par photo ; priorité au motif « personne visible » ; plafond de signalements ouverts par photo et par réseau.

### F14. Connexions inachevées (moyenne si exposé sans proxy)

`src/main.rs:145`

Aucun délai de lecture des en-têtes ni plafond de connexions. **Preuve** : 6 000 connexions sans fin d'en-tête, toutes ouvertes après 35 secondes, mémoire de 90 à 241 Mo. Le service répondait encore. Par extrapolation, environ 16 000 connexions atteindraient la limite.

**Correctif** : proxy avec délai d'en-têtes de 10 secondes et plafond par adresse, port fermé au public. Dans le code, `hyper-util` avec `header_read_timeout` et un sémaphore de connexions.

## 4. Constats faibles

| # | Emplacement | Constat et preuve | Correctif |
|---|---|---|---|
| F15 | `src/history/recorder.rs:202`, `src/api/history.rs:60` | `GET /v1/history?from=0&to=0` provoque un `panic` (500) dès qu'un bloc existe. Le serveur survit. Exécuté. | Après la ligne 60 : renvoyer un corps vide si `query.from > query.to`. |
| F16 | `src/open.rs:125-146` | Le mois en cours est republié toutes les 10 minutes : la différence entre deux versions révèle un passage isolé (retard réel 900 s, retrouvé 895 s). Test unitaire. | Ne publier que les mois terminés, ou une fois par jour avec au moins 5 nouveaux passages par cellule. |
| F17 | `src/gtfs/build.rs:42-53`, `src/feed/live.rs:206-216` | Archive de 1,5 Mo contenant 1,5 Go : conversion tuée (code 137). Même groupe mémoire que le serveur en production. Exige un opérateur compromis. Exécuté. | `file.take(600 Mo)` par entrée, erreur si dépassé, plafond par champ CSV, délai de 5 minutes sur l'enfant. |
| F18 | `src/api/accounts.rs:169-173` | `email_taken` révèle qu'une adresse a un compte. Exécuté. | Accepté tant qu'il n'y a pas d'envoi d'e-mails ; ensuite, réponse identique et message à l'adresse. |
| F19 | `src/api/accounts.rs:508-553` | L'export omet la date de dernière activité, les sessions, `sent_notifications` (lignes et courses sur 60 jours) et `confirmations`. | Les ajouter, en désignant l'autre personne par « un autre usager ». Garder `sent_notifications` 2 jours pour les courses. |
| F20 | `src/store/sqlite.rs:663-666` | Coordonnées d'un signalement non traité et texte d'explication gardés sans limite ; `moderation_log` aussi. Lecture. | Fixer une durée pour chacun et l'appliquer dans `purge`. |
| F21 | `src/api/photos.rs:127-205` | Aucun plafond de photos en attente : jusqu'à 720 envois par jour et par compte. Débit limité, volume non. | 20 photos en attente par compte et arrêt des envois sous un seuil d'espace libre. |
| F22 | `src/api/moderation.rs:111-118`, `src/photos.rs:102-125` | Si l'auteur supprime sa photo pendant le masquage, les fichiers peuvent être réécrits et rester orphelins, sans être publics. Lecture. | Si `decide_photo` renvoie `false`, supprimer les fichiers quand la ligne n'existe plus ; nettoyage quotidien. |
| F23 | `src/store/sqlite.rs:371-379` | Qui connaît un jeton de notification le rattache à son compte. Exécuté. Le jeton n'est pas devinable. | Accepté ; ne jamais journaliser ces jetons. |
| F24 | `src/config.rs:110`, `:125` | `UPSTREAM_URL` et `PUSH_URL` acceptent `http://` : la clé partirait en clair. | Exiger `https://` en production. |
| F25 | `src/config.rs:153`, `src/api/accounts.rs:75-86` | `JWT_SECRET` n'est jugé que sur sa longueur ; `password123` est accepté (exécuté). | Refuser un secret répétitif ; liste locale de mots de passe courants. |
| F26 | `src/store/sqlite.rs:25-32`, `docker-compose.yml:23` | `bus.db` en 0644. Le montage de `static.zip` crée `/data/gtfs` pour `root` : en mode `live`, la mise à jour des horaires ne pourra pas y écrire (propriétaire constaté, échec déduit). | `umask 077` au démarrage ; ne pas monter ce fichier en production. |
| F27 | `.github/workflows/ci.yml`, `Dockerfile:2` et `:14` | Actions et images désignées par une étiquette mobile ; aucun contrôle des dépendances. | Épingler par empreinte ; ajouter `cargo deny check` et une analyse de l'image. |

**Dépendances.** `cargo audit` sur 330 paquets : **aucune vulnérabilité connue**, deux avertissements, `chrono` (RUSTSEC-2026-0543) et `chrono-tz` (RUSTSEC-2026-0555), non maintenus et sans version corrigée. Prévoir un passage à `jiff` ; ce n'est pas urgent. Licences : toutes permissives dans la liste testée ; seul le projet n'en déclare pas (`license` absent de `Cargo.toml`).

## 5. Contrôlé et jugé sain

**Comptes**
- Argon2id à 19 Mio, 2 passes : minimum OWASP. Temps de réponse médian de 34 ms pour un compte existant et 36 ms pour un compte inconnu : pas d'écart exploitable.
- Jetons `alg: none`, signature vide, contenu modifié et clés triviales : tous refusés. Algorithme fixé, `exp`, `iss` et `sub` exigés.
- 20 rafraîchissements simultanés du même jeton : un seul réussit, puis toute la session est révoquée. Jetons stockés hachés.
- Rôle lu en base à chaque requête : retrait immédiat. Champs `role`, `trust` et `email` ignorés dans `PATCH /v1/me`.

**Accès**
- Favoris, appareils, photos et export d'autrui inaccessibles. Les cinq routes de modération renvoient 403 à un utilisateur et 401 sans compte.
- Photos en attente : 404 à l'adresse publique, même pour leur auteur.
- Numéro de signalement : 128 bits aléatoires, réponse sans coordonnées.

**Entrées**
- Requêtes SQL toutes paramétrées. Traversées de chemin, octet nul et retour à la ligne : refusés.
- JSON profond ou trop grand, `bbox` infinie ou inversée, dates extrêmes : 400 ou 413.
- Onze trames WebSocket malformées : connexion fermée, serveur intact.
- Coûts mesurés : recherche 2 ms, itinéraire 12 à 30 ms, réponse la plus lourde 231 Ko en 2 ms.

**Photos**
- EXIF, GPS, commentaire et contenu ajouté après l'image : absents du fichier stocké. Type déduit du contenu, nom de fichier du client ignoré.
- JPEG à 2 000 passes : refusé en 40 ms.

**Flux et réseau**
- Aucune adresse fournie par un utilisateur n'est appelée : pas de SSRF trouvée. TLS vérifié, redirections refusées, flux limités à 32 Mo après décompression.
- CORS limité à la liste, sans cookies. En-têtes de sécurité présents, y compris sur les erreurs.

**Vie privée et déploiement**
- Journaux : ni adresse e-mail, ni jeton, ni mot de passe après toute la campagne ; adresses tronquées, chemins sans paramètres.
- Identifiants du direct aléatoires, un par course et par jour.
- Image sans interpréteur de commandes, utilisateur 65532, lecture seule, aucune capacité. Aucun secret dans le dépôt ni dans les couches de l'image. CI en lecture seule.

## 6. Modèle de menace

**À protéger** : disponibilité de la carte ; comptes et favoris (ils révèlent domicile et horaires) ; coordonnées des plaignants ; photos non validées ; clé de l'opérateur et secret des jetons ; vie privée des chauffeurs ; fiabilité des signalements.

| Acteur | Moyens | Vise | Défense actuelle | Reste à traiter |
|---|---|---|---|---|
| Anonyme | Requêtes, sockets, bloc IPv6 | Panne, coût réseau | Seaux par adresse, limites de taille | F2, F3, F12, F14 |
| Farceur | Faux signalements | Tromper les voyageurs | Contrôle de position, poids réduit | F5, F11 |
| Titulaire d'un compte gratuit | Images, jetons | Panne, notifications | Quotas, réencodage | F1, F4, F21 |
| Proche ou harceleur | Adresse e-mail de la victime | Blocage, habitudes | Accès strict par compte | F6, F8 |
| Faux modérateur | Inscription anticipée | Coordonnées, photos | Rôle donné à la main | F7 |
| Observateur des chauffeurs | Direct, historique, planning | Parcours, vitesse | Identifiants aléatoires, vitesse absente | F10, F16 |
| Opérateur ou service tiers compromis | Flux, archive, réponses | Panne, fausses données | TLS, tailles, contrôle du nouvel horaire | F17 |
| Chaîne de construction | Dépendance, action, image | Code ou secrets | Versions verrouillées, CI limitée | F27 |

**Frontières de confiance** : Internet vers le proxy ; proxy vers le serveur (seul le proxy peut fixer l'adresse du client) ; serveur vers l'opérateur et Expo ; administrateur vers le conteneur, où l'accès à Docker équivaut à tous les droits.

**Risques acceptés à consigner** : le direct public permet à un tiers d'archiver ; la présence à bord ne se prouve pas ; une attaque répartie de grande ampleur relève de l'hébergeur.

## 7. Liste de contrôle du déploiement

**Avant l'ouverture**
- [x] F1 à F4 corrigés et testés, y compris avec des clients qui coupent (F4 contre un faux service).
- [ ] `APP_ENV=production` et `FEED_MODE=live` vérifiés dans `/v1/config`.
- [ ] `JWT_SECRET` produit par `openssl rand -base64 48`, propre à chaque environnement, dans un gestionnaire de secrets.
- [ ] `PHOTOS_ENABLED=false` tant qu'aucun modérateur n'est désigné.
- [ ] `PUSH_MODE=log` tant que F4 n'a pas été essayé avec le vrai service.

**Réseau**
- [ ] Port 8080 lié à `127.0.0.1` ou à un réseau Docker privé.
- [ ] TLS 1.2 au minimum au proxy, renouvellement automatique, redirection de HTTP vers HTTPS.
- [ ] Proxy qui **remplace** `X-Forwarded-For` par l'adresse seule ; `TRUSTED_PROXIES` égal au nombre réel de proxys, vérifié avec un en-tête inventé.
- [ ] Délai d'en-têtes de 10 s, plafond de connexions et de débit par adresse, corps limité à 6 Mo.
- [ ] `/readyz` réservé à la supervision : il indique le nombre de sockets.
- [ ] Journaux du proxy sans paramètres d'URL : `bbox` révèle la zone regardée.
- [ ] Sorties limitées à l'opérateur et à Expo.

**Conteneur et données**
- [ ] Conserver lecture seule, `cap_drop: ALL`, `no-new-privileges`, limites de mémoire et de processus.
- [ ] Image désignée par empreinte ; reconstruction mensuelle.
- [ ] Volume chiffré ; sauvegarde chiffrée, durée limitée, restauration essayée. Les suppressions de comptes doivent être rejouées après une restauration.
- [ ] Accès à l'hôte Docker réservé, authentification forte.

**Exploitation**
- [ ] Alertes : redémarrages, mémoire au-delà de 80 %, réponses 429 et 500, trafic sortant, âge du flux, espace disque.
- [ ] Procédures écrites : fuite de la clé de l'opérateur ; changement de `JWT_SECRET` (les jetons d'accès tombent, les sessions restent) ; violation de données, notification à l'APD sous 72 heures.
- [ ] `cargo deny check` à chaque demande de fusion et chaque semaine ; mises à jour automatisées.
- [ ] Branche `main` protégée, relecture obligatoire.
- [ ] Nouvel essai de sécurité en mode `live`, avec le vrai proxy.
