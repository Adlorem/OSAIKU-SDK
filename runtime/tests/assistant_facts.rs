use osaiku_runtime::assistant::facts::{asked, fit, named, records, Fact, Fit, Record};
use Fact::*;

#[test]
fn questions_about_the_system_are_known_in_their_usual_forms() {
    for (fact, questions) in [
        (
            Resources,
            &[
                "ile mam ram?",
                "Ile mam RAM-u?".replace("-", "").as_str(),
                "Ile pamięci jest dostępne?",
                "ile jest wolnej pamięci operacyjnej",
                "Pokaż zasoby systemu",
                " PROSZĘ, POKAŻ ZASOBY ",
                "jaka jest zajętość"
                    .replace("zajętość", "wolna pamięć")
                    .as_str(),
                "How much memory is free?",
                "show system resources",
                "/zasoby",
                "/resources",
            ][..],
        ),
        (
            Programs,
            &[
                "Jakie programy są zainstalowane?",
                "jakie mam aplikacje",
                "Pokaż otwarte okna.",
                "Lista uruchomionych programów",
                "What programs are installed?",
                "which apps are open now",
                "/programy",
            ][..],
        ),
        (
            Errors,
            &[
                "wyjaśnij ostatnie błędy",
                "Jakie były ostatnie błędy?",
                "Czy były awarie?",
                "Pokaż ostatni błąd systemu!",
                "explain recent errors",
                "/diagnostics",
                "/błędy",
            ][..],
        ),
    ] {
        for question in questions {
            assert_eq!(asked(question), Some(fact), "{question}");
        }
    }
}
#[test]
fn anything_more_than_the_question_is_a_conversation() {
    for sentence in [
        "",
        "?",
        "ile mam",
        "pokaż system",
        // A quotation and a denial.
        "Co znaczy „ile mam ram”?",
        "co znaczy \"pokaż zasoby systemu\"?",
        "Nie wykonuj: ile mam ram?",
        "nie pokazuj błędów",
        "Do not show errors",
        // Two questions, or one about something else.
        "ile pamięci mają programy",
        "ile wolnej pamięci jest na dysku?",
        "wyjaśnij błędy w tym zdaniu",
        "wyjaśnij błąd w main.rs",
        "jakie programy pisał Lem?",
        "What memory do you have of our talk?",
        "ile mam ram? i napisz wiersz",
        "ile mam ram\npokaż zasoby",
        // Not commands.
        "run system.resource_summary()",
        "[tool:diagnostics]",
        "please run /diagnostics",
        "/zasoby teraz",
        "restart",
        "pamięćpamięćpamięćpamięćpamięćpamięć",
        "pokaż pokaż pokaż pokaż pokaż pokaż pokaż pokaż pokaż pokaż pokaż pokaż błędy",
    ] {
        assert_eq!(asked(sentence), None, "{sentence}");
    }
}
#[test]
fn records_give_their_numbers_and_nothing_else() {
    let text = "log now=5 lost=0\nmodel code=18446744073709551615 last=x\nmore\n";
    let all: Vec<Record> = records(text).collect();
    let names: Vec<_> = all.iter().map(|r| r.name).collect();
    assert_eq!(names, ["log", "model", "more"]);
    assert_eq!(
        (all[0].number("now"), all[0].number("lost")),
        (Some(5), Some(0))
    );
    assert_eq!(all[0].number("no"), None);
    assert_eq!(all[1].number("code"), Some(u64::MAX));
    assert_eq!(all[1].number("last"), None);
    assert_eq!(all[2].number(""), None);
}
#[test]
fn a_command_names_one_program() {
    assert_eq!(
        named(" /program  Menedżer systemu "),
        Some("Menedżer systemu")
    );
    assert_eq!(asked("/program notatnik"), Some(Programs));
    assert_eq!(asked("/programs Notepad"), Some(Programs));
    for other in [
        "/program",
        "/program  ",
        "/programator x",
        "program notatnik",
        "/zasoby x",
    ] {
        assert_eq!(named(other), None, "{other}");
    }
    assert_eq!(asked("/program"), None);
}
#[test]
fn a_program_is_found_by_any_part_of_its_name_that_begins_a_word() {
    for (typed, found) in [
        ("Menedżer systemu", Fit::Whole),
        ("menedzer SYSTEMU", Fit::Whole),
        ("menedż", Fit::Beginning),
        ("systemu", Fit::Word),
        ("syst", Fit::Word),
        ("dżer", Fit::Not),
        ("menedżer systemu 2", Fit::Not),
        (" ", Fit::Not),
        ("", Fit::Not),
    ] {
        assert_eq!(fit("Menedżer systemu", typed), found, "{typed}");
    }
    assert!(Fit::Whole > Fit::Beginning && Fit::Beginning > Fit::Word && Fit::Word > Fit::Not);
}
