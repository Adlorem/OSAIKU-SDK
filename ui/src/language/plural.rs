//! The forms a counted noun takes. One message holds all of them, separated by
//! `|`, in the order given here: "file|files" in English, "plik|pliki|plików"
//! in Polish. A language without a rule of its own has the two of English.

/// How many forms a counted message of this language has.
pub fn forms(language: &str) -> usize {
    match primary(language) {
        "hu" | "tr" => 1,
        "cs" | "hr" | "lt" | "lv" | "pl" | "ro" | "ru" | "sk" | "sr" | "uk" => 3,
        "sl" => 4,
        _ => 2,
    }
}

/// Which of them stands with this number.
pub fn form(language: &str, n: u64) -> usize {
    let (ones, tens) = (n % 10, n % 100);
    let teen = (11..=19).contains(&tens);
    let few = (2..=4).contains(&ones) && !teen;
    match primary(language) {
        // The noun after a number stays in the singular.
        "hu" | "tr" => 0,
        "cs" | "sk" => match n {
            1 => 0,
            2..=4 => 1,
            _ => 2,
        },
        "pl" => match n {
            1 => 0,
            _ if few => 1,
            _ => 2,
        },
        "hr" | "ru" | "sr" | "uk" => match ones {
            1 if !teen => 0,
            _ if few => 1,
            _ => 2,
        },
        "lt" => match ones {
            1 if !teen => 0,
            2..=9 if !teen => 1,
            _ => 2,
        },
        // One, some, and the genitive after a round number or a teen.
        "lv" => match ones {
            1 if !teen => 0,
            0 => 2,
            _ if teen => 2,
            _ => 1,
        },
        "ro" => match n {
            1 => 0,
            _ if n == 0 || (1..=19).contains(&tens) => 1,
            _ => 2,
        },
        "sl" => match tens {
            1 => 0,
            2 => 1,
            3 | 4 => 2,
            _ => 3,
        },
        "is" | "mk" => usize::from(ones != 1 || teen),
        "fr" => usize::from(n > 1),
        _ => usize::from(n != 1),
    }
}

/// The form for this number out of a counted message. A message with fewer
/// forms than the language has ends with the one for every other number.
pub fn choose<'a>(forms: &'a str, language: &str, n: u64) -> &'a str {
    let wanted = form(language, n);
    let mut last = forms;
    for (i, part) in forms.split('|').enumerate() {
        last = part;
        if i == wanted {
            break;
        }
    }
    last
}

fn primary(language: &str) -> &str {
    language.split('-').next().unwrap_or(language)
}
