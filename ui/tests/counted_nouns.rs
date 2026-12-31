use osaiku_ui::language::plural::{choose, form, forms};

#[test]
fn a_number_takes_its_form_in_each_language() {
    let files = [
        ("en", "file|files", "0 files, 1 file, 2 files, 21 files"),
        ("de", "Datei|Dateien", "0 Dateien, 1 Datei, 2 Dateien, 21 Dateien"),
        ("fr", "fichier|fichiers", "0 fichier, 1 fichier, 2 fichiers, 21 fichiers"),
        ("tr", "dosya", "0 dosya, 1 dosya, 2 dosya, 21 dosya"),
        (
            "pl",
            "plik|pliki|plików",
            "0 plików, 1 plik, 2 pliki, 5 plików, 12 plików, 21 plików, 22 pliki, 112 plików",
        ),
        (
            "cs",
            "soubor|soubory|souborů",
            "0 souborů, 1 soubor, 4 soubory, 5 souborů, 22 souborů",
        ),
        (
            "ru",
            "файл|файла|файлов",
            "0 файлов, 1 файл, 2 файла, 5 файлов, 11 файлов, 12 файлов, 21 файл, 22 файла, 111 файлов",
        ),
        (
            "lt",
            "failas|failai|failų",
            "0 failų, 1 failas, 2 failai, 9 failai, 10 failų, 11 failų, 19 failų, 21 failas",
        ),
        (
            "lv",
            "fails|faili|failu",
            "0 failu, 1 fails, 2 faili, 9 faili, 10 failu, 11 failu, 21 fails, 30 failu",
        ),
        (
            "ro",
            "fișier|fișiere|de fișiere",
            "0 fișiere, 1 fișier, 2 fișiere, 19 fișiere, 20 de fișiere, 101 fișiere, 120 de fișiere",
        ),
        (
            "sl",
            "datoteka|datoteki|datoteke|datotek",
            "0 datotek, 1 datoteka, 2 datoteki, 3 datoteke, 5 datotek, 11 datotek, 101 datoteka",
        ),
        ("mk", "датотека|датотеки", "0 датотеки, 1 датотека, 11 датотеки, 21 датотека"),
    ];
    for (language, message, expected) in files {
        assert_eq!(message.split('|').count(), forms(language), "{language}");
        for counted in expected.split(", ") {
            let (n, noun) = counted.split_once(' ').unwrap();
            assert_eq!(
                choose(message, language, n.parse().unwrap()),
                noun,
                "{language} {n}"
            );
        }
    }
}

#[test]
fn every_rule_stays_within_the_forms_of_its_language() {
    for language in [
        "en", "pl", "de", "fr", "es", "it", "sq", "bg", "ca", "cs", "da", "et", "el", "hr", "is",
        "lv", "lt", "hu", "mk", "nl", "no", "pt", "ro", "ru", "sr", "sk", "sl", "fi", "sv", "tr",
        "uk", "pt-BR",
    ] {
        let mut used = vec![false; forms(language)];
        for n in 0..=1000 {
            used[form(language, n)] = true;
        }
        assert!(used.iter().all(|u| *u), "{language}");
    }
    // A translation with fewer forms than its language has still says something.
    assert_eq!(choose("file|files", "pl", 5), "files");
    assert_eq!(choose("item", "ru", 5), "item");
}
