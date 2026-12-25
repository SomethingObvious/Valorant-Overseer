//! `scripts/uninstall.ps1` on made-up installs, since it deletes files.

use std::path::Path;
use std::process::Command;

#[test]
fn the_uninstaller_deletes_only_what_is_overseers() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = here.ancestors().nth(2).unwrap();
    let world =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("uninstall-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&world));
    std::fs::create_dir_all(&world).unwrap();
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(here.join("tests").join("uninstall.ps1"))
        .arg("-Source")
        .arg(source)
        .arg("-World")
        .arg(&world)
        .output()
        .unwrap();
    drop(std::fs::remove_dir_all(&world));
    let said = String::from_utf8_lossy(&out.stdout);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(said.trim(), "finished", "{errors}");
}
