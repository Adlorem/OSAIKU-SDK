//! Build an application's bounded EN/PL catalog for use with native UI bindings.
//! Inputs are the same UTF-8 resources signed in the application package.
use crate::language::format::{identifier, parameters, string};
use crate::symbol;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
};
use core::fmt::Write;

pub struct CompiledCatalog<'a> {
    /// Include in a private module of the application. Only immutable strings
    /// and sorted binding IDs are present in the generated image.
    pub rust: String,
    /// English reference entries, ordered by key, for translation tooling.
    pub english: BTreeMap<&'a str, &'a str>,
    pub translated: usize,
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
            } else if line == "[translations]" && !english && !translations {
                translations = true;
                Section::Translations
            } else if let Some(key) = line
                .strip_prefix("[messages.\"")
                .and_then(|s| s.strip_suffix("\"]"))
            {
                if !english || !identifier(key) || entries.contains_key(key) {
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

/// Compile the package ID's English source and optional Polish translations.
/// Omitted translations inherit English. An unknown key or mismatched format
/// argument fails the build, before either resource can be packaged.
pub fn compile<'a>(
    domain: &str,
    english: &'a str,
    polish: Option<&str>,
) -> Result<CompiledCatalog<'a>, String> {
    if !identifier(domain) {
        return Err("invalid catalog domain".to_string());
    }
    let english = entries(english, domain, "en")?;
    let polish = match polish {
        Some(text) => entries(text, domain, "pl")?,
        None => BTreeMap::new(),
    };
    if let Some(key) = polish.keys().find(|k| !english.contains_key(**k)) {
        return Err(format!("unknown translation {domain}.{key}"));
    }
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
        let translation = polish.get(key).copied().unwrap_or(source);
        let args = parameters(source).ok_or_else(|| format!("invalid placeholders in {full}"))?;
        if parameters(translation) != Some(args) {
            return Err(format!("translation placeholders differ in {full}"));
        }
        let message =
            format!("::osaiku_ui::language::Message::keyed({id}, {source:?}, {translation:?})");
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
    Ok(CompiledCatalog {
        rust,
        english,
        translated: polish.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const EN: &str = "[locale]\nsource=\"en\"\ndomain=\"org.example.notes\"\n[messages.\"open\"]\ntext=\"Open\"\n[messages.\"msg.page\"]\ntext=\"Page {0} of {1}\"\n";
    const PL: &str = "[locale]\nlanguage=\"pl\"\ndomain=\"org.example.notes\"\n[translations]\n\"msg.page\"=\"Z {1}, strona {0}\"\n";

    #[test]
    fn partial_catalog_defaults_each_missing_binding_to_english() {
        let catalog = compile("org.example.notes", EN, Some(PL)).unwrap();
        assert_eq!((catalog.translated, catalog.english.len()), (1, 2));
        assert!(catalog.rust.contains(", \"Open\", \"Open\")"));
        assert!(catalog.rust.contains("Z {1}, strona {0}"));
        assert_eq!(
            compile("org.example.notes", EN, None).unwrap().translated,
            0
        );
    }

    #[test]
    fn rejects_unknown_duplicate_or_malformed_translated_keys_and_placeholders() {
        for text in [
            PL.replace("msg.page", "msg.other"),
            PL.replace("{0}", "{1}"),
            format!("{PL}\"msg.page\"=\"bad\"\n"),
            PL.replace("org.example.notes", "org.example.other"),
        ] {
            assert!(compile("org.example.notes", EN, Some(&text)).is_err());
        }
        let collision =
            format!("{EN}[messages.\"msg.a-b\"]\ntext=\"a\"\n[messages.\"msg.a_b\"]\ntext=\"b\"");
        assert!(compile("org.example.notes", &collision, None).is_err());
        assert!(compile(
            "org.example.notes",
            &format!("{EN}[messages.\"missing\"]\nrole=\"label\""),
            None
        )
        .is_err());
    }
}
