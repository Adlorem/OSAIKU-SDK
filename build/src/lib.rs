//! What the `build.rs` of an application does. For most windows this is all of it:
//!
//! ```no_run
//! fn main() {
//!     osaiku_build::view("main"); // ui/main.ui.html and ui/main.ui.css
//!     osaiku_build::languages("com.example.paint"); // locales/*.toml
//!     osaiku_build::link();
//! }
//! ```
//!
//! The crate then has the view and the messages from its `OUT_DIR`:
//!
//! ```ignore
//! static VIEW: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/main.ui.bin"));
//! include!(concat!(env!("OUT_DIR"), "/messages.rs"));
//! ```
//!
//! A mistake in one of the files ends the build with its place and the reason.
use osaiku_ui::compiler::language;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// Compile `ui/NAME.ui.html` with `ui/NAME.ui.css` into `NAME.ui.bin`.
pub fn view(name: &str) {
    let markup = read(&format!("ui/{name}.ui.html"));
    view_of(name, &markup, &read(&format!("ui/{name}.ui.css")));
}
/// The same with a view that the build script has put together, for instance
/// with many rows alike.
pub fn view_of(name: &str, markup: &str, style: &str) {
    let view = encoded(markup, style).unwrap_or_else(|error| panic!("{name}: {error}"));
    write(&format!("{name}.ui.bin"), &view);
}
fn encoded(markup: &str, style: &str) -> Result<Vec<u8>, String> {
    let document =
        osaiku_ui::compiler::compile(markup, style).map_err(|error| error.to_string())?;
    let mut wire = vec![0; osaiku_ui::MAX_WIRE];
    let length = document
        .encode(&mut wire)
        .map_err(|error| format!("{error:?}"))?;
    wire.truncate(length);
    Ok(wire)
}

/// Compile the English messages of the package `id`, `locales/en.toml`, into
/// `messages.rs`. A program has no other language of its own: the package ships
/// `locales/<tag>.toml` as the signed resource `locale.<tag>`, and the system hands
/// the program the one that the person chose. What the system would refuse later
/// fails the build here.
pub fn languages(id: &str) {
    // Also discover a translation added after an English-only build.
    println!("cargo:rerun-if-changed=locales");
    let english = read("locales/en.toml");
    let catalog = language::compile(id, &english).unwrap_or_else(|error| panic!("{id}: {error}"));
    write("messages.rs", catalog.rust.as_bytes());
    for file in fs::read_dir("locales").expect("locales") {
        let name = file.expect("a file of locales").file_name();
        let name = name.to_str().expect("a tag of a language");
        let Some(tag) = name.strip_suffix(".toml").filter(|tag| *tag != "en") else {
            continue;
        };
        let text = read(&format!("locales/{name}"));
        language::pack(id, &english, tag, &text).unwrap_or_else(|error| panic!("{id}: {error}"));
    }
}

/// Link every program of this package as an application of the system, with or
/// without the standard library. Does nothing in a build for the developer's own
/// computer.
pub fn link() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        // tools/std_build.py builds for this vendor.
        let library = env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("osaiku");
        let script = if library {
            "linker-std.ld"
        } else {
            "linker.ld"
        };
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../runtime")
            .join(script);
        println!("cargo:rerun-if-changed={}", script.display());
        println!("cargo:rustc-link-arg-bins=-T{}", script.display());
    }
}

/// The text of a file, which is read again when it changes.
pub fn read(path: &str) -> String {
    println!("cargo:rerun-if-changed={path}");
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}
fn write(name: &str, bytes: &[u8]) {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("runs in a build script"));
    fs::write(out.join(name), bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_view_is_compiled_or_its_mistake_named() {
        let view = super::encoded(
            r#"<main id="root"><p id="text">Hi</p></main>"#,
            "#text { color: #ee0000; }",
        );
        assert!(osaiku_ui::Document::decode(&view.unwrap()).is_ok());
        let error = super::encoded(r#"<main id="root"><canvas id="c"></canvas></main>"#, "");
        assert!(error.unwrap_err().contains("canvas"));
    }
}
