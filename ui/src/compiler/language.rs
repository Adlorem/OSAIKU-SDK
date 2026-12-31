//! Build an application's bounded catalog for use with native UI bindings: its
//! English text for the program, and a pack of any other language.
//! Inputs are the same UTF-8 resources signed in the application package.
use crate::language::{
    format::{identifier, parameters, string},
    pack::{Builder, Tag, MAX_COMPILED, MAX_SOURCE_BYTES, MAX_SOURCE_TEXTS},
};
use crate::symbol;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

pub struct CompiledCatalog<'a> {
    /// Include in a private module of the application. Only immutable strings
    /// and sorted binding IDs are present in the generated image.
    pub rust: String,
    /// English reference entries, ordered by key, for translation tooling.
    pub english: BTreeMap<&'a str, &'a str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Section<'a> {
    None,
    Locale,
    Message(&'a str),
    Translations,
}

/// Read a catalog. Only the English source has message sections.
fn entries<'a>(
    input: &'a str,
    domain: &str,
    language: &str,
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    let english = language == "en";
    if input.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "{language}: {} bytes, at most {MAX_SOURCE_BYTES}",
            input.len()
        ));
    }
    let mut entries = BTreeMap::new();
    let mut section = Section::None;
    let (mut locale, mut saw_domain, mut saw_tag, mut translations) = (false, false, false, false);
    for (i, line) in input.lines().map(str::trim).enumerate() {
        let invalid = || format!("{language}:{}: invalid catalog entry", i + 1);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if let Section::Message(key) = section {
                if !entries.contains_key(key) {
                    return Err(invalid());
                }
            }
            section = if line == "[locale]" && !locale {
                locale = true;
                Section::Locale
            } else if line == "[translations]" && !english && !translations && saw_domain && saw_tag
            {
                translations = true;
                Section::Translations
            } else if let Some(key) = line
                .strip_prefix("[messages.\"")
                .and_then(|s| s.strip_suffix("\"]"))
            {
                if !english
                    || !saw_domain
                    || !saw_tag
                    || !identifier(key)
                    || entries.contains_key(key)
                {
                    return Err(invalid());
                }
                Section::Message(key)
            } else {
                return Err(invalid());
            };
            continue;
        }
        let (field, value) = line.split_once('=').ok_or_else(invalid)?;
        let value = string(value).ok_or_else(invalid)?;
        let key = match (section, field.trim()) {
            (Section::Locale, "domain") if !saw_domain && value == domain => {
                saw_domain = true;
                continue;
            }
            (Section::Locale, "source") if english && !saw_tag && value == "en" => {
                saw_tag = true;
                continue;
            }
            (Section::Locale, "language") if !english && !saw_tag && value == language => {
                saw_tag = true;
                continue;
            }
            (Section::Message(key), "text") => key,
            (Section::Message(_), "role" | "context") => continue,
            (Section::Translations, key) => {
                string(key).filter(|s| identifier(s)).ok_or_else(invalid)?
            }
            _ => return Err(invalid()),
        };
        if entries.insert(key, value).is_some() {
            return Err(invalid());
        }
    }
    if !saw_tag
        || !saw_domain
        || (english && entries.is_empty())
        || (!english && !translations)
        || matches!(section, Section::Message(key) if !entries.contains_key(key))
    {
        return Err(format!("incomplete catalog for {domain}"));
    }
    if entries.len() > MAX_SOURCE_TEXTS {
        return Err(format!(
            "{language}: {} texts, at most {MAX_SOURCE_TEXTS}",
            entries.len()
        ));
    }
    Ok(entries)
}

/// Read the translations of one domain into a language other than English. The
/// caller checks them against the source of that domain.
pub fn translations<'a>(
    domain: &str,
    language: &str,
    text: &'a str,
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    if language == "en" {
        return Err("English is the source".to_string());
    }
    entries(text, domain, language)
}

/// The pack that the system makes of `locale.<language>` in the package of this
/// domain. A text that it leaves out stays English. An unknown key or a mismatched
/// format argument is an error: the system would pass over the whole file.
pub fn pack(domain: &str, english: &str, language: &str, text: &str) -> Result<Vec<u8>, String> {
    let tag = Tag::parse(language).ok_or_else(|| format!("{language:?} is no language"))?;
    let english = entries(english, domain, "en")?;
    let texts = translations(domain, language, text)?;
    let mut bytes = vec![0; MAX_COMPILED];
    let mut builder =
        Builder::new(&mut bytes, tag, texts.len()).ok_or_else(|| format!("{language}: no pack"))?;
    for (key, text) in &texts {
        let source = english
            .get(key)
            .ok_or_else(|| format!("{language}: unknown translation {domain}.{key}"))?;
        builder
            .push(symbol(&format!("l10n.{domain}.{key}")), source, text)
            .ok_or_else(|| format!("{language}: other placeholders in {domain}.{key}"))?;
    }
    let length = builder
        .finish()
        .ok_or_else(|| format!("{language}: no translation for {domain}"))?
        .len();
    bytes.truncate(length);
    Ok(bytes)
}

