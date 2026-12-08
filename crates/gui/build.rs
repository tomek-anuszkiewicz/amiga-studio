use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

const PACKAGE: &str = "AMIGA_WEB_PACKAGE";

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-env-changed={PACKAGE}");
    println!("cargo::rustc-check-cfg=cfg(amiga_web_package)");

    let output = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Cargo must provide OUT_DIR"))?,
    );
    let browser = env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32");
    if let Some(package) = env::var_os(PACKAGE).filter(|_| browser).map(PathBuf::from) {
        println!("cargo::rerun-if-changed={}", package.display());
        fs::copy(package, output.join("browser-game.frame"))?;
        println!("cargo::rustc-cfg=amiga_web_package");
    }
    Ok(())
}
