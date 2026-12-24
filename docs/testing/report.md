# Rapport de test : backend Navibee

**Date : 23 décembre 2026.** Tests indépendants sur la branche `feature/live-bus-backend` (aucun commit), puis correction des défauts prouvés. L'API de l'opérateur n'a jamais été appelée : flux enregistrés et faux opérateur local.

## 1. Conclusion

Les horaires, arrêts, calendriers et annulations servis correspondent aux données brutes. **Douze défauts ont été prouvés et corrigés**, dont quatre graves. La campagne a été close avant la fin du plan : la section 7 liste ce qui n'a pas été testé.

État final : 142 tests réussis (126 au départ), `cargo fmt` et `clippy -D warnings` sans remarque.

**Suite, même jour** : après la correction de l'audit de sécurité, 203 tests réussis. Le cas non résolu de la section 4 est expliqué et corrigé, ainsi que l'archive abîmée retéléchargée chaque heure, la plage de notification de durée nulle et l'arrêt sauté non annoncé. Voir la section 8.

## 2. Défauts corrigés

Sauf mention contraire, chaque défaut a un test automatique, vu en échec avant la correction.

| # | Défaut | Gravité | Correction |
|---|---|---|---|
| 1 | Bus affecté à une course non commencée jugé déjà parti ou très en avance : premier arrêt masqué dans 1 050 relevés sur 2 761 (66 courses sur 144) | Élevée | Avant l'heure de départ, retard 0 et premier arrêt à venir, sauf si le bus est vraiment parti. Reste 64 relevés, 10 courses |
| 2 | Avec le `docker-compose.yml` fourni, l'horaire ne se mettait jamais à jour (`Permission denied` : dossier `gtfs` créé par Docker pour root) | Élevée | Téléchargement dans `/data/update`. Prouvé en conteneur, **sans test automatique** |
| 3 | Réponse 200 contenant une erreur JSON, ou `{}` : la carte se vidait | Élevée | Flux sans en-tête refusé ; copie plus ancienne ignorée (test ajouté après coup, non vu en échec) |
| 4 | Flux qui répond puis se tait : tous les flux bloqués | Élevée | 30 s au plus par flux |
| 5 | Pendant une panne ou un 429, les bus restaient affichés comme valides (encore 490 sur 517 à la 60e seconde) et la reprise pouvait prendre 10 min | Moyenne | Publication toutes les 18 s sans nouvelles, nouvelle tentative après environ 2 min au plus |
| 6 | Itinéraire : arrivée en bus écartée quand l'arrêt était accessible plus tôt à pied, d'où des trajets plus longs ou absents | Moyenne | Meilleure arrivée en bus suivie à part |
| 7 | Prévisions absurdes de l'opérateur (29 min d'avance avant le départ) : départ masqué, et un trajet qui arrivait avant de partir | Moyenne | Pas d'avance prévue avant le départ |
| 8 | Prévision au prochain arrêt prise pour un passage : bus non proposé, arrêts déjà servis réaffichés | Moyenne | Seules les observations passées comptent |
| 9 | Course sans bus suivi affichée « maintenant » jusqu'à 48 min après l'heure (19 cas sur 23 471 départs) | Moyenne | Retirée une minute après l'heure attendue |
| 10 | Historique : bloc perdu si l'écriture échoue, images perdues après un journal coupé, un bloc abîmé bloquait toute la période | Moyenne | Bloc gardé et réessayé, journal recoupé, bloc abîmé ignoré avec un avertissement |
| 11 | Export RGPD incomplet : notifications, sessions, confirmations et dernière activité absentes ; se connecter ne comptait pas comme activité (suppression possible si `INACTIVE_ACCOUNT_DAYS` est réglé) | Moyenne | Champs ajoutés, connexion comptée |
| 12 | Arrêt non desservi d'un bus en retard mal classé dans la liste | Faible | Classé à l'heure prévue |

## 3. Vérité des données

Référence indépendante en Python : 180 152 courses, 5 636 979 passages.

| Contrôle | Volume | Résultat |
|---|---|---|
| Départs | 400 arrêts, 17 809 départs (image finale) | aucune course fantôme, aucune ligne fausse ; 10 absents de la liste (22 avant, sur un autre tirage), surtout des bus réellement en avance |
| Listes d'arrêts | 482 directions de 250 lignes | aucun écart |
| Prochains arrêts | 521 bus, 10 374 arrêts | horaires, identifiants et arrêts sautés exacts |

## 4. Itinéraires

- **Validité** : après correction, 948 trajets en bus vérifiés, aucun invalide.
- **Optimalité**, comparée à un algorithme différent. Image intermédiaire, avant la correction 7 : 141 réponses optimales sur 167 et 1 nettement moins bonne (2 avant). Image finale, 25 et 26 décembre, 1er janvier et 10 février : 78 optimales sur 128, aucune moins bonne. Le reste est sans réponse des deux côtés, trouvé par l'API seule, ou demande plus de 5 bus (limite voulue).
- **Cas non résolu** : une demande « arriver avant » du 16 janvier 2027 renvoie un trajet arrivant 27 h plus tôt que la meilleure solution. Cause non trouvée.
- **Durée** : médiane 10 ms, 95 % sous 99 ms, maximum 240 ms.

## 5. Heures attendues

