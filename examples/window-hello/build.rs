use std::{env, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=locales/en.toml");
    println!("cargo:rerun-if-changed=locales/pl.toml");
    let english = std::fs::read_to_string("locales/en.toml").unwrap();
    let polish = std::fs::read_to_string("locales/pl.toml").unwrap();
    let catalog =
        osaiku_ui::compiler::language::compile("dev.sdk-examples.counter", &english, Some(&polish))
            .unwrap();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("messages.rs"), catalog.rust).unwrap();
    println!("cargo:rerun-if-changed=hello.ui.html");
    println!("cargo:rerun-if-changed=hello.ui.css");
    let view = osaiku_ui::compiler::compile(
        &std::fs::read_to_string("hello.ui.html").unwrap(),
        &std::fs::read_to_string("hello.ui.css").unwrap(),
    )
    .unwrap_or_else(|error| panic!("Window hello: {error}"));
    let mut bytes = [0; osaiku_ui::MAX_WIRE];
    let len = view.encode(&mut bytes).unwrap();
    std::fs::write(out.join("hello.ui.bin"), &bytes[..len]).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        let script = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../runtime/linker.ld");
        println!("cargo:rerun-if-changed={}", script.display());
        println!("cargo:rustc-link-arg=-T{}", script.display());
    }
}
