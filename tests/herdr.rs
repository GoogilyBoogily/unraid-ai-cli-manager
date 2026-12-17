#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use std::os::unix::fs::PermissionsExt;

const ENABLE: &[&str] = &["__internal", "herdr-worker", "enable"];
const STORE: &str = "mnt/user/appdata/herdr-core";

#[test]
fn core_waits_for_storage_and_enabled_agents() {
    let fixture = Fixture::new();
    let report = || fixture.json(&["status", "--json"])["herdr"].clone();
    assert_eq!(report()["enabled"], false);
    assert!(!fixture.command(ENABLE).status.success());
    assert_eq!(report()["error"], "waiting_for_storage");
    assert!(!fixture.root().join("mnt/user").exists());
    fixture.mount();
    assert!(!fixture.command(ENABLE).status.success());
    assert_eq!(report()["error"], "waiting_for_agents");
    assert!(!fixture.root().join(STORE).exists());
}

#[test]
fn core_refuses_foreign_launchers_and_unverified_archives() {
    let fixture = Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    std::fs::remove_file(
        fixture
            .root()
            .join("boot/config/plugins/ai-cli-manager/settings.json"),
    )
    .unwrap();
    fixture.write("root/.local/bin/herdr-core", "foreign");
    assert!(!fixture.command(ENABLE).status.success());
    assert!(!fixture.root().join(STORE).exists());
    std::fs::rename(
        fixture.root().join("root/.local/bin/herdr-core"),
        fixture.root().join("foreign"),
    )
    .unwrap();
    fixture.executable("bin/gzip", "#!/bin/sh\nexit 1");
    fixture.executable(
        "bin/curl",
        r#"#!/bin/sh
while [ "$1" != "--output" ]; do shift; done
echo corrupt > "$2"
"#,
    );
    let home = fixture.root().join("root");
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o770)).unwrap();
    assert!(!fixture.command(ENABLE).status.success());
    assert_eq!(
        fixture.json(&["status", "--json"])["herdr"]["error"],
        "herdr_conflict"
    );
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!fixture.command(ENABLE).status.success());
    let report = fixture.json(&["status", "--json"]);
    assert_eq!(report["herdr"]["enabled"], false);
    assert_eq!(report["herdr"]["error"], "integrity_failed");
    assert!(!fixture.root().join("run/ai-cli-manager/herdr/hc").exists());
    let package = fixture.root().join("root/.ai-cli-manager/herdr");
    assert!(!package.join("hc").exists());
    std::fs::remove_dir(&package).unwrap();
    std::os::unix::fs::symlink(fixture.root().join("bin"), &package).unwrap();
    assert!(!fixture.command(ENABLE).status.success());
    assert_eq!(
        fixture.json(&["status", "--json"])["herdr"]["error"],
        "herdr_conflict"
    );
    assert!(!fixture.root().join("bin/hc").exists());
}
