#[path = "support/app_process.rs"]
mod app_process;

use app_process::{AppKind, AppProcess};
use std::time::Duration;

#[test]
fn process_harness_isolates_profiles_and_observes_lifecycle() {
    let script = "printf 'PROFILE=%s\\nREADY\\n' \"$BORU_DATA_DIR\"; sleep 30";
    let mut tauri = AppProcess::spawn(AppKind::Tauri, "sh", ["-c", script]).unwrap();
    let mut iced = AppProcess::spawn(AppKind::Iced, "sh", ["-c", script]).unwrap();
    assert_ne!(tauri.data_dir(), iced.data_dir());
    tauri.wait_ready("READY", Duration::from_secs(3)).unwrap();
    iced.wait_ready("READY", Duration::from_secs(3)).unwrap();
    let tauri_lines = tauri.output(Duration::ZERO);
    let iced_lines = iced.output(Duration::ZERO);
    assert!(tauri_lines.iter().any(|line| line.contains(&tauri.data_dir().display().to_string())));
    assert!(iced_lines.iter().any(|line| line.contains(&iced.data_dir().display().to_string())));
    assert!(tauri.shutdown(Duration::from_secs(1)).is_ok());
    assert!(iced.shutdown(Duration::from_secs(1)).is_ok());
}
