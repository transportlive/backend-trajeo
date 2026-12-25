# Sécurité des e-mails et du mot de passe oublié

Date : 25 décembre 2026. Écrit par le développeur, pas par un auditeur. Chaque ligne « essayé » a un essai dans `tests/mail.rs`, `tests/recovery.rs` ou à côté du code, contre un petit serveur SMTP local ; aucun vrai serveur n'a été contacté.

| Risque | Réponse | Essayé |
|---|---|---|
| Savoir si une adresse a un compte | `forgotten` écrit la même ligne et répond 202 dans tous les cas ; la recherche se fait à l'envoi | Oui : réponses identiques, temps médians comparés sur 200 demandes de chaque sorte |
| Deviner ou réutiliser un lien | 256 bits au hasard, empreinte seule en base, 30 minutes, une fois ; annulé par tout changement d'adresse ou de mot de passe et par une suspension | Oui, dont six usages au même moment : un seul réussit |
| Lien dans un journal | Secret après le `#`, envoyé dans le corps d'un POST | Oui, dans la base ; l'adresse des requêtes ne le contient jamais |
| Remplir une boîte | Compteur par boîte en base, qui survit à un redémarrage, plus une limite par adresse IP et par compte | Oui : 60 demandes, 5 messages en un jour |
| Empêcher la vraie personne de recevoir son lien | Compteur à part pour un appareil qui s'est déjà connecté ; cinquième de la limite du jour réservé | Oui |
| Adresse inscrite par un autre | Le lien libère l'adresse sans ouvrir le compte ; confirmer demande une session du compte | Oui |
| En-têtes ou liens écrits par une personne | Aucun texte de personne dans un en-tête ; échappement HTML ; points, `@` et `://` coupés pour qu'aucun logiciel n'en fasse un lien ; le nom du compte n'est jamais écrit | Oui |
| Message lu en route vers le fournisseur | TLS obligatoire, certificat vérifié, jamais de repli en clair | Oui : autre autorité refusée, serveur sans STARTTLS refusé |
| Mot de passe SMTP divulgué | Masqué dans les réglages, jamais dans une erreur ni dans le journal ; les mots du serveur SMTP ne sont pas journalisés | Oui, pour les réglages |

**Choix : un nouveau mot de passe supprime aussi les jetons d'API.** Qui connaissait l'ancien a pu en créer, et le changement depuis le compte le fait déjà.

**Ce qui reste possible**

- Qui lit la boîte d'une personne peut prendre son compte, y compris celui d'un administrateur : protéger ces boîtes par un second facteur.
- L'inscription dit encore qu'une adresse est prise (F18 du premier audit), avec la même limite qu'avant. Répondre pareil demanderait de ne plus ouvrir la session à l'inscription.
- Une personne dont l'adresse n'a jamais été confirmée, sur un nouvel appareil et sans son mot de passe, ne retrouve pas son compte : rien ne la distingue du vrai propriétaire de la boîte.
- Des inconnus peuvent user les 5 messages quotidiens d'une boîte. La personne garde ceux de ses appareils connus.
- Beaucoup de demandes pour de vrais comptes, depuis beaucoup d'adresses, peuvent épuiser la limite du jour.
- Les messages restent dans la boîte de la personne et chez le fournisseur. Les retours (« adresse inconnue ») ne sont pas lus.
