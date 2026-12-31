use osaiku_ui::{
    compiler::language,
    language::pack::{register, Pack},
};
use std::{fs, path::Path};

/// Load a language of the program as the system does, from `locales/<tag>.toml` of
/// the package that is tested, and return what [`Desk::speak`] takes. `id` is the
/// ID of the package. What the file leaves out stays English.
///
/// ```no_run
/// # fn show(desk: &mut osaiku_testkit::Desk<impl osaiku_runtime::hosted::WindowApplication>) {
/// desk.speak(osaiku_testkit::translation("com.example.paint", "pl"));
/// # }
/// ```
///
/// [`Desk::speak`]: crate::Desk::speak
pub fn translation(id: &str, tag: &str) -> u64 {
    let read = |tag: &str| {
        let path = Path::new("locales").join(format!("{tag}.toml"));
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let bytes = language::pack(id, &read("en"), tag, &read(tag));
    let bytes = bytes.unwrap_or_else(|error| panic!("{id}: {error}"));
    let handle = Pack::parse(&bytes).expect("a new pack").handle;
    // Texts of a language stay for as long as the process.
    let loaded = register(handle, || Pack::parse(bytes.leak()).expect("a new pack"));
    assert!(loaded, "too many languages");
    handle
}
