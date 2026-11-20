use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/product.rc");
    println!("cargo:rerun-if-changed=assets/codex-lite.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("product.res");
    let status = Command::new("rc.exe")
        .arg("/nologo")
        .arg("/fo")
        .arg(&out)
        .arg("assets/product.rc")
        .status()
        .expect("Windows SDK resource compiler");
    assert!(status.success(), "Could not compile application metadata");
    println!("cargo:rustc-link-arg={}", out.display());
}
