#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::path::Path;
    use std::process::ExitCode;

    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match arguments.as_slice() {
        [game, output] => gui::write_browser_package(Path::new(game), Path::new(output), None),
        [game, output, receipt] => {
            gui::write_browser_package(Path::new(game), Path::new(output), Some(Path::new(receipt)))
        }
        _ => Err("Usage: browser-package GAME_DIRECTORY FRAME [RECEIPT]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
