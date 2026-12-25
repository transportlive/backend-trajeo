# E-mails

Éteints par défaut (`MAIL_MODE=off`). Ce document dit comment les allumer, ce qui part, et ce que le serveur garde. Le contrat est dans `api-contract.md`, section « E-mails ».

## Mise en route avec Infomaniak

1. Créer dans le Manager une boîte pour l'envoi (par exemple `noreply@trajeo.be`) et une adresse lue par une personne (`contact@trajeo.be`). Accepter l'accord de traitement des données [5].
2. Changer le DNS de `trajeo.be`, voir plus bas. Attendre la propagation, 48 heures au plus [4].
3. Dans `.env`, qui n'entre jamais dans Git :

   ```
   MAIL_MODE=smtp
   MAIL_FROM=Trajeo <noreply@trajeo.be>
   MAIL_CONTACT=contact@trajeo.be
   SMTP_HOST=mail.infomaniak.com
   SMTP_PORT=465
   SMTP_SECURITY=tls
   SMTP_USER=noreply@trajeo.be
   SMTP_PASSWORD=
   ```

   Le propriétaire tape le mot de passe lui-même. Ou bien `SMTP_PASSWORD_FILE` nomme un fichier, par exemple un secret Docker monté dans `/run/secrets/`, lisible par l'utilisateur du conteneur. `SITE_URL` est obligatoire : les liens y mènent. `SMTP_PORT=587` avec `starttls` marche aussi [1].
4. Régler `MAIL_DAILY_LIMIT` sous la limite de l'offre : 200 destinataires par adresse et par 24 heures glissantes pour les petites offres, 500 pour les autres [2].
5. Redémarrer, créer un compte d'essai avec une adresse à soi, chercher `e-mail sent` dans le journal, puis lire dans le message reçu que SPF, DKIM et DMARC sont à `pass`.

Un réglage faux arrête le démarrage. Un mot de passe refusé ou un serveur absent ne l'arrête pas : le journal dit `mail server not reached`, et les messages attendent.

## DNS de `trajeo.be`

Le domaine déclare aujourd'hui qu'il n'envoie aucun e-mail (SPF `-all` seul, DMARC `reject`) : les messages seraient refusés. Valeurs d'Infomaniak :

| Enregistrement | Nom | Valeur |
|---|---|---|
| SPF, TXT | `trajeo.be` | `v=spf1 include:spf.infomaniak.ch -all` [3]. Un seul enregistrement SPF : remplacer l'ancien, ne pas en ajouter un second |
| DKIM, TXT | `<sélecteur>._domainkey.trajeo.be` | Sélecteur et clé affichés par le Manager, Sécurité globale > DKIM ; posés tout seuls si la zone DNS est chez Infomaniak [6] |
| DMARC, TXT | `_dmarc.trajeo.be` | Garder `p=reject` seulement quand DKIM passe. Pour commencer : `v=DMARC1; p=none; rua=mailto:contact@trajeo.be`, puis `quarantine`, puis `reject` [4] |
| MX | `trajeo.be` | Ceux du Manager, pour recevoir les réponses. Retirer un éventuel MX vide (`0 .`) |

Les valeurs peuvent changer : celles que montre le Manager l'emportent. Si DMARC a un `sp=` ou un alignement strict (`adkim=s`, `aspf=s`), l'adresse de `MAIL_FROM` doit être sur `trajeo.be` exactement.

## Ce qui part

Mot de passe oublié, confirmation d'adresse, avis de changement de mot de passe ou d'adresse (à l'ancienne, si elle était confirmée), réponse à une demande d'administration, suspension, réactivation et suppression par un administrateur, rappel quotidien aux administrateurs dont l'adresse est confirmée (après 8 heures, seulement si des demandes attendent). En français, néerlandais ou anglais selon le compte. Texte simple et HTML sans image, sans contenu distant et sans suivi.

## Comment

- La requête écrit une ligne dans la table `mails`, dans la même transaction que l'événement. Une tâche envoie ensuite, un message à la fois : une panne du serveur de messagerie ne ralentit personne.
- Le texte et le secret du lien sont fabriqués au moment de l'envoi. La base ne contient que l'empreinte du lien. La ligne disparaît dès que le message est parti.
- Serveur absent ou mot de passe refusé : aucun essai n'est compté, nouvel essai après 30 secondes, puis de plus en plus tard, jusqu'à 15 minutes. Refus temporaire : 6 essais. Refus définitif : abandon. Coupure pendant l'envoi : le message a pu arriver, 3 essais au plus, avec le même `Message-ID`.
- Échéance : 30 minutes pour un mot de passe, 12 heures pour une confirmation ou un rappel, 3 jours pour le reste.
- Arrêt du service au milieu d'un envoi : la ligne est reprise 10 minutes après. La personne peut recevoir deux fois le même message, jamais zéro.
- Limite du jour (`MAIL_DAILY_LIMIT`, 150), en trois parts qui ne se prennent rien :

  | Part | Sur 150 | Dedans |
  |---|---|---|
  | Mots de passe oubliés | 75 | 38 au plus pour des adresses jamais confirmées, 60 avec les adresses confirmées, le reste pour les appareils connus |
  | Confirmations d'adresse | 45 | |
  | Avis et réponses | 30 | 11 au plus pour des changements vers une adresse jamais confirmée, 21 pour tous les changements, le reste pour les décisions des administrateurs |

  Une part à 80 % écrit `e-mails of the day almost used` dans le journal, avec son nom, et un avertissement dans l'app, Administration > Statistiques. Si ce sont de vraies inscriptions, relever la limite, sous celle de l'offre. **45 confirmations par jour : à relever avant une annonce publique.**

## Sources

Consultées le 25 décembre 2026. La ligne marquée * vient du résumé d'une recherche, la page n'a pas été ouverte : à relire.

1. Ports et protocoles : https://www.infomaniak.com/fr/support/faq/468/service-mail-configurer-les-ports-et-protocoles-de-messagerie-imap-smtp-pop3-pour-un-client
2. Limites d'envoi : https://www.infomaniak.com/en/support/faq/2065/understanding-the-limits-on-outgoing-emails-per-24-hours
3. SPF : https://www.infomaniak.com/en/support/faq/2199/manage-spf-records
4. DMARC : https://www.infomaniak.com/en/support/faq/1552/dmarc-registration
5. Accord de traitement des données * : https://www.infomaniak.com/documents/privacy/DPA/Accord_sur_le_traitement_des_donnees_(DPA).pdf
6. DKIM : https://www.infomaniak.com/fr/support/faq/2692