Comparées au passage réel, déduit de 29 relevés sur 7 min 30 s, un seul soir de vacances. Erreur positive : heure annoncée trop tardive.

| Horizon | Erreur moyenne | À moins de 60 s | Au-delà de 3 min |
|---|---|---|---|
| 0 à 2 min | 26 s | 92 % | 0,6 % |
| 2 à 4 min | 47 s | 74 % | 1,8 % |
| 4 à 7 min 30 | 63 s | 59 % | 4,1 % |
| Ensemble | 40 s | 79 % | 1,7 % |
| Horaire seul | 143 s | 34 % | 24,9 % |

La correction 1 change peu la moyenne (40,5 s avant). Pour les courses non commencées, les erreurs de plus de 3 min passent de 7,7 % à 4,7 %. En contrepartie, les arrêts encore affichés après le passage montent de 399 à 435 sur environ 32 700.

Les grosses erreurs restantes viennent de positions sautant d'un bout à l'autre de la ligne (sans doute deux bus sur une même course), de trous dans les relevés et de bus en avance qui attendent. Piste : écarter un saut impossible entre deux relevés. Non réalisée.

## 6. Charge et direct

Conteneur limité à 512 Mo et 2 processeurs, client sur la même machine, 35 s par essai, 40 connexions HTTP continues (environ 1 500 requêtes/s), sans limites de débit.

| Sockets | Mémoire max. | Processeur | Départs p50 / p95 / p99 | Itinéraires p95 | Erreurs |
|---|---|---|---|---|---|
| 0 | 119 Mo | 97 à 109 % | 0,5 / 2,4 / 3,5 ms | 21 ms | 0 |
| 1 000 | 139 Mo | 96 à 112 % | 0,4 / 2,4 / 3,7 ms | 21 ms | 0 |
| 4 000 | 185 Mo | 102 à 118 % | 0,5 / 2,4 / 3,9 ms | 21 ms | 0 |

Socket : 15 comparaisons avec le JSON sur trois zones, aucun écart ; changement de zone correct ; messages invalides fermés ; places rendues après 200 coupures brutales.

Archive GTFS tronquée ou vide : l'horaire en service reste. Elle est toutefois retéléchargée (85 Mo) à chaque heure.

## 7. Non testé ou non corrigé

État à la fin de la première campagne ; la section 8 indique ce qui a été repris depuis.

- **Changements d'heure de mars et d'octobre** : hors de la période du flux ; seuls les tests unitaires d'origine les couvrent.
- **Temps réel après minuit** et bouclage du flux : seuls des itinéraires ont été vérifiés à 0 h 20.
- **Client lent** sur le socket.
- **Disque réellement plein**, et base de données comprise. L'échec d'écriture de l'historique est testé en simulant un dossier inaccessible.
- **Historique comparé aux relevés** et purge sur plusieurs jours.
- **Suppression de compte** : relue dans le schéma, sans nouvel essai. **Abus** sur l'affluence et les points : aucun nouvel essai.
- **Notifications** : aucun nouvel essai. À la lecture, une plage dont le début égale la fin n'est jamais active, et un arrêt sauté n'est pas annoncé.
- **Charge longue**, au-delà de 4 000 sockets, ou depuis une autre machine. Vraie API de l'opérateur, heure de pointe scolaire.
- Les constats de `docs/security/audit.md` n'ont pas été traités ici.

## 8. Suite : défauts restants corrigés

Chaque ligne a un test automatique.

| Défaut | Cause et correction |
|---|---|
| « Arriver avant » : trajet arrivant 27 h trop tôt | La recherche à rebours associe le dernier départ possible au dernier bus final : une nuit à la correspondance dépassait la durée limite de 6 h, le trajet était écarté et seule la veille restait. Une seconde recherche dans l'autre sens retire l'attente, et la recherche continue plus tôt quand tout est écarté |
| Archive GTFS abîmée retéléchargée chaque heure | Son empreinte est retenue un jour |
| Plage de notification qui finit à l'heure où elle commence | Elle dure 24 heures |
| Arrêt sauté non annoncé | Notification aux abonnés de l'arrêt, dans l'heure |
| `/v1/history/range` plus ancien que la première image | Vraie première image |
| `/v1/history` en erreur 500 hors enregistrement | Réponse vide |
| Jeux de données décrits en anglais | Textes français et clé stable `kind` |
| Recherche « LIEGE GUILEMINS » sans résultat | Fautes de frappe tolérées si rien ne correspond exactement |

Contrôle de « arriver avant » contre des recherches vers l'avant, avec les vrais horaires : 27 demandes sur 780 sans la réponse attendue avant (14 sur 400 le 16 janvier 2027, 13 sur 380 sur cinq autres dates), et 4 moins bonnes ; **aucune après**. Durée médiane de ces demandes : de 14 à 20 ms ; 95 % : de 75 à 94 ms. Les horaires fournis s'arrêtent le 5 mars 2027 : les changements d'heure sont vérifiés sur un réseau d'essai.

Restent non testés : le disque réellement plein, la charge longue, la vraie API et l'heure de pointe scolaire.

Ajoutés aussi : effacement complet d'un compte (octets cherchés dans tous les fichiers), abus de l'affluence et des points, plages et répétitions des notifications, lecteurs lents, purge sur plusieurs jours, bus après minuit, passage d'une base de la première version à la seconde.
