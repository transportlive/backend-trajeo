# Revue de faisabilité juridique : application de suivi des bus TEC

**Date : 23 décembre 2026.** Droit belge et droit de l'Union.

> **Ce document n'est pas l'avis d'un avocat.** C'est une analyse préparatoire destinée aux développeurs. Les points marqués [Avocat] doivent être validés par un avocat avant le lancement. Les textes belges ont été lus dans leur version coordonnée Justel, qui est officieuse : seul le Moniteur belge fait foi.

**Lecture des sources.** Les renvois [S1], [S2]... mènent à la liste finale. « Non vérifié » signale ce qui n'a pas pu être confirmé dans une source officielle. « Analyse » signale une déduction de notre part, et non une règle écrite telle quelle.

## 1. Conclusion

L'application est faisable légalement comme service **indépendant**, sous conditions. Les données sont publiées sous licence CC BY 4.0, usage commercial et redistribution compris. Cinq points bloquent le lancement :

1. **Accès aux données** : l'accès anonyme (100 requêtes par jour) ne permet pas la production. Il faut une clé d'API et l'attribution prescrite.
2. **Chauffeurs** : l'historique par véhicule peut devenir une donnée personnelle. Il faut des pseudonymes non rattachables d'un jour à l'autre et aucun identifiant de véhicule dans les données ouvertes.
3. **Marque** : pas de nom, logo ou habillage « TEC » / « LETEC » sans accord écrit.
4. **Billets** : aucun encaissement sans contrat avec l'OTW. Lien sortant uniquement.
5. **Socle RGPD, photos et DSA** : AIPD, information, suppression du compte, modération préalable, signalement.

| # | Sujet | Risque sans mesures | Risque avec les exigences |
|---|---|---|---|
| 1 | Réutilisation des données | Moyen | Faible |
| 2 | Historique et chauffeurs | **Élevé** | Moyen à faible |
| 3 | RGPD des utilisateurs | **Élevé** | Faible |
| 4 | Photos et DSA | **Élevé** | Moyen à faible |
| 5 | Vente de billets | **Élevé** | Faible (lien sortant) |
| 6 | Marque et habillage | **Élevé** | Faible |
| 7 | Gamification | Moyen | Faible |
| 8 | Accessibilité, ePrivacy, information, responsabilité | Moyen | Faible |

## 2. Réutilisation des données ouvertes

### Ce qui s'applique

- **Conditions du portail Belgian Mobility** (en vigueur depuis le 1er janvier 2026) [S1] :
  - licence **CC BY 4.0** sauf mention contraire, réutilisation commerciale autorisée (art. 3) ;
  - chaque opérateur, donc LETEC, reste seul concédant ; la Belgian Mobility Company n'est qu'opérateur technique (art. 3) ;
  - attribution minimale : `Source: [PTO Name] – Open Data – [Date of dataset update]` ; en cas de modification, mention recommandée : `Contains data originally published by [PTO Name], modified by [User Name]` (art. 4) ;
  - accès anonyme : **100 requêtes par jour, 10 par minute** ; accès Standard, avec inscription : 12 000 par jour, 500 par minute ; Gold sur contrat (art. 5) ;
  - clé personnelle, à ne pas communiquer (art. 5) ; aucune garantie d'exactitude ni de disponibilité (art. 6) ; droit belge, tribunaux de Bruxelles (art. 10).
- **CC BY 4.0** [S2] : obligation d'indiquer les modifications (art. 3), interdiction d'imposer aux utilisateurs suivants des restrictions supplémentaires sur l'œuvre reçue, absence de caution officielle du concédant (art. 2(a)). Elle couvre le droit *sui generis* des bases de données (art. 4). Elle **ne couvre ni la vie privée ni le droit à l'image** (art. 2(b)(1)).
- **Décret wallon du 24 novembre 2022**, qui transpose la directive (UE) 2019/1024 [S3] :
  - il vise les personnes morales de droit public dépendant de la Région (art. 2, 1°) ; l'OTW est une personne morale de droit public [S4] ;
  - les données dynamiques sont diffusées par API dès la collecte (art. 12) ; la réutilisation est gratuite en principe (art. 18) ;
  - les conditions ne peuvent limiter indûment la réutilisation (art. 17, § 1er) ; les données personnelles sont **anonymisées** avant réutilisation (art. 17, § 3) ;
  - **les logos sont exclus** de la notion d'information (art. 2, 2°) : l'open data ne donne aucun droit sur le logo.
- **Directive STI 2010/40/UE et règlement délégué (UE) 2017/1926**, modifié par le règlement 2024/490 [S5]. L'application est un « service d'informations sur les déplacements ». L'article 8 impose :
  - une réutilisation neutre, sans biais contre le détenteur des données ;
  - des critères de classement des itinéraires **transparents** et sans considération commerciale ;
  - l'indication de la source si elle est exigée, et de l'intervalle de mise à jour.
  - L'article 7 prévoit la communication des résultats d'itinéraire aux autres fournisseurs **sur demande**.
- Droit belge STI : loi du 17 août 2013, modifiée le 25 juin 2026, et arrêté royal du 9 décembre 2026, publié le 16 décembre 2026 [S6]. L'arrêté ne crée pas d'obligation nouvelle propre à l'application (analyse).

### Redistribuer l'historique dérivé

C'est permis par la licence, avec attribution et mention des modifications. La limite vient du RGPD (section 3), pas de la licence. La FAQ du portail présente l'historique comme un contenu « premium » [S1] : elle n'interdit pas de constituer son propre historique à partir du flux public, mais il vaut mieux en informer LETEC.

### Risque : moyen, puis faible

### Exigences produit

