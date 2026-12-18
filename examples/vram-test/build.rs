use std::{env, fs, path::PathBuf};

fn main() {
    for source in [
        "locales/en.toml",
        "locales/pl.toml",
        "test.ui.html",
        "test.ui.css",
    ] {
        println!("cargo:rerun-if-changed={source}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let english = fs::read_to_string("locales/en.toml").unwrap();
    let polish = fs::read_to_string("locales/pl.toml").unwrap();
    let catalog =
        osaiku_ui::compiler::language::compile("dev.osaiku.vramtest", &english, Some(&polish))
            .unwrap();
    fs::write(out.join("messages.rs"), catalog.rust).unwrap();
    let view = osaiku_ui::compiler::compile(
        &fs::read_to_string("test.ui.html").unwrap(),
        &fs::read_to_string("test.ui.css").unwrap(),
    )
    .unwrap_or_else(|error| panic!("VRAM Test {error}"));
    let mut bytes = [0; osaiku_ui::MAX_WIRE];
    let len = view.encode(&mut bytes).unwrap();
    fs::write(out.join("test.ui.bin"), &bytes[..len]).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        let script = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../runtime/linker.ld");
        println!("cargo:rerun-if-changed={}", script.display());
        println!("cargo:rustc-link-arg=-T{}", script.display());
    }
}
