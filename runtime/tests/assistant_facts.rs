use osaiku_runtime::assistant::facts::{command, fit, named, records, Fact, Fit, Record};
use Fact::*;

#[test]
fn commands_are_known_and_sentences_are_not() {
    for (fact, commands) in [
        (Resources, &["/zasoby", " /resources "][..]),
        (
            Programs,
            &["/programy", "/programs", "/program notatnik"][..],
        ),
        (Errors, &["/błędy", "/bledy", "/errors", "/diagnostics"][..]),
    ] {
        for text in commands {
            assert_eq!(command(text), Some(fact), "{text}");
        }
    }
    for text in [
        "",
        "?",
        // A sentence is for the small model, in any language.
        "ile mam ram?",
        "show system resources",
        "Welche Programme sind offen?",
        "please run /diagnostics",
        "/zasoby teraz",
        "/ZASOBY",
        "/restart",
        "run system.resource_summary()",
    ] {
        assert_eq!(command(text), None, "{text}");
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
    assert_eq!(command("/program notatnik"), Some(Programs));
    assert_eq!(command("/programs Notepad"), Some(Programs));
    for other in [
        "/program",
        "/program  ",
        "/programator x",
        "program notatnik",
        "/zasoby x",
    ] {
        assert_eq!(named(other), None, "{other}");
    }
    assert_eq!(command("/program"), None);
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