/// Compile the English source of the package ID into the program.
pub fn compile<'a>(domain: &str, english: &'a str) -> Result<CompiledCatalog<'a>, String> {
    if !identifier(domain) {
        return Err("invalid catalog domain".to_string());
    }
    let english = entries(english, domain, "en")?;
    let mut rust = String::new();
    let mut table = BTreeMap::new();
    let mut symbols = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (&key, &source) in &english {
        let full = format!("l10n.{domain}.{key}");
        let id = symbol(&full);
        let dynamic = key.strip_prefix("msg.");
        if (!key.starts_with("msg.") && full.len() > 64) || !symbols.insert(id) {
            return Err(format!("invalid or colliding binding {full}"));
        }
        parameters(source).ok_or_else(|| format!("invalid placeholders in {full}"))?;
        let message = format!("::osaiku_ui::language::Message::keyed({id}, {source:?})");
        if dynamic.is_none() {
            table.insert(id, message.clone());
        }
        let name = match (key, dynamic) {
            ("app.name", _) => "APP_LABEL".to_string(),
            (_, Some(s)) => s.replace(['-', '.'], "_").to_ascii_uppercase(),
            _ => continue,
        };
        if !name.starts_with(|c: char| c.is_ascii_alphabetic())
            || name == "DOMAIN"
            || !names.insert(name.clone())
        {
            return Err(format!("invalid or colliding message constant {full}"));
        }
        writeln!(
            rust,
            "pub const {name}: ::osaiku_ui::language::Message = {message};"
        )
        .unwrap();
    }
    rust.push_str("pub const DOMAIN: ::osaiku_ui::language::Domain = ::osaiku_ui::language::Domain::from_sorted(&[\n");
    for (id, message) in table {
        writeln!(rust, "({id}, {message}),").unwrap();
    }
    rust.push_str("]);\n");
    Ok(CompiledCatalog { rust, english })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::pack::Pack;
    const DOMAIN: &str = "org.example.notes";
    const EN: &str = "[locale]\nsource=\"en\"\ndomain=\"org.example.notes\"\n[messages.\"open\"]\ntext=\"Open\"\n[messages.\"msg.page\"]\ntext=\"Page {0} of {1}\"\n";
    const PL: &str = "[locale]\nlanguage=\"pl\"\ndomain=\"org.example.notes\"\n[translations]\n\"msg.page\"=\"Z {1}, strona {0}\"\n";

    #[test]
    fn a_program_has_its_english_text_and_a_pack_the_translations() {
        let catalog = compile(DOMAIN, EN).unwrap();
        assert_eq!(catalog.english.len(), 2);
        assert!(catalog.rust.contains(", \"Open\")"));
        assert!(catalog.rust.contains(", \"Page {0} of {1}\")"));
        let bytes = pack(DOMAIN, EN, "pl", PL).unwrap();
        let polish = Pack::parse(&bytes).unwrap();
        assert_eq!(polish.tag.as_str(), "pl");
        let text = |key: &str, english: &str| {
            polish.text(
                symbol(&format!("l10n.org.example.notes.{key}")),
                symbol(english),
            )
        };
        assert_eq!(
            text("msg.page", "Page {0} of {1}"),
            Some("Z {1}, strona {0}")
        );
        // A text of another version of the program is not taken.
        assert_eq!(text("msg.page", "Page {0} from {1}"), None);
        assert_eq!(text("open", "Open"), None);
    }

    #[test]
    fn rejects_unknown_duplicate_or_malformed_translated_keys_and_placeholders() {
        for text in [
            PL.replace("msg.page", "msg.other"),
            PL.replace("{0}", "{1}"),
            format!("{PL}\"msg.page\"=\"bad\"\n"),
            PL.replace(DOMAIN, "org.example.other"),
            PL.replace("language=\"pl\"", "language=\"de\""),
            PL.lines().take(4).collect::<Vec<_>>().join("\n"),
        ] {
            assert!(pack(DOMAIN, EN, "pl", &text).is_err(), "{text}");
        }
        assert!(pack(DOMAIN, EN, "en", EN).is_err());
        assert!(pack(DOMAIN, EN, "../pl", PL).is_err());
        let collision =
            format!("{EN}[messages.\"msg.a-b\"]\ntext=\"a\"\n[messages.\"msg.a_b\"]\ntext=\"b\"");
        assert!(compile(DOMAIN, &collision).is_err());
        let empty = format!("{EN}[messages.\"missing\"]\nrole=\"label\"");
        assert!(compile(DOMAIN, &empty).is_err());
    }

    #[test]
    fn the_locale_header_precedes_the_entries_as_it_must_on_disk() {
        let (header, entries) = EN.split_at(EN.find("[messages.").unwrap());
        let late = format!("{entries}{header}");
        assert!(compile(DOMAIN, &late).is_err());
        assert!(pack(DOMAIN, &late, "pl", PL).is_err());
        let (header, entries) = PL.split_at(PL.find("[translations]").unwrap());
        assert!(pack(DOMAIN, EN, "pl", &format!("{entries}{header}")).is_err());
    }

    #[test]
    fn a_catalog_that_the_system_would_not_read_fails_the_build() {
        let english = |texts: usize| {
            let mut all = String::from("[locale]\nsource=\"en\"\ndomain=\"org.example.notes\"\n");
            for i in 0..texts {
                writeln!(all, "[messages.\"msg.t{i}\"]\ntext=\"{i}\"").unwrap();
            }
            all
        };
        assert!(compile(DOMAIN, &english(MAX_SOURCE_TEXTS)).is_ok());
        let error = compile(DOMAIN, &english(MAX_SOURCE_TEXTS + 1))
            .err()
            .unwrap();
        assert!(error.contains("2049 texts, at most 2048"), "{error}");
        let long = format!("{PL}#{}", "x".repeat(MAX_SOURCE_BYTES));
        let error = pack(DOMAIN, EN, "pl", &long).unwrap_err();
        assert!(error.contains("at most 131072"), "{error}");
    }
}
