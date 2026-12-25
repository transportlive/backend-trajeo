# Connexion d'une télévision par un code : menaces et essais

Date : 25 décembre 2026. Essais du développeur contre son propre travail, avec un script, sur l'image compilée : 512 Mo, 2 processeurs, mode rejeu, limites de production. Ce n'est pas un audit indépendant. Les essais automatiques sont dans `tests/televisions.rs` et `boards/televisions/codes.rs`.

## Comment cela marche

1. La télévision ouvre `/tv`. Elle reçoit un code à montrer et un secret d'attente qu'elle garde pour elle.
2. Le commerçant tape le code dans son compte, voit de quelle télévision il s'agit, puis confirme.
3. La télévision échange son secret d'attente contre le secret de son écran. Ni le code, ni le commerçant, ni la liste des télévisions ne donnent ce secret.

Le code a 8 caractères parmi 22 (55 milliards de combinaisons), sans ceux que l'on confond : 0 O Q D, 1 I L, 2 Z, 5 S, 6 G, 8 B, U V. Il vaut 10 minutes et une seule fois. Les codes en attente sont en mémoire, hachés. La base ne garde que l'empreinte des secrets. Le code QR ne contient que l'adresse de la page, jamais le code : un QR envoyé par un inconnu ne connecte rien.

## Essais

| Attaque | Résultat |
|---|---|
| Deviner, un compte depuis 200 adresses, 200 codes | 10 essais comptés, 190 refus (429). Ensuite 1 par minute |
| Deviner, 20 comptes derrière une adresse, 200 codes | 30 essais comptés, 170 refus. Ensuite 5 par minute |
| Intercaler ses propres codes, justes, pour effacer ses erreurs | Sans effet : 10 essais, puis tout est refusé |
| 4 commerçants tapent le même code, 20 demandes en même temps, 20 fois | Toujours une seule connexion : 20 réussites, 380 « code inconnu » |
| Un commerçant connecte 20 télévisions en même temps | 10 acceptées, 10 refusées : la limite tient |
| Reprendre un code déjà utilisé | 404, pour le même compte comme pour un autre |
| Reprendre le secret d'attente après le premier affichage | 401 |
| Donner le code, ou un secret à la place d'un autre, ou dans l'adresse | 401 partout |
| Connecter à l'écran d'un autre, déconnecter la télévision d'un autre | 404 |
| Secret d'une télévision volé, 3 000 questions depuis 40 adresses | 1 221 réponses, puis refus. L'autre télévision du même écran : 20 réponses sur 20 |
| 100 codes demandés par une adresse | 20 donnés |
| 500 demandes d'un bloc de 250 adresses | 200 en attente au plus |
| 500 réseaux IPv6 d'un même client (/48) | 80 donnés |
| 8 000 secrets inventés | 130 lus, le reste refusé avant la base |
| 40 000 blocs d'adresses, 90 secondes | 10 000 en attente au plus, 35 Mo de mémoire. La télévision qui attendait déjà garde sa place (18 réponses sur 18). Les nouvelles sont presque toutes refusées (1 servie sur 18) pendant l'attaque |
| Codes et secrets cherchés dans le journal et les fichiers du serveur | Aucun |

L'essai des 40 000 blocs a montré qu'un refus coûtait trop cher : le serveur relisait toutes les places à chaque demande. Il le fait maintenant une fois par seconde au plus. Refus par seconde : environ 1 500 avant, 60 000 après.

**Chance de deviner.** Avec 100 télévisions en attente dans le pays, une adresse qui essaie toute la journée (7 200 codes) a environ une chance sur 76 000 d'en trouver une. Elle y gagne d'afficher son propre écran chez quelqu'un, rien d'autre.

## Ce qui reste possible

- **Lire le code en vitrine.** Un passant qui a un compte commerçant peut taper le code avant vous. Votre télévision affiche alors son écran, avec le nom qu'il a choisi. Vous le voyez tout de suite, votre code est refusé, et la télévision se déconnecte avec sa télécommande. Ne laissez pas une télévision sans écran dans une vitrine.
- **Se laisser convaincre.** Un commerçant peut taper le code qu'un inconnu lui envoie. La page de confirmation l'avertit et signale une autre connexion internet. L'inconnu ne verrait que cet écran, et le commerçant peut le couper seul.
- **Attaque répartie.** Des milliers de blocs d'adresses peuvent empêcher de nouvelles connexions tant que l'attaque dure. Les télévisions déjà connectées continuent.
- **Secret dans le navigateur.** Qui a accès aux données du navigateur de la télévision peut copier son secret. Il ouvre cet écran seulement ; la déconnexion l'arrête.
- **Même adresse.** `sameNetwork` compare des adresses publiques : vrai pour tous les clients d'un même Wi-Fi, faux avec un téléphone sur le réseau mobile. C'est une aide, pas une preuve.
