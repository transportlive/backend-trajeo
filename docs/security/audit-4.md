# Audit de sécurité, quatrième passage : comptes, administration et écrans

Date : 25 décembre 2026. Essais de l'auditeur sur une version compilée, 512 Mo, 2 processeurs, mode rejeu. Rien de critique ni d'élevé : 2 constats moyens, 11 faibles. Aucun moyen trouvé de devenir administrateur sans décision, ni de lire l'écran ou la demande d'un autre.

« Après » : les scripts de l'auditeur, rejoués par le développeur sur l'image corrigée et adaptés au nouveau contrat (`requestId`, `currentPassword`, comptes de plus de trois jours). L'auditeur n'a pas contre-vérifié. Les essais automatiques sont dans `tests/roles_security.rs` et `tests/boards.rs`.

| # | Constat | Avant | Après |
|---|---|---|---|
| M1 | Accepter une demande ou réactiver sans mot de passe | 204 et 200 | Accepter : 403. Réactiver : 415 sans corps, 403 avec un mauvais mot de passe. Refuser n'en demande pas |
| M2 | Mot de passe d'un administrateur deviné depuis plusieurs adresses | 300 essais, 300 réponses 403, aucune trace | 10 réponses 403, puis 401 : la session est fermée après 20 erreurs du compte (10 avaient déjà eu lieu). 20 lignes au journal. La connexion reste possible |
| L1 | Demande changée entre la lecture et la décision | 204 | 409 `request_changed` |
| L2 | Session ouverte pendant une suspension | Vivante après réactivation, 12 fois sur 12 | 0 sur 12, aucun jeton d'API laissé |
| L3 | Administrateur suspendu qui finit une action | 3 fois sur 10 | 0 sur 10 |
| L4 | Administrateur qui agit sur un autre ; nom perdu au journal | 204 ; nom vide après son départ | 403 `other_admin` ; nom du moment et numéro gardés. Seul `set-admin` retire un administrateur |
| L5 | Caractères qui inversent le sens d'écriture | Acceptés dans le nom et l'e-mail | 400 |
| L6 | Centre d'une zone retrouvé par les distances | À 0,3 m près | À 17 m près dans cet essai. Tout est calculé depuis un point arrondi à environ 50 m |
| L7 | 200 comptes neufs ferment la file des demandes | 200 en attente, puis 503 | 205 refus : compte de trois jours exigé. Limite par adresse, et refus de plusieurs demandes à la fois |
| L8 | Porteur d'un lien qui bloque le vrai écran | 33 refus sur 40 | 40 réponses sur 40, pendant 1 064 demandes de quatre adresses |
| L9 | `set-admin --revoke` sur un autre type de compte | Compte rétrogradé | Refusé, type affiché |
| L10 | Écrans au-delà de la limite après un changement de type | 10 écrans affichés | 5, les plus anciens |
| L11 | Tous les e-mails lisibles avec une session, sans trace | E-mails entiers | Masqués dans les listes, entiers sur la page d'un compte ; nombre de comptes ouverts noté chaque jour |

**Remarques suivies.** Le message de suspension dit où demander ses données. L'export d'un administrateur contient ses actions. Les comptes actifs du jour ne sont plus montrés. La recherche ignore la casse des lettres accentuées. Le README demande de copier `bus.db` avant une mise à jour.

**Ce qui reste possible**

- Une zone reste connue à quelques dizaines de mètres : ne la centrez pas sur un domicile.
- Une session volée peut encore lire la page de chaque compte, une à une. Le journal n'en montre que le nombre par jour. Des recherches répétées permettent aussi de deviner un e-mail masqué.
- Une session volée peut fermer la session de l'administrateur, pas l'empêcher de se reconnecter.
- Les erreurs à la connexion ne vont pas au journal d'administration, seulement celles d'une session ouverte.
- Des comptes de plus de trois jours, depuis beaucoup d'adresses, peuvent encore remplir la file.
- Le motif d'une suspension est gardé un an, même après la suppression du compte. L'app demande de ne pas y écrire de nom.
