#![cfg(all(windows, feature = "desktop-app-tests"))]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "desktop_floppy_apps/desktop.rs"]
mod desktop;
#[path = "desktop_floppy_apps/workbench.rs"]
mod workbench;
#[path = "desktop_floppy_apps/xcopy.rs"]
mod xcopy;

use desktop::Desktop;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Copy,
    ColdBoot,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::ColdBoot => "cold-boot",
        }
    }
}

struct Case {
    name: String,
    directory: PathBuf,
}

impl Case {
    fn new(name: &str) -> Result<Self, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let directory = repository()
            .join(".agent/tmp/desktop-floppy-apps")
            .join(format!("{name}-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        Ok(Self {
            name: name.into(),
            directory,
        })
    }

    fn media(&self, action: &str, protected: bool) -> Result<(), String> {
        let python =
            std::env::var_os("AMIGA_DESKTOP_APP_PYTHON").unwrap_or_else(|| "python".into());
        let mut command = Command::new(python);
        command
            .current_dir(repository())
            .args(["tests/apps/media.py", action, &self.name])
            .arg(&self.directory);
        if protected {
            command.arg("--protected");
        }
        println!("{command:?}");
        let output = command
            .output()
            .map_err(|error| format!("Could not start {command:?}: {error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        print!("{stdout}{stderr}");
        if !output.status.success() {
            return Err(format!(
                "Disk helper {action} exited {}\n{stdout}{stderr}",
                output.status
            ));
        }
        Ok(())
    }

    fn verify(&self, protected: bool) -> Result<(), String> {
        self.media("verify", protected)
    }

    fn phase(&self, phase: Phase) -> Result<(), String> {
        let log_path = self.directory.join(format!("{}.log", phase.name()));
        let log = fs::File::create(&log_path).map_err(|error| error.to_string())?;
        let stderr = log.try_clone().map_err(|error| error.to_string())?;
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut command = Command::new(exe);
        command
            .args(["--ignored", "--exact", "desktop_child", "--nocapture"])
            .env("AMIGA_DESKTOP_APP_CHILD_CASE", &self.name)
            .env("AMIGA_DESKTOP_APP_CHILD_DIR", &self.directory)
            .env("AMIGA_DESKTOP_APP_CHILD_PHASE", phase.name())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(stderr));
        println!("{command:?}");
        let mut child = command
            .spawn()
            .map_err(|error| format!("Could not start {command:?}: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(20 * 60);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().map_err(|error| error.to_string())?;
                child.wait().map_err(|error| error.to_string())?;
                return Err(format!(
                    "{} subprocess timed out. See {}",
                    phase.name(),
                    log_path.display()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let log = fs::read_to_string(&log_path).map_err(|error| error.to_string())?;
        print!("{log}");
        if !status.success() {
            return Err(format!(
                "{} subprocess exited {status}. See {}",
                phase.name(),
                log_path.display()
            ));
        }
        Ok(())
    }
}

fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn run_case(name: &str, phases: &[Phase]) -> Result<(), String> {
    let started = Instant::now();
    let case = Case::new(name)?;
    println!("\n[INFO] Evidence directory: {}", case.directory.display());
    let revision = Command::new("git")
        .current_dir(repository())
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|error| format!("Could not determine checkout revision: {error}"))?;
    if !revision.status.success() {
        return Err(format!(
            "Could not determine checkout revision: {}",
            String::from_utf8_lossy(&revision.stderr)
        ));
    }
    let revision = String::from_utf8_lossy(&revision.stdout);
    let run = || -> Result<(), String> {
        case.media("prepare", false).map_err(|error| {
            format!("Fixture preparation failed for {name}. Guest checks did not run. {error}")
        })?;
        for phase in phases {
            case.phase(*phase)?;
        }
        Ok(())
    };
    let result = run();
    let elapsed = started.elapsed();
    let verdict = if result.is_ok() { "passed" } else { "failed" };
    let report = format!(
        "Case: {name}\nCheckout revision: {}\nCommand: {:?}\nElapsed: {elapsed:.2?}\nResult: {}\n",
        revision.trim(),
        std::env::args_os().collect::<Vec<_>>(),
        result
            .as_ref()
            .map_or_else(|error| error.as_str(), |()| "passed")
    );
    fs::write(case.directory.join("case.txt"), report).map_err(|error| error.to_string())?;
    println!("[INFO] Desktop floppy case {name} {verdict} after {elapsed:.2?}");
    result
}

#[test]
#[ignore = "requires private Workbench and Kickstart 1.3 media"]
fn workbench() {
    run_case("workbench", &[Phase::Copy, Phase::ColdBoot]).unwrap();
}

#[test]
#[ignore = "requires private X-Copy and Kickstart 1.3 media"]
fn xcopy_ndos() {
    run_case("xcopy-ndos", &[Phase::Copy]).unwrap();
}

#[test]
#[ignore = "internal subprocess entry point"]
fn desktop_child() {
    let name = std::env::var("AMIGA_DESKTOP_APP_CHILD_CASE")
        .expect("run an application case to start this subprocess");
    let directory = PathBuf::from(std::env::var_os("AMIGA_DESKTOP_APP_CHILD_DIR").unwrap());
    let case = Case { name, directory };
    let phase = match std::env::var("AMIGA_DESKTOP_APP_CHILD_PHASE")
        .unwrap()
        .as_str()
    {
        "copy" => Phase::Copy,
        "cold-boot" => Phase::ColdBoot,
        value => panic!("unknown subprocess phase {value:?}"),
    };
    println!("PID {} starting {}", std::process::id(), phase.name());
    let mut desktop = Desktop::new(&case, phase).unwrap();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        desktop.start(&case, phase)?;
        match (case.name.as_str(), phase) {
            ("workbench", Phase::Copy) => workbench::copy(&case, &mut desktop),
            ("workbench", Phase::ColdBoot) => workbench::cold_boot(&case, &mut desktop),
            ("xcopy-ndos", Phase::Copy) => xcopy::copy(&case, &mut desktop),
            (name, phase) => Err(format!("Unrecognized case and phase {name:?}, {phase:?}")),
        }?;
        desktop.close()
    }));
    if !matches!(&run, Ok(Ok(()))) {
        if desktop.frame().is_some() {
            let path = case.directory.join(format!("{}-failure.png", phase.name()));
            let result = desktop.save_frame(&path);
            println!("Last guest frame {}: {result:?}", path.display());
        }
        if phase == Phase::Copy {
            let protected = case.name == "workbench" && desktop.read_only(2);
            let report = if protected {
                "verify-protected.txt"
            } else {
                "verify.txt"
            };
            if !case.directory.join(report).is_file() {
                println!(
                    "Independent comparison after failure: {:?}",
                    case.verify(protected)
                );
            }
        }
    }
    match run {
        Ok(result) => result.unwrap(),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}
