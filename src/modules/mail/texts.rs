//! Every text of the e-mails, in French, Dutch and English.
//!
//! Subjects are ours, whole: nothing that a person wrote goes in a header.

use super::model::{Kind, Language, Ready};
use super::render::{Part, Texts};
use crate::core::mail::MailSettings;

/// In the order of `Language::ALL`: French, Dutch, English.
type Words = [&'static str; 3];

fn say(language: Language, words: Words) -> String {
    let [fr, nl, en] = words;
    match language {
        Language::Fr => fr,
        Language::Nl => nl,
        Language::En => en,
    }
    .to_owned()
}

const FOOTER: Words = [
    "Message automatique de Trajeo. Pour nous écrire : {contact}",
    "Automatisch bericht van Trajeo. Schrijf ons via {contact}",
    "Automatic message from Trajeo. To write to us: {contact}",
];

const NOT_ME: Words = [
    "Si ce n’est pas vous, écrivez-nous tout de suite à {contact}.",
    "Was u dit niet? Schrijf ons meteen via {contact}.",
    "If this was not you, write to us at once at {contact}.",
];

const CONTEST: Words = [
    "Vous n’êtes pas d’accord ? Répondez à ce message ou écrivez à {contact} : une personne relira la décision. Vous pouvez aussi y demander une copie de vos données. Vous gardez le droit de vous adresser à l’Autorité de protection des données et aux tribunaux.",
    "Gaat u niet akkoord? Antwoord op dit bericht of schrijf naar {contact}: een persoon bekijkt de beslissing opnieuw. U kunt daar ook een kopie van uw gegevens vragen. U kunt altijd terecht bij de Gegevensbeschermingsautoriteit en bij de rechtbank.",
    "Do you disagree? Reply to this message or write to {contact}: a person will look at the decision again. You can also ask there for a copy of your data. You keep the right to turn to the Data Protection Authority and to the courts.",
];

const REASON: Words = ["Motif :", "Reden:", "Reason:"];

/// To an address that nobody proved: it may be that of a stranger.
const REASON_ON_REQUEST: Words = [
    "Cette adresse n’a jamais été confirmée : nous ne donnons donc pas le motif ici. Demandez-le à {contact}.",
    "Dit adres is nooit bevestigd: daarom geven we de reden hier niet. Vraag ze via {contact}.",
    "This address was never confirmed, so the reason is not given here. Ask for it at {contact}.",
];

const SUBJECTS: [(Kind, Words); 11] = [
    (
        Kind::Password,
        ["Choisir un nouveau mot de passe", "Een nieuw wachtwoord kiezen", "Choose a new password"],
    ),
    (
        Kind::PasswordSuspended,
        ["Votre compte est suspendu", "Uw account is geschorst", "Your account is suspended"],
    ),
    (Kind::Address, ["Confirmez votre adresse", "Bevestig uw adres", "Confirm your address"]),
    (
        Kind::PasswordChanged,
        [
            "Votre mot de passe a été changé",
            "Uw wachtwoord is gewijzigd",
            "Your password was changed",
        ],
    ),
    (
        Kind::AddressChanged,
        [
            "L’adresse de votre compte a été changée",
            "Het adres van uw account is gewijzigd",
            "The address of your account was changed",
        ],
    ),
    (
        Kind::Suspended,
        [
            "Votre compte a été suspendu",
            "Uw account is geschorst",
            "Your account has been suspended",
        ],
    ),
    (
        Kind::Reactivated,
        ["Votre compte est réactivé", "Uw account is weer actief", "Your account is active again"],
    ),
    (
        Kind::Deleted,
        ["Votre compte a été supprimé", "Uw account is verwijderd", "Your account was deleted"],
    ),
    (
        Kind::RequestAccepted,
        ["Votre demande est acceptée", "Uw aanvraag is aanvaard", "Your request is accepted"],
    ),
    (
        Kind::RequestRefused,
        ["Réponse à votre demande", "Antwoord op uw aanvraag", "Answer to your request"],
    ),
    (
        Kind::Waiting,
        [
            "Des demandes attendent une réponse",
            "Er wachten aanvragen op een antwoord",
            "Requests are waiting for an answer",
        ],
    ),
];

const PASSWORD: Words = [
    "Quelqu’un, sans doute vous, a demandé un nouveau mot de passe pour le compte Trajeo de cette adresse.",
    "Iemand, waarschijnlijk u, vroeg een nieuw wachtwoord voor het Trajeo-account met dit adres.",
    "Someone, probably you, asked for a new password for the Trajeo account with this address.",
];
const PASSWORD_BUTTON: Words =
    ["Choisir un mot de passe", "Een wachtwoord kiezen", "Choose a password"];
const PASSWORD_LIMITS: Words = [
    "Ce lien marche une seule fois, pendant 30 minutes. Ne le transmettez à personne.",
    "Deze link werkt één keer, gedurende 30 minuten. Geef hem aan niemand door.",
    "This link works once, for 30 minutes. Do not pass it on to anyone.",
];
const PASSWORD_IGNORE: Words = [
    "Vous n’avez rien demandé ? Ignorez ce message : rien ne change.",
    "Hebt u niets gevraagd? Negeer dit bericht: er verandert niets.",
    "Did you not ask for this? Ignore this message: nothing changes.",
];
const PASSWORD_SUSPENDED: Words = [
    "Quelqu’un, sans doute vous, a demandé un nouveau mot de passe. Le compte de cette adresse est suspendu : un nouveau mot de passe ne l’ouvrirait pas.",
    "Iemand, waarschijnlijk u, vroeg een nieuw wachtwoord. Het account met dit adres is geschorst: met een nieuw wachtwoord gaat het niet open.",
    "Someone, probably you, asked for a new password. The account with this address is suspended: a new password would not open it.",
];
const ADDRESS: Words = [
    "Un compte Trajeo utilise cette adresse. Si c’est le vôtre, confirmez-la : vous pourrez alors retrouver votre compte si vous oubliez le mot de passe.",
    "Een Trajeo-account gebruikt dit adres. Is het van u, bevestig het dan: zo krijgt u uw account terug als u uw wachtwoord vergeet.",
    "A Trajeo account uses this address. If it is yours, confirm it: you can then get your account back if you forget the password.",
];
const ADDRESS_BUTTON: Words =
    ["Confirmer mon adresse", "Mijn adres bevestigen", "Confirm my address"];
const ADDRESS_LIMITS: Words = [
    "Ce lien marche une seule fois, pendant 24 heures, une fois connecté à ce compte.",
    "Deze link werkt één keer, gedurende 24 uur, als u bij dit account bent aangemeld.",
    "This link works once, for 24 hours, when you are signed in to this account.",
];
const ADDRESS_NOT_MINE: Words = [
    "Vous n’avez pas créé ce compte ? Ne confirmez pas. Pour reprendre votre adresse, ouvrez Trajeo et choisissez « Mot de passe oublié ? ».",
    "Hebt u dit account niet gemaakt? Bevestig dan niet. Om uw adres terug te nemen, opent u Trajeo en kiest u “Wachtwoord vergeten?”.",
    "Did you not create this account? Do not confirm. To take your address back, open Trajeo and choose “Forgot your password?”.",
];
const PASSWORD_CHANGED: Words = [
    "Le mot de passe de votre compte Trajeo vient d’être changé. Tous les appareils ont été déconnectés et les jetons d’API supprimés.",
    "Het wachtwoord van uw Trajeo-account is net gewijzigd. Alle toestellen zijn afgemeld en de toegangstokens verwijderd.",
    "The password of your Trajeo account has just been changed. Every device was signed out and the access tokens were deleted.",
];
const PASSWORD_KEEPS: Words = [
    "Les télévisions connectées à vos écrans continuent : elles n’ouvrent pas votre compte. Pour en déconnecter une, allez dans « Mes écrans ».",
    "De televisies met uw schermen blijven werken: ze geven geen toegang tot uw account. Eén ervan afkoppelen doet u bij “Mijn schermen”.",
    "The televisions connected to your screens go on: they do not open your account. To disconnect one, go to “My screens”.",
];
const ADDRESS_CHANGED: Words = [
    "Votre compte Trajeo utilise maintenant une autre adresse. Il n’enverra plus rien à celle-ci.",
    "Uw Trajeo-account gebruikt nu een ander adres. Naar dit adres sturen we niets meer.",
    "Your Trajeo account now uses another address. It will send nothing more to this one.",
];
const SUSPENDED: Words = [
    "Un administrateur de Trajeo a suspendu votre compte. Vos données sont gardées, mais vous ne pouvez plus vous connecter, et vos écrans et jetons d’API ne marchent plus.",
    "Een beheerder van Trajeo heeft uw account geschorst. Uw gegevens blijven bewaard, maar u kunt zich niet meer aanmelden, en uw schermen en toegangstokens werken niet meer.",
    "An administrator of Trajeo suspended your account. Your data is kept, but you cannot sign in any more, and your screens and access tokens no longer work.",
];
const REACTIVATED: Words = [
    "Votre compte Trajeo est réactivé. Vous pouvez vous connecter de nouveau. Vos écrans marchent, vos jetons d’API sont à recréer.",
    "Uw Trajeo-account is weer actief. U kunt zich opnieuw aanmelden. Uw schermen werken, uw toegangstokens moet u opnieuw maken.",
    "Your Trajeo account is active again. You can sign in. Your screens work; your access tokens must be created again.",
];
const DELETED: Words = [
    "Un administrateur de Trajeo a supprimé votre compte et ses données. Le motif est gardé un an dans le journal des administrateurs.",
    "Een beheerder van Trajeo heeft uw account en de gegevens ervan verwijderd. De reden blijft een jaar in het logboek van de beheerders.",
    "An administrator of Trajeo deleted your account and its data. The reason is kept for a year in the administrators’ log.",
];
const ACCEPTED: Words = [
    "Votre demande de compte administration est acceptée. Vous pouvez créer vos écrans et vos vigies dans Trajeo.",
    "Uw aanvraag voor een overheidsaccount is aanvaard. U kunt uw schermen en controleborden maken in Trajeo.",
    "Your request for a public authority account is accepted. You can create your screens and control boards in Trajeo.",
];
const REFUSED: Words = [
    "Votre demande de compte administration n’est pas acceptée. Votre compte reste comme avant, et vous pouvez faire une nouvelle demande.",
    "Uw aanvraag voor een overheidsaccount is niet aanvaard. Uw account blijft zoals het was, en u kunt een nieuwe aanvraag doen.",
    "Your request for a public authority account is not accepted. Your account stays as it was, and you can send another request.",
];
const FOR: Words = ["Organisation :", "Organisatie:", "Organisation:"];
const ANSWER: Words = ["Réponse :", "Antwoord:", "Answer:"];
const IN_APP: Words = [
    "La réponse complète est dans l’app, page « Type de compte ».",
    "Het volledige antwoord staat in de app, op de pagina “Soort account”.",
    "The full answer is in the app, on the “Type of account” page.",
];

fn waiting(language: Language, count: u32) -> String {
    match (language, count) {
        (Language::Fr, 1) => "Une demande d’administration attend une réponse.".to_owned(),
        (Language::Fr, n) => format!("{n} demandes d’administrations attendent une réponse."),
        (Language::Nl, 1) => "Eén aanvraag van een overheid wacht op een antwoord.".to_owned(),
        (Language::Nl, n) => format!("{n} aanvragen van overheden wachten op een antwoord."),
        (Language::En, 1) => {
            "One request from a public authority is waiting for an answer.".to_owned()
        }
        (Language::En, n) => {
            format!("{n} requests from public authorities are waiting for an answer.")
        }
    }
}

const WAITING_WHERE: Words = [
    "Elles sont dans l’app, page « Administration de l’app ». Ce rappel part une fois par jour au plus.",
    "U vindt ze in de app, op de pagina “Beheer van de app”. Deze herinnering komt hoogstens één keer per dag.",
    "They are in the app, on the “Administration of the app” page. This reminder is sent once a day at most.",
];

/// Address of the page of a link: the secret comes after the `#`, which no browser sends
/// to a server.
fn page(site: &str, kind: Kind, secret: &str) -> String {
    let page = if kind == Kind::Address { "confirm" } else { "reset" };
    format!("{site}/account/{page}#{secret}")
}

pub fn texts(ready: &Ready, settings: &MailSettings) -> Texts {
    let language = ready.language;
    let word = |words: Words| say(language, words).replace("{contact}", &settings.contact);
    let text = |words: Words| Part::Text(word(words));
    let button = |words: Words| {
        let secret = ready.link.as_deref().unwrap_or_default();
        Part::Button(word(words), page(&settings.site, ready.kind, secret))
    };
    let quote = |title: Words, said: &Option<String>| {
        said.iter().flat_map(|said| [text(title), Part::Quote(said.clone())]).collect::<Vec<_>>()
    };
    let content = &ready.content;
    let decision = |first: Words| {
        let mut parts = vec![text(first)];
        match &content.text {
            None => parts.push(text(REASON_ON_REQUEST)),
            said => parts.extend(quote(REASON, said)),
        }
        parts.push(text(CONTEST));
        parts
    };
    let request = |first: Words| {
        let mut parts = vec![text(first)];
        parts.extend(quote(FOR, &content.organisation));
        parts.extend(quote(ANSWER, &content.text));
        parts.push(text(IN_APP));
        parts
    };
    let paragraphs = match ready.kind {
        Kind::Password => {
            vec![
                text(PASSWORD),
                button(PASSWORD_BUTTON),
                text(PASSWORD_LIMITS),
                text(PASSWORD_IGNORE),
            ]
        }
        Kind::PasswordSuspended => vec![text(PASSWORD_SUSPENDED), text(CONTEST)],
        Kind::Address => {
            vec![
                text(ADDRESS),
                button(ADDRESS_BUTTON),
                text(ADDRESS_LIMITS),
                text(ADDRESS_NOT_MINE),
            ]
        }
        Kind::PasswordChanged => vec![text(PASSWORD_CHANGED), text(PASSWORD_KEEPS), text(NOT_ME)],
        Kind::AddressChanged => vec![text(ADDRESS_CHANGED), text(NOT_ME)],
        Kind::Suspended => decision(SUSPENDED),
        Kind::Reactivated => vec![text(REACTIVATED)],
        Kind::Deleted => decision(DELETED),
        Kind::RequestAccepted => request(ACCEPTED),
        Kind::RequestRefused => request(REFUSED),
        Kind::Waiting => {
            let count = content.count.unwrap_or(1);
            vec![Part::Text(waiting(language, count)), text(WAITING_WHERE)]
        }
    };
    let subject = SUBJECTS.iter().find(|(kind, _)| *kind == ready.kind);
    Texts {
        subject: subject.map(|(_, words)| word(*words)).unwrap_or_default(),
        paragraphs,
        footer: word(FOOTER),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::mail::model::Content;

    fn settings() -> MailSettings {
        let get = |name: &str| (name == "MAIL_FROM").then(|| "T <noreply@trajeo.example>".into());
        MailSettings::from_lookup(&get, false, Some("https://trajeo.example")).unwrap()
    }

    /// Three different texts, no name left to fill in, and a link where there is one.
    #[test]
    fn every_message_is_written_in_each_language() {
        for kind in Kind::ALL {
            let written = Language::ALL.map(|language| {
                let content = Content { text: Some("why".into()), ..Content::default() };
                let link = kind.link().map(|_| "secret".to_owned());
                let address = "a@b.example".to_owned();
                let ready = Ready { kind, address, language, content, link, sending: 0 };
                let texts = texts(&ready, &settings());
                let plain = super::super::render::plain(&texts);
                assert!(!texts.subject.is_empty() && !plain.contains(['{', '}']), "{kind:?}");
                assert_eq!(plain.contains("#secret"), kind.link().is_some(), "{kind:?}");
                (texts.subject, plain)
            });
            let [fr, nl, en] = &written;
            assert!(fr.1 != nl.1 && nl.1 != en.1 && fr.1 != en.1, "{kind:?}");
            assert!(fr.0 != nl.0 && nl.0 != en.0, "{kind:?}");
        }
    }
}
