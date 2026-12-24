# Recherche d'adresse

Vérifié le 23 décembre 2026.

## Source retenue : BeSt Address (SPF BOSA)

- Page officielle : <https://opendata.bosa.be/index.fr.html>. Fichier : `https://opendata.bosa.be/download/best/openaddress-bewal.zip` (59,6 Mo, 313 Mo décompressé, sans compte).
- Licence : CC BY 4.0. Mise à jour hebdomadaire. Les données wallonnes viennent d'ICAR (SPW).
- BOSA n'impose pas de formule. Mention proposée : « Adresses : BeSt Address, SPF BOSA et Service public de Wallonie (ICAR), CC BY 4.0, données modifiées », avec les liens vers la source et la licence.
- Contenu : 261 communes, codes postaux, villages, noms français, allemands et néerlandais quand ils existent. Coordonnées fournies en WGS84 et en Lambert 2008 (EPSG:3812) : aucune conversion à faire.
- ICAR directement au Géoportail : même origine, mais le téléchargement décrit par le SPW passe par une identification et ses propres conditions. Aucun avantage.
- Flandre et Bruxelles : fichiers du même format et de la même page. Non inclus.

## Lieux d'intérêt : OpenStreetMap à part

Gares, hôpitaux, écoles et maisons communales ne sont pas dans BeSt. OSM est sous ODbL (partage à l'identique). Selon la règle « Collective Database » de la fondation OSM, les deux jeux peuvent cohabiter si un type de donnée vient entièrement d'une seule source. Donc :

- un fichier séparé, produit uniquement avec OSM, sans correction ni complément depuis BeSt ;
- la mention « © les contributeurs d'OpenStreetMap » et la mise à disposition de ce fichier sous ODbL ;
- ne pas compléter les adresses manquantes de BeSt avec OSM.

Non réalisé. Les arrêts du GTFS et les localités couvrent déjà une partie du besoin. À faire valider par un juriste avant publication.

## Index

Un fichier de 11,9 Mo : 1 522 981 numéros, 59 383 rues, 1 936 localités. Rues et mots en mémoire (4,9 Mo), numéros lus sur disque à la demande. Ni SQLite ni mmap.

| Mesure (Docker, Apple Silicon) | Résultat |
|---|---|
| Construction | 2,3 s, pic de 114 Mo, hors serveur |
| Mémoire ajoutée au processus | 5 Mo à l'ouverture, 7 Mo après 1 900 recherches |
| Recherche | p50 3,3 ms, p95 4,9 ms, max 10,8 ms |
| Recherche, limitée à 0,5 cœur | p50 4,0 ms, p95 53 ms (pauses imposées par la limite) |
| Adresse la plus proche | p50 0,02 ms, p95 0,08 ms |

## Qualité

1 900 requêtes générées depuis le registre, avec un tirage non utilisé pour les réglages. Ce ne sont pas des requêtes réelles d'utilisateurs.

| Requêtes (100 par type) | 1re | 5 premières |
|---|---|---|
| Ensemble | 94,6 % | 97,1 % |
| Exactes, abrégées, réordonnées, une faute, homonymes, allemandes (12 types) | 99 à 100 % | 99 à 100 % |
| Sans ville, position à 3-15 km | 97 % | 100 % |
| Mauvais village de la même commune | 98 % | 99 % |
| Écrit « à l'oreille » | 91 % | 95 % |
| Deux fautes dans la rue | 90 % | 91 % |
| Numéro sans position dans le registre | 90 % | 94 % |
| Rue à moitié tapée, sans ville | 34 % | 66 % |

## Limites

- Le registre donne des coordonnées nulles pour 130 440 lignes (6 %), soit 96 348 numéros. Pour 92 002 d'entre eux, la rue est proposée, placée au numéro connu le plus proche. Les 753 rues sans aucune position (4 346 numéros) sont introuvables.
- Les 3 857 rues sans adresse (quais, ponts) ne sont pas incluses.
- BOSA avertit que la qualité peut être insuffisante pour certains usages.
- Les mots de trois lettres ou moins ne tolèrent pas de faute.
