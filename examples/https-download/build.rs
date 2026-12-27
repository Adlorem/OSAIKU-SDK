//! The server is part of the signed program: `OSAIKU_HTTPS_URL` is the address
//! of the file and `OSAIKU_HTTPS_ROOT` the root certificate (DER) it must have.
use std::{env, fs, path::PathBuf};
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let read = |path: &str| {
        println!("cargo:rerun-if-changed={path}");
        fs::read_to_string(path).unwrap()
    };
    let (english, polish) = (read("locales/en.toml"), read("locales/pl.toml"));
    let catalog =
        osaiku_ui::compiler::language::compile("dev.sdk-examples.https", &english, Some(&polish))
            .unwrap();
    fs::write(out.join("messages.rs"), catalog.rust).unwrap();
    let view = osaiku_ui::compiler::compile(&read("download.ui.html"), &read("download.ui.css"))
        .unwrap_or_else(|error| panic!("HTTPS download: {error}"));
    let mut bytes = [0; osaiku_ui::MAX_WIRE];
    let length = view.encode(&mut bytes).unwrap();
    fs::write(out.join("download.ui.bin"), &bytes[..length]).unwrap();

    println!("cargo:rerun-if-env-changed=OSAIKU_HTTPS_URL");
    println!("cargo:rerun-if-env-changed=OSAIKU_HTTPS_ROOT");
    let url = env::var("OSAIKU_HTTPS_URL").unwrap_or("https://packages.example/file".into());
    println!("cargo:rustc-env=OSAIKU_HTTPS_URL={url}");
    let root = env::var_os("OSAIKU_HTTPS_ROOT").map(PathBuf::from);
    if let Some(root) = &root {
        println!("cargo:rerun-if-changed={}", root.display());
    }
    let root = root.map(|root| fs::read(root).unwrap()).unwrap_or_default();
    fs::write(out.join("root.der"), root).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        let script = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../runtime/linker.ld");
        println!("cargo:rerun-if-changed={}", script.display());
        println!("cargo:rustc-link-arg=-T{}", script.display());
    }
}
