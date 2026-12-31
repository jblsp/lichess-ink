//! Stage the actual launcher and host executable. Only exercise the early
//! unsupported-host return, never a build capable of claiming reader hardware.
#![cfg(all(
    feature = "kobo",
    unix,
    not(all(target_os = "linux", target_arch = "arm"))
))]

use std::{fs, process::Command};

#[test]
fn staged_reader_logs_only_in_development_and_launches_without_storage() {
    let root = std::env::temp_dir().join(format!("ink-launch-{}", std::process::id()));
    let dir = root.join("Kobo Reader/.adds/lichess-ink");
    fs::create_dir_all(&dir).unwrap();
    let launcher = dir.join("launch.sh");
    fs::write(&launcher, include_bytes!("../../tools/kobo/launch.sh")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_kobo"), dir.join("kobo")).unwrap();
    let run = || {
        let output = Command::new("/bin/sh")
            .current_dir(&root)
            .arg(&launcher)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "host guard");
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    };
    let current = dir.join("launch.log");
    let previous = dir.join("previous.log");
    run();
    if cfg!(feature = "development") {
        let first = fs::read_to_string(&current).unwrap();
        assert!(first.contains(concat!(
            "Lichess Ink development version=",
            env!("CARGO_PKG_VERSION"),
            "-dev"
        )));
        assert!(first.contains("Shutdown: Err(Other)"));
        run();
        assert_eq!(fs::read_to_string(&previous).unwrap(), first);
        fs::remove_file(&previous).unwrap();
        fs::create_dir(&previous).unwrap();
        fs::write(&current, "last session\n").unwrap();
        run();
        let appended = fs::read_to_string(&current).unwrap();
        assert!(appended.starts_with("last session\n"));
        assert!(appended.contains("Shutdown: Err(Other)"));
        fs::remove_file(&current).unwrap();
    } else {
        assert!(!current.exists() && !previous.exists());
        fs::write(&current, "development evidence").unwrap();
        run();
        assert_eq!(
            fs::read_to_string(&current).unwrap(),
            "development evidence"
        );
        assert!(!previous.exists());
        fs::remove_file(&current).unwrap();
    }
    fs::create_dir(&current).unwrap();
    run();
    assert!(current.is_dir());
    fs::remove_dir_all(root).unwrap();
}
