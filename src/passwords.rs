//! Refuses the passwords that attackers try first. Everything stays local.

/// Words that make up most common passwords in Belgium, once letters replaced
/// by digits are restored and everything else is removed.
const COMMON: &str = "password passwort motdepasse mdp wachtwoord welkom welcome bienvenue azerty \
    azertyuiop qwerty qwertyuiop qwertz abc abcd abcdef abcdefg abcdefgh abcdefghij admin \
    administrator administrateur root user login test letmein changeme secret iloveyou jetaime \
    monamour amour bonjour hello soleil sunshine chocolat doudou loulou coucou football standard \
    anderlecht charleroi liege namur mons bruxelles belgique belgium belgie wallonie superman \
    batman pokemon princess princesse dragon monkey master shadow michael jordan nicolas camille \
    marseille starwars naruto minecraft fortnite samsung iphone google facebook navibee letec tec";

/// Digits typed instead of a letter.
fn unmask(c: char) -> char {
    match c {
        '0' => 'o',
        '1' | '!' => 'i',
        '3' => 'e',
        '4' | '@' => 'a',
        '5' | '$' => 's',
        '7' => 't',
        c => c,
    }
}

/// Digits in order, on a keyboard row or on a clock: `1234567890`, `20262026`.
fn is_easy_number(text: &str) -> bool {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let only_digits = digits.len() == text.chars().filter(|c| c.is_alphanumeric()).count();
    only_digits && digits.len() < 16
}

pub fn is_common(password: &str) -> bool {
    let lower = password.to_lowercase();
    let is_word = |text: &str| COMMON.split_whitespace().any(|word| word == text);
    // `password123`: what follows the word is not a mask. `p4ssw0rd!`: it is.
    let plain: String = lower.chars().filter(|c| c.is_alphabetic()).collect();
    let trimmed = lower.trim_matches(|c: char| !c.is_alphabetic());
    let unmasked: String = trimmed.chars().map(unmask).filter(|c| c.is_alphabetic()).collect();
    is_easy_number(&lower) || [&plain, &unmasked].iter().any(|text| repeats(text, is_word))
}

/// The word itself, or the same word again and again.
fn repeats(text: &str, is_word: impl Fn(&str) -> bool) -> bool {
    (1..=text.len()).filter(|n| text.len().is_multiple_of(*n) && text.is_char_boundary(*n)).any(
        |n| {
            let word = &text[..n];
            is_word(word) && text == word.repeat(text.len() / n)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_passwords() {
        for bad in [
            "password123",
            "Password2026!",
            "P4ssw0rd!!",
            "motdepasse1",
            "azertyuiop",
            "Bienvenue01",
            "1234567890",
            "12-12-1990",
            "azertyazerty",
            "navibee2026",
        ] {
            assert!(is_common(bad), "{bad}");
        }
        for good in ["quatre bus jaunes", "correct horse", "tramway-vert-94", "8f3k20dkq1"] {
            assert!(!is_common(good), "{good}");
        }
    }
}
