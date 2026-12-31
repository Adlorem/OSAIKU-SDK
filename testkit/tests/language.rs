//! A test speaks a language of the program that is tested, from its own files.
use osaiku_testkit::translation;
use osaiku_ui::{
    language::{current, select, tag, tag_of, Message, EN},
    symbol,
};

#[test]
fn a_translation_comes_from_the_files_of_the_package() {
    // Cargo runs the tests of a package in its folder, so be the example.
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/orbit")).unwrap();
    const ID: &str = "dev.sdk-examples.orbit";
    let undo = Message::keyed(symbol("l10n.dev.sdk-examples.orbit.undo"), "Undo");
    let polish = translation(ID, "pl");
    assert_eq!(
        translation(ID, "pl"),
        polish,
        "the same file is loaded once"
    );
    assert_eq!(undo.text(), "Undo");
    assert!(select(polish) && current() == polish);
    assert_eq!((tag().as_str(), undo.text()), ("pl", "Cofnij"));
    // Asking for another revision must never reuse the last label by mistake.
    let english = std::fs::read_to_string("locales/en.toml").unwrap();
    let french = format!(
        "[locale]\ndomain=\"{ID}\"\nlanguage=\"fr\"\n[translations]\n\"undo\"=\"Annuler\"\n"
    );
    let bytes = osaiku_ui::compiler::language::pack(ID, &english, "fr", &french).unwrap();
    let pack = osaiku_ui::language::pack::Pack::parse(bytes.leak()).unwrap();
    assert!(osaiku_ui::language::pack::register(pack.handle, || pack));
    for _ in 0..3 {
        assert_eq!(undo.for_tag(pack.handle), "Annuler");
        assert_eq!(undo.for_tag(0), "Undo");
        assert_eq!(undo.text(), "Cofnij");
    }
    // An English text that has changed since is not translated wrongly.
    let changed = Message::keyed(symbol("l10n.dev.sdk-examples.orbit.undo"), "Take back");
    assert_eq!(changed.text(), "Take back");
    assert_eq!(Message::new("Orbit").text(), "Orbit");
    select(EN);
    assert_eq!(
        (undo.text(), undo.for_tag(polish), tag_of(EN).as_str()),
        ("Undo", "Cofnij", "en")
    );
}
