# Sécurité : cinquième audit, et corrections

Date : 25 décembre 2026. Contre-revue de l'ensemble : e-mails, télévisions, alertes, partage d'un arrêt, langues. Rien de critique ni d'élevé : 1 constat moyen, 4 faibles, 4 remarques.

« Après » : les scripts de l'auditeur, rejoués par le développeur sur l'image corrigée ; pour les appareils oubliés de R4, un test automatique. L'auditeur n'a pas contre-vérifié.

| Constat | Avant | Après |
|---|---|---|
| N1, moyen. Un compte arrête les e-mails de tous pendant 24 heures et remplit la boîte d'un autre | 133 changements d'adresse sur 140 acceptés, 120 messages partis, dont 119 vers une même boîte. Puis 32 comptes depuis 4 adresses : la vraie personne ne reçoit pas son lien | 3 changements acceptés, 1 message. Après les 32 comptes, la vraie personne reçoit son lien. Avertissement dans le journal et dans les statistiques |
| N2, faible. Un avis perdu si un autre message part au même moment | Avis de suspension perdu 4 fois sur 4 | Reçu 4 fois sur 4 : un numéro de message ne sert plus deux fois |
| N3, faible. Les navigateurs d'un compte retardent les notifications des autres | Pendant 100 s, 4 comptes sur 5 ne reçoivent rien | Les 5 reçoivent tout. Un refus compte pour son abonnement ; le service n'est laissé en paix que si 5 comptes différents échouent |
| N4, faible. Un visiteur enlève les noms des arrêts partagés et des pages | 4 500 demandes sur 4 500 acceptées ; arrêts sans nom, 2 pages sur 4 refusées | 180 acceptées, 4 320 refusées. Un autre visiteur a tous les noms et toutes les pages |
| N5, faible. Le secret d'un lien reste dans l'historique du navigateur | L'adresse de l'historique marche pendant 30 minutes | Elle y reste, mais ne sert plus à rien dès la première ouverture |
| R1. Noms faits de lettres invisibles | Acceptés | Refusés |
| R2. Un lien d'écran demandé depuis 60 adresses | L'écran s'arrête un moment | Inchangé, voir plus bas |
| R3. Après un vol de session, le bon mot de passe du propriétaire est refusé | Refusé (429) après une nouvelle connexion | Accepté : les essais se comptent par session |
| R4. Après un nouveau mot de passe | Appareils connus gardés ; rien sur les télévisions | Appareils oubliés ; télévisions toujours connectées, et l'avis le dit |

**Ce qui reste possible**

- **R2.** Qui a le lien d'un écran et beaucoup d'adresses peut encore l'arrêter : le total des questions sur un lien est limité, pour protéger le serveur. Une télévision connectée avec un code a son propre compte et n'est pas touchée : préférez le code, et remplacez un lien qui a circulé.
- Beaucoup d'adresses ensemble peuvent encore épuiser les noms des arrêts partagés. Le lien marche alors, avec le seul titre « Trajeo » ; les pages pour les moteurs de recherche ne sont plus touchées.
- Un service de notifications qui refuse les messages de cinq comptes d'affilée est laissé en paix jusqu'au passage suivant. Ceux qui viennent d'échouer passent alors après les autres.
- Le reste sur les e-mails est dans `mail.md`.
