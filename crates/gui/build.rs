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
    write_host_help(&output, browser)?;
    if let Some(package) = env::var_os(PACKAGE).filter(|_| browser).map(PathBuf::from) {
        println!("cargo::rerun-if-changed={}", package.display());
        fs::copy(package, output.join("browser-game.frame"))?;
        println!("cargo::rustc-cfg=amiga_web_package");
    }
    Ok(())
}

/// Include the maintained guide sections that apply to the build's host.
fn write_host_help(output: &std::path::Path, browser: bool) -> io::Result<()> {
    let excluded = if browser { "native" } else { "browser" };
    for name in ["player.md", "configurations.md"] {
        let path = PathBuf::from("../../docs").join(name);
        println!("cargo::rerun-if-changed={}", path.display());
        let mut guide = String::new();
        let mut section = None;
        for line in fs::read_to_string(path)?.lines() {
            match line.trim() {
                "<!-- native-only-start -->" if section.is_none() => section = Some("native"),
                "<!-- browser-only-start -->" if section.is_none() => section = Some("browser"),
                "<!-- native-only-end -->" if section == Some("native") => section = None,
                "<!-- browser-only-end -->" if section == Some("browser") => section = None,
                "<!-- native-only-start -->"
                | "<!-- native-only-end -->"
                | "<!-- browser-only-start -->"
                | "<!-- browser-only-end -->" => {
                    return Err(io::Error::other(format!(
                        "Unmatched guide section in {name}"
                    )));
                }
                _ if section != Some(excluded) => {
                    guide.push_str(line);
                    guide.push('\n');
                }
                _ => {}
            }
        }
        if section.is_some() {
            return Err(io::Error::other(format!(
                "Unclosed guide section in {name}"
            )));
        }
        fs::write(output.join(name), guide)?;
    }
    Ok(())
}
