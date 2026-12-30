//! The server is part of the signed program: `OSAIKU_HTTPS_URL` is the address
//! of the file and `OSAIKU_HTTPS_ROOT` the root certificate (DER) it must have.
use std::{env, fs, path::PathBuf};
fn main() {
    osaiku_build::view("download");
    osaiku_build::languages("dev.sdk-examples.https");
    osaiku_build::link();

    println!("cargo:rerun-if-env-changed=OSAIKU_HTTPS_URL");
    println!("cargo:rerun-if-env-changed=OSAIKU_HTTPS_ROOT");
    let url = env::var("OSAIKU_HTTPS_URL").unwrap_or("https://packages.example/file".into());
    println!("cargo:rustc-env=OSAIKU_HTTPS_URL={url}");
    let root = env::var_os("OSAIKU_HTTPS_ROOT").map(PathBuf::from);
    if let Some(root) = &root {
        println!("cargo:rerun-if-changed={}", root.display());
    }
    let root = root.map(|root| fs::read(root).unwrap()).unwrap_or_default();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("root.der"), root).unwrap();
}