- **E1.1** Obtenir une clé (accès Standard, ou Gold). Un flux lu toutes les 30 secondes représente 2 880 requêtes par jour ; quatre flux, 11 520, soit presque tout le quota Standard. Relire une seule fois côté serveur et ne jamais mettre la clé dans l'application.
- **E1.2** Utiliser l'hôte documenté `api.belgianmobility.io` avec la clé plutôt que l'hôte « discovery ».
- **E1.3** Afficher l'attribution avec la date du jeu de données sur la carte ou à un geste de celle-ci, dans « À propos », dans les réponses de l'API et dans chaque fichier. Forme proposée : « Source : LETEC – Open Data – [date]. Données modifiées par [nom de l'application]. »
- **E1.4** Conserver une copie datée des conditions et les relire à chaque trimestre : elles peuvent changer à tout moment (art. 8).
- **E1.5** Publier les critères de tri des itinéraires. Pas de classement payant.
- **E1.6** Publier les jeux dérivés sous CC BY 4.0, avec période, méthode, lacunes et mention « jeu non officiel ».
- **E1.7** Vérifier la licence du fond de carte (par exemple OpenStreetMap) : elle est distincte de celle des données LETEC et n'a pas été analysée ici.

## 3. L'historique des véhicules et les chauffeurs

### Une donnée sur un bus peut-elle concerner une personne ?

**Oui, selon les moyens de recoupement.** Une position seule décrit un bus. Mais un bus a un chauffeur à un instant donné, et TEC sait lequel.

- **Considérant 26 du RGPD** [S7] : il faut considérer tous les moyens raisonnablement susceptibles d'être utilisés, par le responsable **ou par toute autre personne**, en tenant compte du coût, du temps et de la technique.
- **CJUE, 9 novembre 2023, C-319/22, *Gesamtverband Autoteile-Handel*** [S8], points 46 à 49 : un numéro de châssis n'est pas personnel en soi. Il le devient pour celui qui peut raisonnablement le rattacher à une personne et, **indirectement, pour celui qui le met à sa disposition**.
- **CJUE, 4 septembre 2025, C-413/23 P, *CEPD / CRU*** [S9], points 76 à 86 : une donnée pseudonymisée n'est pas toujours personnelle pour tous. Le point 84 confirme qu'elle peut le devenir quand elle est mise à disposition de tiers capables d'identifier la personne.
- **APD, Chambre Contentieuse** [S10] :
  - décision **15/2023** (21 février 2023) : une commune compare les données GPS de véhicules de service aux pointages d'un travailleur ; réprimande ;
  - décision **61/2025** (25 mars 2025) : géolocalisation d'un véhicule professionnel sans information ; réprimande, violation des articles 5, 6, 12, 13 et 14.
  - Ces décisions visent des **employeurs**, pas un réutilisateur. Aucune décision de l'APD sur la publication de positions de bus de ligne n'a été trouvée dans la base consultée (ce qui ne prouve pas qu'il n'en existe pas). Seules les fiches de synthèse ont été lues, pas les décisions intégrales.
- La réforme « Digital Omnibus » préciserait la notion de donnée personnelle. Elle **n'est pas adoptée** à ce jour, selon des sources secondaires [S11]. Ne pas concevoir le produit sur cette base.

### Ce que montre le flux réel

Observation du 23 décembre 2026, sur deux lectures à 39 secondes d'intervalle : 519 véhicules. Chaque enregistrement contient un identifiant de la forme `V5303_3275`, la ligne, la **course** et la position à la seconde. Le flux ne contient ni nom ni matricule de chauffeur. La signification et la stabilité de l'identifiant dans le temps ne sont pas établies : à demander à LETEC.

### Analyse

| Usage | Appréciation |
|---|---|
| Position en direct, déjà publiée par TEC | Risque faible |
| Replay récent de tout le réseau | Risque moyen, justifiable par l'intérêt légitime (art. 6, § 1, f) avec garanties |
| Historique long d'un véhicule identifiable | **Risque élevé** : reconstitution de services, de pauses, de retards d'un chauffeur |
| Vitesse passée par véhicule | **Risque élevé** : évaluation du comportement de conduite |
| Statistiques agrégées par ligne, arrêt, heure | Risque faible |

Supprimer l'identifiant ne suffit pas toujours : ligne, course et heure désignent aussi un chauffeur pour qui connaît le planning. Un jeu de courses individuelles n'est donc pas « anonyme » d'office.

**Piège des photos** : le numéro de parc ou la plaque peint sur le bus réidentifie le pseudonyme auquel la photo est attachée. Pseudonymiser l'historique tout en publiant des photos sous le même identifiant annule la protection.

### Exigences produit

- **E2.1** Remplacer l'identifiant source dès l'ingestion par un pseudonyme fondé sur un secret, **renouvelé chaque jour de service**. Détruire le secret du jour ensuite. Le contrat d'API actuel prévoit un `handle` « stable while the server runs » : un serveur qui tourne des semaines rend le pseudonyme durable. À corriger.
- **E2.2** L'identifiant source reste en mémoire, hors journaux, hors archives, hors API publique.
- **E2.3** Replay : durée courte. **Proposition : 30 jours au maximum** (aucun texte ne fixe ce chiffre ; il doit être justifié dans l'AIPD), pas de recherche ni de filtre par véhicule, pas de suivi d'un véhicule sur plusieurs jours.
- **E2.4** Retirer la **vitesse** des replays et des exports. Le format binaire partagé entre direct et historique la contient aujourd'hui.
- **E2.5** Au-delà de la durée du replay : agrégats seulement (ponctualité par ligne, arrêt, tranche horaire), avec un seuil minimal de courses par cellule.
- **E2.6** Données ouvertes : ni identifiant de véhicule, même pseudonymisé, ni trace GPS par course. Publier des agrégats. Toute publication plus fine passe par un test de réidentification documenté.
- **E2.7** Ne pas afficher de classement de chauffeurs, de « bus le plus en retard » nominatif, ni de commentaire libre sur la conduite.
- **E2.8** Photos : ne pas rattacher publiquement une photo au pseudonyme utilisé par l'historique. Préférer une galerie par **modèle** de bus ou par ligne. À défaut, afficher la photo en direct seulement et masquer numéro de parc et plaque.
- **E2.9** Mise en balance écrite de l'intérêt légitime, notice publique pour les chauffeurs (art. 14 ; l'exception de l'art. 14, § 5, b) pour effort disproportionné suppose de rendre l'information publique), canal d'opposition (art. 21).
- **E2.10** Prévenir LETEC avant l'ouverture du replay. [Avocat]

### Ce que le film permet encore : à inscrire dans l'AIPD

Mise à jour du 24 décembre 2026, après le second audit (constat N6). Les **statistiques** de zone sont maintenant protégées : zone et période arrondies (250 m, heure entière), chiffres par pas de cinq, rien sous cinq passages. Le **film** (replay de tout le réseau et film d'un cercle) reste, parce qu'il ne montre que des positions qui étaient publiques en direct. Il n'est **pas anonyme**. Avec lui, une personne peut encore :

1. lire, à la minute près, le retard d'un bus précis à un endroit et une heure donnés, pendant 30 jours. La nuit, 23 lignes sur 41 n'ont qu'un seul bus : la ligne et l'heure suffisent à le désigner ;
2. suivre ce bus d'une réponse à l'autre malgré le changement des identifiants, grâce à une image commune (53 minutes suivies par l'auditeur) ;
3. retrouver la course avec l'horaire public et, **si elle connaît le tableau de service**, le chauffeur. Cela concerne surtout l'employeur et les collègues, donc les cas visés par les décisions citées plus haut ;
4. rapprocher le film d'un enregistrement du direct fait par elle-même : 502 bus sur 522 dans notre essai, malgré l'arrondi.

Elle ne peut pas lire une vitesse ni obtenir un nom, un matricule ou un numéro de véhicule. Deux courses éloignées dans le temps ne sont pas reliées par l'application elle-même.

| Réglage `HISTORY_FILM` | Effet |
|---|---|
| `all` | Replay du réseau et film d'un cercle |
| `general` | Replay du réseau seulement. Réduit l'usage ciblé, mais les mêmes positions restent lisibles : ne protège pas un bus précis |
| `none` (par défaut) | Aucun film : les risques 1 à 4 disparaissent de l'API publique. Les statistiques arrondies restent. Les positions restent sur le serveur pendant `HISTORY_DAYS` |

`HISTORY_DAYS` réduit aussi la durée. **Décision du propriétaire, 24 décembre 2026 : `none` pour l'ouverture.** Les films sont coupés par défaut. Les rallumer suppose d'écrire d'abord, dans la mise en balance (E2.9), pourquoi l'intérêt du public l'emporte sur ces quatre points. La mise en balance reste nécessaire pour les positions gardées sur le serveur et les statistiques.

**Journaux du proxy.** Le journal d'accès ne contient ni adresse entière ni requête. Les rares erreurs critiques de nginx contiennent encore l'adresse IP entière et la requête : les effacer après 7 jours au plus et l'inscrire au registre. La rotation fournie est par taille, pas par durée : c'est à régler chez l'hébergeur.

## 4. RGPD pour les utilisateurs

### Rôles

L'éditeur est **responsable du traitement**. L'hébergeur, l'envoi d'e-mails, les notifications et la modération externalisée sont en principe des sous-traitants (art. 28). Si TEC devient partenaire, il faudra déterminer s'il y a responsabilité conjointe (art. 26).

### Base légale et conservation par fonction

Les durées sont des **propositions** à justifier dans le registre. La loi impose une durée limitée, pas ces chiffres.

| Fonction | Données | Base légale proposée | Conservation proposée |
|---|---|---|---|
| Consultation sans compte | Adresse IP, journaux techniques | Intérêt légitime (sécurité) | 14 jours, IP tronquée |
| Position sur la carte | GPS du téléphone | Service demandé et permission système | Traitement sur l'appareil, aucun envoi |
| Itinéraire | Départ, arrivée, heure | Exécution du service demandé (art. 6, § 1, b) | Pas de stockage |
| Compte | E-mail, mot de passe haché, pseudonyme | Contrat (b) | Vie du compte ; suppression après 24 mois d'inactivité, avec rappel |
| Favoris | Lignes, arrêts, horaires | Contrat (b) | Idem ; effacement immédiat |
| Notifications de service | Jeton, plage horaire | Contrat (b) et permission système | Jusqu'au retrait ou à l'invalidité du jeton |
| Notifications du site | Adresse du navigateur chez Google, Mozilla, Apple ou Microsoft, et ses deux clés publiques | Contrat (b) et permission du navigateur | Fin de la session (30 jours au plus), retrait, ou refus du service |
| Alerte « votre bus ne roule pas » | Trajet choisi, heure, délai, heures calmes ; chaque alerte : départ, deux arrêts, trajet proposé | Contrat (b), éteinte par défaut | Réglage : vie du trajet ; alertes : 48 heures |
| Notifications promotionnelles | Jeton | **Consentement** (a) | Jusqu'au retrait |
| Signalement « bus complet » | Position ponctuelle, niveau, compte | Contrat ou intérêt légitime | Position jetée après contrôle ; lien avec le compte 30 jours |
| Photos | Image, compte, licence | Contrat (contributeur) ; intérêt légitime (tiers visibles) | Jusqu'au retrait ; rejets supprimés sous 30 jours |
| Demande de participation au projet | Pseudonyme GitHub ou organisation et personne de contact, e-mail, message, note de suivi | Intérêt légitime (répondre à la demande) ; mesures précontractuelles si un accord suit | 12 mois après la réponse, 6 mois sans réponse ; adresse IP non gardée |
| Compte commerçant : écrans | Nom de l'écran, arrêts ou lieu et rayon, lignes, date du dernier affichage, empreinte du lien | Contrat (b) | Vie du compte ; lien inutilisé 365 jours |
| Compte administration : demande | Organisation, fonction, e-mail professionnel, motif, réponse | Mesures précontractuelles (b) ou intérêt légitime | 180 jours |
| E-mails de service : file d'attente | Adresse, langue, sorte de message, motif ou organisation, appareil qui demande | Contrat (b) ; intérêt légitime pour les avis de sécurité | Effacé dès l'envoi ; sinon 30 minutes (mot de passe), 12 heures (confirmation, rappel) ou 3 jours |
| E-mails de service : liens et compteurs | Empreinte du lien ; empreintes à clé de la boîte et du compte, date et sorte | Idem | 30 minutes ou 24 heures ; compteurs 24 heures |
| Adresse confirmée, langue | Date de confirmation, langue des messages | Contrat (b) | Vie du compte |
| Gestion des comptes : journal | Numéro et nom de l'administrateur à ce moment, compte, action, motif, date, mots de passe refusés, nombre de comptes ouverts par jour | Intérêt légitime (preuve et contrôle des accès) | 365 jours, même après la suppression du compte de l'administrateur |
| Statistiques d'utilisation | Totaux par jour, sans identifiant | Hors RGPD si anonymes ; un total très petit peut encore désigner quelqu'un | 731 jours |
| Points et badges | Compteurs | Contrat (b), fonction désactivable | Vie du compte |
| Mesure d'audience non essentielle | Événements | **Consentement** (a) | 13 mois au plus, ou aucune collecte |

**Attention aux favoris et aux « lignes découvertes »** : domicile, travail, école et horaires se déduisent des lignes, arrêts et plages. Ne pas conserver de journal daté des trajets ; un compteur suffit pour les badges.

### Comptes commerçant, administration et administrateur

Analyse, à valider [Avocat].

- **Accès de l'administrateur.** Les listes masquent les e-mails ; la page d'un compte montre l'adresse entière, et le journal compte chaque jour les comptes ouverts. Il voit l'e-mail, le pseudonyme, le type et l'état d'un compte ; jamais un mot de passe, un jeton, un favori, un lieu ou un trajet. Chaque action est inscrite dans un journal que l'app ne peut pas modifier. Les motifs figurent dans l'export de la personne : écrire des faits, sans jugement ni nom. L'export d'un administrateur contient aussi ses propres actions, sans dire sur qui.
- **Suspension et suppression par un administrateur.** Prévoir dans les conditions les motifs et une voie de contestation. Le motif est gardé. Avec `MAIL_MODE=smtp`, la personne reçoit le motif, l'adresse où contester et la mention de l'APD et des tribunaux ; si son adresse n'a jamais été confirmée, le message ne donne pas le motif, car la boîte peut être celle d'un tiers. Sans e-mails, rien ne la prévient. Elle ne peut plus exporter ni supprimer ses données elle-même : l'app lui dit d'écrire à contact@trajeo.be, et il faut répondre dans le mois (articles 12, 15 et 17 du RGPD). Si le service est un hébergeur de contenus (photos), l'article 17 du règlement (UE) 2022/2065 (DSA) demande un exposé des motifs : le message peut en tenir lieu si le motif est assez précis (faits, règle appliquée) ; hors de l'app tant qu'aucun e-mail n'est envoyé.
- **Envoi des e-mails : nouveau sous-traitant.** Infomaniak Network SA (Suisse) recevra l'adresse, la langue et le texte des messages, et les gardera dans ses journaux et dans la boîte d'envoi selon ses propres durées, à vérifier. À faire avant l'activation : accepter son accord sur le traitement des données (art. 28) [M1], l'inscrire au registre, citer ce destinataire dans la page Confidentialité. La Suisse bénéficie d'une décision d'adéquation (2000/518/CE), à revérifier. Seuls des messages de service partent : aucune publicité, donc pas de consentement publicitaire. Aucun pixel ni lien de suivi.
- **Commerçants.** L'usage devient professionnel : les conditions pour consommateurs ne suffisent plus. Si les écrans deviennent payants, il faudra des conditions B2B et les mentions correspondantes. L'écran cite les transporteurs comme source et dit que le service est indépendant (licence CC BY 4.0, section 2).
- **Écran dans un lieu public.** Il ne montre que des données du réseau, sans caméra, sans mesure du public. Un écran autour d'une adresse n'en donne la position qu'à un carré de 50 m près.
- **Administrations.** Elles n'accèdent à aucune donnée d'usager. Si une vigie sert à un employeur, voir le point suivant.
- **Conducteurs.** Une vigie donne des totaux et des lignes, jamais un véhicule, un bloc ou un service. Une ligne avec un seul véhicule peut malgré tout désigner une personne pour son employeur, qui connaît l'horaire de travail : le dire dans l'AIPD et interdire dans les conditions l'usage pour évaluer le personnel. Pour un employeur privé, voir aussi la CCT n° 81 et la consultation des travailleurs (non vérifié ici).

### Mineurs

- L'article 7 de la loi du 30 juillet 2018 fixe à **13 ans** l'âge du consentement numérique ; en dessous, le représentant légal consent [S12]. Cette règle vise les traitements fondés sur le **consentement** (art. 8 du RGPD).
- L'usage de la carte sans compte évite l'essentiel du problème.
- Un projet européen (interdiction des réseaux sociaux avant 13 ans) et des initiatives belges sont en discussion, selon la presse [S13]. Rien d'adopté n'a été trouvé pour la Belgique fédérale. À suivre si l'application ajoute des fonctions sociales.

### AIPD : à faire avant le lancement

L'APD impose une AIPD dans huit cas (décision du Secrétariat général **01/2019** du 16 janvier 2019) [S14]. Le **point 7** cite expressément « le traitement de données de localisation de voyageurs dans les transports publics », à grande échelle ou systématique, quand il n'est pas strictement nécessaire au service demandé. Le point 8 vise l'observation systématique du comportement à grande échelle.

Un itinéraire calculé puis oublié est nécessaire au service demandé et sort probablement du point 7. Conserver les positions, analyser les trajets ou alimenter les badges avec la localisation y ferait entrer. Vu le cumul (localisation, mineurs, historique des véhicules), **une AIPD est recommandée comme condition de lancement**. L'APD précise que l'absence d'un traitement de la liste n'exclut pas l'obligation. Vérifier que cette liste est toujours la version en vigueur.

### Registre, DPO, transferts, violations

- **Registre** (art. 30) : l'exemption sous 250 salariés ne joue pas si le traitement n'est pas occasionnel. Ici il est permanent : registre obligatoire.
- **DPO** (art. 37) : obligatoire si l'activité de base exige un suivi régulier et systématique à grande échelle. Probablement non si les positions ne sont pas conservées. Documenter la conclusion, la revoir à grande échelle ou si TEC, organisme public, reprend l'application.
- **Transferts** (art. 44 à 46) : hébergement dans l'Union. Les services de notification d'Apple et de Google sont à documenter : minimiser le contenu envoyé.
- **Violation** (art. 33 et 34) : procédure de notification à l'APD, 72 heures.

### Exigences produit

- **E3.1** Toutes les fonctions de consultation sans compte. Position demandée au moment utile, précision approximative acceptée, saisie manuelle toujours possible, **pas de localisation en arrière-plan**.
- **E3.2** Coordonnées d'itinéraire en corps POST, jamais dans les URL ni les journaux, ni conservées. Le contrat d'API le prévoit déjà. Si un géocodeur externe est utilisé, il devient un sous-traitant ou un destinataire à déclarer.
- **E3.3** Dans l'application : accès et export, rectification, **suppression du compte**, opposition, retrait du consentement aussi simple que son octroi. Réponse sous un mois (art. 12, § 3). La suppression efface aussi jetons, favoris et progression, et règle le sort des photos.
- **E3.4** Notice courte à l'inscription et politique complète en français, puis en néerlandais et en allemand : finalités, bases, durées, destinataires, droits, plainte auprès de l'APD (art. 13 et 77).
- **E3.5** Refuser la création de compte avant 13 ans, message neutre. Demander si possible une tranche d'âge plutôt que l'année de naissance : l'année seule laisse un doute l'année des 13 ans, et ne doit pas être conservée au-delà du besoin.
- **E3.6** Entre 13 et 17 ans : profil privé, pas de classement public, notifications sobres, pas de publicité ciblée.
- **E3.7** Notification sur écran verrouillé sans lieu personnel : « Ligne 48 : retard 8 min », jamais « votre trajet vers la maison ». Fait : l'alerte d'un trajet ne cite ni arrêt ni nom de trajet, sauf si la personne le demande ; le texte lui dit que son écran verrouillé le montrera.
- **E3.8** Contrats de sous-traitance signés, registre tenu, plan de violation testé, AIPD approuvée.

## 5. Photos des utilisateurs

### Ce qui s'applique

- **Droit à l'image** : l'article XI.174 du Code de droit économique (CDE) interdit au détenteur d'un portrait de le reproduire ou de le communiquer au public sans l'accord de la personne représentée [S15].
- **RGPD** : un visage reconnaissable est une donnée personnelle. APD, ordonnance **35/2024** (20 février 2024) : photo d'un ancien travailleur publiée sans accord [S10].
- **Plaques** : APD, décision **188/2022** (21 décembre 2022) : une plaque personnalisée est une donnée personnelle ; la publication y était licite au titre de l'intérêt légitime, mais la réponse à la personne était insuffisante [S10].
- **Droit d'auteur** : l'article XI.167 du CDE exige un écrit pour prouver le contrat à l'égard de l'auteur, une interprétation stricte, et la détermination expresse, **pour chaque mode d'exploitation**, de la rémunération, de l'étendue et de la durée [S15]. Une clause « tous droits, pour toujours » est fragile.
- **DSA, règlement (UE) 2022/2065** [S16] : l'éditeur est au moins un service d'**hébergement**. C'est aussi une « plateforme en ligne » s'il diffuse au public, sauf fonction mineure et purement accessoire (art. 3).

| Obligation DSA | Petite structure concernée ? |
|---|---|
| Point de contact autorités (art. 11) et utilisateurs (art. 12) | **Oui** |
| Conditions générales claires, modération décrite (art. 14) | **Oui** |
| Signalement et action (art. 16) | **Oui** |
| Exposé des motifs en cas de retrait ou de suspension (art. 17) | **Oui** |
| Alerte aux autorités en cas de menace pour la vie ou la sécurité (art. 18) | **Oui** |
| Rapport annuel (art. 15) | Non pour les micro et petites entreprises (art. 15, § 2) |
| Réclamations internes, dark patterns, mineurs, transparence des plateformes (art. 20 à 28) | Exemption micro et petites entreprises (art. 19), sauf art. 24, § 3 |

L'immunité de l'hébergeur (art. 6) suppose un retrait prompt dès la connaissance du contenu illicite. L'IBPT est le coordinateur belge ; le CSA, le VRM et le Medienrat sont aussi compétents [S17].

### Exigences produit

- **E4.1** **Modération préalable** : aucune photo publique avant contrôle automatique puis validation humaine. Le statut `pending` du contrat d'API va dans ce sens.
- **E4.2** Floutage automatique des visages et des plaques avant publication ; **original supprimé** après traitement. Refus si le chauffeur est reconnaissable, ou si un enfant est le sujet.
- **E4.3** Suppression des métadonnées EXIF, dont le GPS, sur l'appareil et sur le serveur.
- **E4.4** Consignes avant la prise : extérieur du bus, pas de visage, pas de photo en conduisant, ne pas gêner le service.
- **E4.5** Licence en clair, non exclusive : affichage dans l'application, le site et ses supports de présentation ; monde ; à titre **gratuit** explicitement ; durée limitée à la présence de la photo ; crédit choisi. Conserver la version acceptée et la date. Case **séparée et facultative** pour l'open data, car une licence CC BY ne se reprend pas.
- **E4.6** Bouton « Signaler » sur chaque photo, sans compte. Le formulaire recueille motif, emplacement (rempli d'office), nom, e-mail et déclaration de bonne foi (art. 16, § 2), avec accusé de réception et réponse. Le contrat d'API ne prévoit aujourd'hui que `reason`. Prévoir un choix « On me voit sur cette photo » à traitement prioritaire.
- **E4.7** Motif envoyé à l'auteur pour chaque refus, retrait ou suspension, avec voies de recours. Journal des décisions.
- **E4.8** Points de contact DSA publiés, contact humain possible (art. 12 : pas uniquement un outil automatisé).
- **E4.9** Règles des magasins : filtrage, signalement, blocage des abuseurs, coordonnées publiées (Apple 1.2) [S18].

## 6. Achat de billets

### Ce qui s'applique

- L'OTW définit la politique commerciale et les structures tarifaires (décret du 21 décembre 1989, art. 2, remplacé par le décret du 3 septembre 2026) [S4]. Le billet TEC contient un QR code délivré dans l'application LETEC [S19].
- **Aucun droit de revente** n'a été trouvé dans la licence des données ni dans les conditions de LETEC. Aucune interdiction générale de revente n'y a été relevée non plus ; mais vendre un titre sans être mandaté serait trompeur (CDE, art. VI.97 et VI.100, 9°) et ne permettrait pas de délivrer un titre valable (analyse).
- **Paiement** : la directive PSD2 exclut l'agent commercial habilité par contrat à agir **pour une seule des parties** (art. 3, b) et le prestataire technique qui n'entre jamais en possession des fonds (art. 3, j) [S20]. Encaisser puis reverser sans l'une de ces situations expose à l'obligation d'agrément.
- **Réforme** : DSP3 et règlement PSR auraient été adoptés par le Parlement le 15 décembre 2026, avec une exemption d'agent plus étroite (sources secondaires, publication au Journal officiel non trouvée) [S20].
- **Réservation multimodale** : proposition de la Commission du 13 mai 2026, COM(2026) 231, non adoptée [S21]. Elle ne crée aucun droit aujourd'hui.
- **Magasins** : un service consommé hors de l'application doit être payé **hors achat intégré** (Apple 3.1.3(e)) ; Google Play exclut aussi le transport de sa facturation [S18].

### Autorisé aujourd'hui : le lien sortant

Les conditions de LETEC admettent les liens, mais exigent un accord écrit pour le *framing*, l'*inline* et toute insertion sans mention claire du renvoi (art. 4.3) [S22]. Il faut donc ouvrir l'application LETEC ou le navigateur, **pas une vue web intégrée**.

### Pour vendre un jour

1. Contrat écrit avec l'OTW : mandat, tarifs, commission, émission des titres, contrôle, remboursement, fraude, marque, données. Selon le montage, l'OTW peut devoir passer par un marché public (non analysé). [Avocat]
2. Prestataire de paiement agréé versant directement à l'OTW ; l'éditeur ne détient jamais les fonds.
3. Droit de la consommation : identité du vendeur, prix total, informations de l'article VI.45, confirmation. Le droit de rétractation est exclu pour le transport **à date ou période spécifique** (art. VI.53, 12°) : ce n'est pas évident pour un ticket valable 18 mois. S'il existe un droit de rétractation, l'article VI.61/2, en vigueur depuis le 14 août 2026, impose un bouton de rétractation [S15].
4. L'accessibilité du parcours d'achat (section 9).

### Exigences produit

- **E5.1** Bouton « Acheter sur l'app ou le site LETEC », ouvert à l'extérieur, avec la mention « Vous quittez [nom]. La vente est assurée par LETEC. »
- **E5.2** Pas de saisie de carte bancaire, de portefeuille, de panier, de QR code stocké ni de promesse « Achetez ici ».
- **E5.3** Tarifs affichés avec leur date et la mention que seul le prix de LETEC fait foi. Si une commission est perçue, l'indiquer.
- **E5.4** Cadrer la demande « acheter des tickets depuis l'app » comme une fonction **sous condition de contrat**, désactivée au lancement.

## 7. Nom, logo et habillage

### Ce qui s'applique

- Les conditions de LETEC revendiquent le nom et le logo « TEC » et en interdisent l'usage sauf exception légale ou accord (art. 8) [S22].
- Droit des marques : usage interdit d'un signe identique ou similaire créant un **risque de confusion**, association comprise ; usage **référentiel** permis s'il est conforme aux usages honnêtes (règlement (UE) 2017/1001, art. 9 et 14) [S23]. L'équivalent Benelux n'a pas été relu. **L'existence et la portée d'enregistrements « TEC » ou « LETEC » n'ont pas été vérifiées** : à rechercher sur BOIP et EUIPO.
- Pratiques trompeuses : faire croire à un parrainage ou à un lien (CDE, art. VI.97, 3° et 6°) ou à un agrément (art. VI.100, 4°) [S15].
- Magasins : pas de marque d'autrui sans autorisation (Apple 4.1(c), 5.2.1) ; Google exige que les applications non affiliées qui diffusent des informations publiques indiquent leurs sources et leur absence de lien [S18].

### Exigences produit

- **E6.1** Nom, icône, nom de développeur, domaine et identifiants de paquet **sans** « TEC », « LETEC » ni « officiel ». Identité graphique distincte ; pas de reprise des couleurs ni du logo de TEC comme marque de l'application.
- **E6.2** Usage descriptif admis : « Bus LETEC en temps réel, application indépendante », en texte simple.
- **E6.3** Mention visible à l'ouverture, dans la fiche des magasins et dans « À propos » : « Application indépendante, non affiliée à LETEC / OTW ni approuvée par eux. »
- **E6.4** Couleurs de lignes issues du GTFS : utilisables comme information sur la ligne, pas comme identité (analyse).
- **E6.5** Recherche d'antériorité pour le nom choisi. Demander à LETEC un accord écrit avant toute présentation comme « future application du TEC ».

## 8. Gamification

### Ce qui s'applique

- Points et badges sans valeur : pas de régime spécial, mais les règles de loyauté s'appliquent. Interdits en toutes circonstances : annoncer un concours sans attribuer les prix (art. VI.100, 19°), laisser croire à tort à un gain (art. VI.103, 8°), solliciter de façon répétée et non souhaitée (art. VI.103, 3°), inciter directement les enfants à acheter dans une publicité (art. VI.103, 5°) [S15].
- **Jeux de hasard** : trois éléments, mise, gain ou perte, hasard. Sans mise, pas de licence de la Commission des jeux de hasard ; une mise peut être cachée [S24]. Les tirages au sort relèvent aussi de la législation sur les **loteries** (loi du 31 décembre 1851, non relue ; le Code pénal ayant été réformé, références à vérifier). Un tirage au sort, même gratuit, doit donc être validé. [Avocat]
- **Dark patterns** : article 25 du DSA (petites plateformes exemptées par l'article 19) et loyauté générale du CDE et du RGPD, qui n'ont pas d'exemption de taille.

### Exigences produit

- **E7.1** Points sans valeur marchande, non cessibles, non achetables. Règles publiées.
- **E7.2** Pas de tirage au sort, de coffre surprise ni de prix au lancement. Un concours futur : adresse ou mérite, gratuit, règlement publié, âge, dates, critères, remise effective des prix.
- **E7.3** Pas de série quotidienne qui se perd, de compte à rebours, ni de notification culpabilisante. Une seule demande d'autorisation, avec refus aussi visible.
- **E7.4** Récompenser l'**exactitude** des signalements, pas le volume. Plafond quotidien. Aucun point pour une photo de personne, ni action incitant à courir, à traverser ou à utiliser le téléphone au volant.
- **E7.5** Classement facultatif, désactivé par défaut, sous pseudonyme, fermé aux mineurs. Gamification désactivable sans perte de service.
- **E7.6** Allégations écologiques (« CO2 évité ») : les règles se sont durcies le 27 septembre 2026 (art. VI.100, 28° à 32°). Afficher méthode et incertitude, ou s'abstenir.

## 9. Accessibilité, ePrivacy, information et responsabilité

### Accessibilité

- **Directive (UE) 2019/882** [S25] : pour le transport **urbain, suburbain et régional**, seuls les terminaux interactifs en libre-service sont visés (art. 2, § 2, c). Une application d'information sur des bus régionaux n'entre donc pas dans ce volet. La Wallonie l'a suivi par le décret du 16 février 2023.
- **Commerce électronique** : loi du 5 novembre 2023, CDE, art. VIII.58 et suivants, en vigueur depuis le 28 juin 2025 [S25]. Elle vise les services mobiles fournis en vue de conclure un contrat de consommation : clairement la vente de billets, moins clairement une application gratuite sans vente. Les entreprises de moins de 10 personnes et au plus 2 millions d'euros sont exclues **jusqu'au 28 juin 2030** (art. 40).
- **Cartes** : exclues seulement si l'information essentielle existe sous une **forme numérique accessible** pour les cartes destinées à la navigation (art. VIII.58, § 2, 3°).
- **Si l'application devient officielle** : décret wallon du 2 mai 2019 sur les applications des organismes publics [S25], applicable à l'OTW en tant que personne morale de droit public (analyse).

### ePrivacy

L'article 10/2 de la loi du 30 juillet 2018 exige information et **consentement** pour stocker ou lire des informations sur le terminal, sauf stricte nécessité pour un service expressément demandé [S12]. Cela couvre les **SDK et identifiants d'appareil**, pas seulement les cookies. L'e-mail publicitaire exige un consentement préalable (CDE, art. XII.13).

Les notifications du site (Web Push) déposent un service worker et un abonnement dans le navigateur : ils ne servent qu'à elles et ne sont créés qu'après un clic sur « Activer les notifications » (analyse : service expressément demandé). Le contenu est chiffré de bout en bout jusqu'au navigateur ; le service de Google, Mozilla, Apple ou Microsoft voit l'adresse, l'heure et la taille. À inscrire au registre avec les transferts hors de l'Union.

### Information du consommateur

L'article XII.6 du CDE impose un accès facile, direct et permanent à : nom, adresse géographique, coordonnées dont l'e-mail, numéro d'entreprise, numéro de TVA le cas échéant [S15]. L'article VI.45 s'ajoute pour les contrats à distance.

### Horaires erronés

- Responsabilité pour faute : Code civil, art. 6.5 [S26]. Une correspondance manquée à cause d'une donnée source erronée, signalée comme incertaine, expose peu. Présenter une donnée périmée comme « en direct » expose davantage (analyse).
- Une clause ne peut exonérer du dol, de la faute lourde ni, sauf force majeure, de l'inexécution d'une prestation principale (art. VI.83, 13°), ni de la responsabilité pour décès ou dommage corporel (25°). « Aucune responsabilité en aucun cas » est une clause abusive.
- **Directive (UE) 2024/2853** : le logiciel est un « produit » (art. 4) pour les produits mis sur le marché après le 9 décembre 2026 (art. 2). Dommages visés : corps, biens, données (art. 6), pas le simple retard. L'avant-projet belge date du 18 juillet 2026 ; aucune loi publiée n'a été trouvée [S27].

### Exigences produit

- **E8.1** Viser WCAG 2.1 AA / EN 301 549 (référentiel usuel, non relu ici) dès le lancement : **liste accessible équivalente à la carte**, lecteurs d'écran, texte agrandi, contraste, jamais la couleur seule, réduction des animations.
- **E8.2** Aucun SDK publicitaire. Mesure d'audience et rapports de plantage : désactivés par défaut ou après consentement, refus aussi simple que l'accord. Inventaire des SDK et fiches de confidentialité des magasins exactes.
- **E8.3** Page « Mentions légales » accessible en deux gestes, avec l'identité complète. **Il faut donc un éditeur identifié** ; une personne physique devra publier une adresse. Statut d'entreprise et assurance à examiner. [Avocat]
- **E8.4** Distinguer « en direct », « estimé » et « horaire théorique », afficher l'âge de la donnée, masquer ou griser une position périmée, prévoir l'état « flux indisponible ».
- **E8.5** Texte proposé : « Les horaires sont fournis à titre indicatif par LETEC. Vérifiez auprès de LETEC pour un trajet important. » Pas d'exonération totale.
- **E8.6** « Bus complet » présenté comme un **avis de voyageurs**, avec nombre et heure, expiration rapide.

## 10. Points à corriger dans le contrat d'API actuel

Relevés dans `docs/api-contract.md` au 23 décembre 2026 :

| Élément | Problème | Correction |
|---|---|---|
| `handle` stable tant que le serveur tourne | Pseudonyme durable | Rotation à chaque jour de service, y compris dans l'historique |
| Historique au même format que le direct | Contient vitesse et pseudonyme | Format sans vitesse, pseudonyme propre à la requête ou au jour |
| `GET /v1/vehicles/{handle}/photos` | Photo révélant le numéro réel du bus | Photos par modèle ou ligne ; jamais dans l'historique |
| `POST /v1/photos/{id}/flag` `{reason}` | Éléments de l'article 16 du DSA absents | Ajouter contact, bonne foi, accusé et suivi |
| `licenseAccepted` | Pas de preuve de version | Conserver version, date et option open data |
| `birthYear` | Précision insuffisante à 13 ans | Tranche d'âge ou contrôle de date sans conservation |
| `routesDiscovered` | Peut révéler des habitudes | Compteur, sans dates ni trajets |
| Inscription | Pas de version des conditions | Enregistrer la version des conditions acceptée |

## 11. Liste de lancement

### Bloquant

- [ ] Éditeur identifié et mentions légales complètes (E8.3)
- [ ] Clé d'API, respect des quotas, attribution LETEC datée (E1.1 à E1.3)
- [ ] Nom, icône et fiche sans « TEC », mention d'indépendance (E6.1 à E6.3)
- [ ] Pseudonyme quotidien, pas d'identifiant source public, pas de vitesse historique (E2.1 à E2.4)
- [ ] Jeux ouverts agrégés, sans véhicule (E2.5, E2.6)
- [ ] AIPD et mise en balance signées ; registre ; contrats de sous-traitance (E2.9, E3.8)
- [ ] Notice de confidentialité, export et suppression du compte (E3.3, E3.4)
- [ ] Pas de localisation en arrière-plan ni de positions conservées (E3.1, E3.2)
- [ ] Comptes à partir de 13 ans (E3.5)
- [ ] Aucun SDK non essentiel sans consentement (E8.2)
- [ ] Billets : lien sortant seulement (E5.1, E5.2)
- [ ] Données périmées signalées, clauses de responsabilité licites (E8.4, E8.5)
- [ ] Conditions générales, avec l'usage professionnel des écrans, les motifs de suspension et l'interdiction d'évaluer un conducteur
- [ ] **Si les photos sont ouvertes** : modération préalable, floutage, EXIF, licence, signalement, motifs, points de contact (E4.1 à E4.8). Sinon, lancer sans photos.
- [ ] Pas de tirage au sort ni de lot (E7.2)

### Avant la montée en charge

- [ ] Échange écrit avec LETEC : identifiants, replay, usage du nom, accès Gold
- [ ] Relecture par un avocat des points [Avocat]
- [ ] Recherche de marques BOIP et EUIPO, dépôt du nom
- [ ] Audit d'accessibilité et déclaration publique
- [ ] Test de réidentification des jeux ouverts
- [ ] Réévaluation du DPO, du statut de petite entreprise (DSA et accessibilité), assurance
- [ ] Versions néerlandaise et allemande des textes
- [ ] Exercice de violation de données

### Souhaitable

- [ ] Mode mineur renforcé, consentement parental vérifié si des comptes avant 13 ans sont voulus
- [ ] Rapport de transparence volontaire
- [ ] Contrat de distribution de billets avec l'OTW
- [ ] Veille : Digital Omnibus, réservation multimodale, PSR, responsabilité des produits, protection des mineurs

## 12. Points non vérifiés

- Signification et stabilité de l'identifiant de véhicule du flux LETEC.
- Enregistrements de marques de TEC ; droit Benelux des marques.
- Loi de 1851 sur les loteries et dispositions pénales actuelles.
- Texte des articles 5 à 7, 13, 25, 28 et 32 à 34 du RGPD cités par leur objet, sans relecture mot à mot.
- Position de l'APD sur la publication d'historiques de véhicules de transport public.
- Publication au Journal officiel de DSP3 et du PSR ; loi belge transposant la directive 2024/2853.
- Existence de conditions de revente propres à LETEC en dehors des documents publics consultés.
- Licences wallonnes par défaut prises en exécution du décret de 2022 : arrêté non trouvé.

## 13. Sources (consultées le 23 décembre 2026)

- **[S1]** Belgian Mobility, conditions d'utilisation (mise à jour décembre 2025, effet 1er janvier 2026) : https://data.belgianmobility.io/fr/terms.html ; FAQ : https://data.belgianmobility.io/en/faq.html ; catalogue : https://data.belgianmobility.io/fr/data.html
- **[S2]** Creative Commons BY 4.0 : https://creativecommons.org/licenses/by/4.0/legalcode.fr
- **[S3]** Décret wallon du 24 novembre 2022 (M.B. 29 décembre 2022) : https://www.ejustice.just.fgov.be/eli/decret/2022/11/24/2022207332/moniteur ; directive (UE) 2019/1024 : https://eur-lex.europa.eu/eli/dir/2019/1024/oj
- **[S4]** Décret wallon du 3 septembre 2026 modifiant le décret du 21 décembre 1989 (M.B. 28 septembre 2026), NUMAC 2026007016 : https://www.ejustice.just.fgov.be/cgi/article_body.pl?language=fr&caller=summary&pub_date=2026-09-28&numac=2026007016 (extrait lu, texte tronqué ; date d'entrée en vigueur non vérifiée)
- **[S5]** Règlement délégué (UE) 2017/1926, version consolidée au 4 mars 2024 : https://eur-lex.europa.eu/eli/reg_del/2017/1926/2024-03-04
- **[S6]** Arrêté royal du 9 décembre 2026 (M.B. 16 décembre 2026), NUMAC 2026008421 ; loi du 25 juin 2026 (M.B. 30 juillet 2026), NUMAC 2026005472 (titre lu seulement)
- **[S7]** RGPD, règlement (UE) 2016/679 : https://eur-lex.europa.eu/eli/reg/2016/679/oj
- **[S8]** CJUE, 9 novembre 2023, C-319/22 : https://eur-lex.europa.eu/legal-content/FR/TXT/?uri=CELEX:62022CJ0319
- **[S9]** CJUE, 4 septembre 2025, C-413/23 P : https://eur-lex.europa.eu/legal-content/FR/TXT/?uri=CELEX:62023CJ0413 (rendu sur le règlement (UE) 2018/1725, aux notions équivalentes)
- **[S10]** APD, Chambre Contentieuse : 15/2023 https://www.autoriteprotectiondonnees.be/publications/decision-quant-au-fond-n-15-2023.pdf ; 61/2025 https://www.autoriteprotectiondonnees.be/publications/decision-quant-au-fond-n0-61-2025.pdf ; 188/2022 https://www.autoriteprotectiondonnees.be/publications/decision-quant-au-fond-n-188-2022.pdf ; 35/2024 https://www.autoriteprotectiondonnees.be/publications/ordonnance-n-35-2024.pdf (fiches de synthèse lues)
- **[S11]** Digital Omnibus, 2025/0360(COD) : https://www.europarl.europa.eu/legislative-train/theme-a-new-plan-for-europe-s-sustainable-prosperity-and-competitiveness/file-digital-package (résultat de recherche ; état d'avancement de source secondaire)
- **[S12]** Loi du 30 juillet 2018, art. 7 et 10/2 : https://www.ejustice.just.fgov.be/eli/loi/2018/07/30/2018040581/justel
- **[S13]** Presse, mineurs et réseaux sociaux, 16 septembre 2026 : https://www.dhnet.be/dernieres-depeches/2026/09/16/protection-des-jeunes-en-ligne-lue-passe-a-laction-CUFGRIYQIZBF7K2PDOB2SN3N7Q/ (résultat de recherche)
- **[S14]** APD, décision du Secrétariat général 01/2019 : https://www.autoriteprotectiondonnees.be/publications/decision-n-01-2019-du-16-janvier-2019.pdf
- **[S15]** Code de droit économique, art. VI.45, VI.53, VI.61/2, VI.83, VI.97, VI.100, VI.103, XI.167, XI.174, XII.6, XII.13, coordination au 4 août 2026 : https://www.ejustice.just.fgov.be/eli/loi/2013/02/28/2013A11134/justel
- **[S16]** DSA, règlement (UE) 2022/2065 : https://eur-lex.europa.eu/eli/reg/2022/2065/oj
- **[S17]** IBPT, Digital Services Act : https://www.ibpt.be/consommateurs/le-digital-services-act-en-bref (résultat de recherche)
- **[S18]** Apple, App Review Guidelines : https://developer.apple.com/app-store/review/guidelines/ ; Google Play, paiements : https://support.google.com/googleplay/android-developer/answer/9858738 ; informations publiques : https://support.google.com/googleplay/android-developer/answer/9514050 (dernière page : résultat de recherche)
- **[S19]** LETEC, conditions des titres de transport : https://www.letec.be/View/Conditions_Generales_dUtilisation_des_titres_de_transport_TEC/3925
- **[S20]** PSD2, directive (UE) 2015/2366, art. 3 et 37 : https://eur-lex.europa.eu/eli/dir/2015/2366/oj ; DSP3 et PSR : https://www.stibbe.com/publications-and-insights/what-changes-now-that-parliament-has-adopted-psd3-and-the-psr (résultat de recherche)
- **[S21]** Proposition COM(2026) 231, 2026/0113(COD) : https://oeil.europarl.europa.eu/oeil/en/document-summary?id=1901774 (résultat de recherche)
- **[S22]** LETEC, conditions du site et de l'application (version du 1er juin 2020) : https://www.letec.be/View/Conditions_Generales_dUtilisation/3547
- **[S23]** Règlement (UE) 2017/1001 : https://eur-lex.europa.eu/eli/reg/2017/1001/oj
- **[S24]** Commission des jeux de hasard, FAQ : https://www.gamingcommission.be/en/faqs-on-the-organisation-of-games-of-chance-or-betting
- **[S25]** Directive (UE) 2019/882 : https://eur-lex.europa.eu/eli/dir/2019/882/oj ; loi du 5 novembre 2023 (M.B. 28 novembre 2023) : https://www.ejustice.just.fgov.be/eli/loi/2023/11/05/2023046827/moniteur ; décret wallon du 16 février 2023, NUMAC 2023040909 (titre lu) ; décret wallon du 2 mai 2019 : https://www.ejustice.just.fgov.be/eli/decret/2019/05/02/2019203962/justel
- **[S26]** Code civil, livre 6, art. 6.5 : https://www.ejustice.just.fgov.be/eli/loi/2024/02/07/2024001600/justel
- **[S27]** Directive (UE) 2024/2853 : https://eur-lex.europa.eu/eli/dir/2024/2853/oj ; état belge : https://www.linklaters.com/insights/blogs/productliabilitylinks/2026/belgium-moves-to-transpose-new-product-liability-directive
- **[M1]** Infomaniak, accord sur le traitement des données, et réglages de messagerie : voir les sources de `docs/mail.md` (page de l'accord non ouverte, à lire avant de l'accepter).
