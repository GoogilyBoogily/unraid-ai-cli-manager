#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    process::{Command, Stdio},
};
const ORIGIN: &str = "mnt/user/appdata/source";
const INPUT: &str = "mnt/user/appdata/source/extras/claude/instructions.md";
const LIVE: &str = "root/.claude/CLAUDE.md";
const STATUS: &str = "run/ai-cli-manager/skillshare/claude/status.json";
fn fixture() -> Fixture {
    let f = Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    f.write("mnt/user/appdata/source/source-id", "alpha");
    f.write(INPUT, "one");
    f.write(
        "mnt/user/appdata/ai-cli-manager-skillshare/owner",
        "ai-cli-manager-skillshare-v1",
    );
    f.write(
        "root/.ai-cli-manager/skillshare/skillshare-0.38.6",
        "synthetic",
    );
    f.executable(
        "bin/sha256sum",
        r#"#!/bin/sh
case "$1" in
 */skillshare-0.38.6) echo 407e8c1d098c2672320b70eedeebb30f8d97c9be89b12faa0fef729be416d101;;
 *) exec /usr/bin/sha256sum "$@";;
esac
"#,
    );
    for path in [
        ORIGIN,
        "mnt/user/appdata/ai-cli-manager-skillshare",
        "mnt/user/appdata/source/extras",
        "mnt/user/appdata/source/extras/claude",
    ] {
        fs::set_permissions(f.root().join(path), fs::Permissions::from_mode(0o700)).unwrap();
    }
    for path in [
        INPUT,
        "mnt/user/appdata/source/source-id",
        "mnt/user/appdata/ai-cli-manager-skillshare/owner",
    ] {
        fs::set_permissions(f.root().join(path), fs::Permissions::from_mode(0o600)).unwrap();
    }
    f
}
fn action(name: &str) -> Value {
    json!({"action":name,"tool":"claude","confirm":true})
}
fn trust(strict: bool) -> Value {
    let mut req = action("trust");
    req["source"] = json!({"path":"/mnt/user/appdata/source","identity":"alpha","strict":strict});
    req
}
fn run(f: &Fixture, req: Value, success: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
        .env("AI_CLI_MANAGER_TEST_ROOT", f.root())
        .args(["__internal", "skillshare-worker"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(req.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.success(), success, "{req} {out:?}");
    serde_json::from_slice(&fs::read(f.root().join(STATUS)).unwrap()).unwrap()
}
fn review(a: &str, report: &Value) -> Value {
    let mut req = action(a);
    req["revision"] = report["revision"].clone();
    req
}
fn live(f: &Fixture) -> String {
    fs::read_to_string(f.root().join(LIVE)).unwrap()
}
#[test]
fn review_binds_exact_input_and_rollback_survives_missing_source() {
    let f = fixture();
    let first = run(&f, trust(true), true);
    assert_eq!(first["pending"], true);
    assert!(!f.root().join(LIVE).exists());
    f.write(INPUT, "two");
    assert_eq!(
        run(&f, review("approve", &first), false)["error"],
        "skillshare_trust"
    );
    let second = run(&f, action("sync"), true);
    run(&f, review("approve", &second), true);
    assert_eq!(live(&f), "two");
    f.write(INPUT, "three");
    let third = run(&f, action("automatic"), true);
    run(&f, review("approve", &third), true);
    fs::rename(f.root().join(ORIGIN), f.root().join("unavailable")).unwrap();
    run(&f, action("rollback"), true);
    assert_eq!(live(&f), "two");
    run(&f, action("sync"), false);
    assert_eq!(live(&f), "two");
}
#[test]
fn preserves_edits_and_deletions_and_honors_relinquishment() {
    let f = fixture();
    f.write(LIVE, "my local instructions");
    fs::set_permissions(f.root().join(LIVE), fs::Permissions::from_mode(0o600)).unwrap();
    f.write(STATUS, "{");
    fs::set_permissions(f.root().join(STATUS), fs::Permissions::from_mode(0o600)).unwrap();
    let conflict = run(&f, trust(false), false);
    assert_eq!(conflict["error"], "skillshare_conflict");
    assert_eq!(live(&f), "my local instructions");
    run(&f, review("adopt", &conflict), true);
    assert_eq!(run(&f, action("sync"), true)["pending"], true);
    fs::rename(f.root().join(LIVE), f.root().join("held")).unwrap();
    let conflict = run(&f, action("sync"), false);
    assert!(!f.root().join(LIVE).exists());
    run(&f, review("reapply", &conflict), true);
    assert_eq!(live(&f), "one");
    f.write(LIVE, "keep");
    let conflict = run(&f, action("automatic"), false);
    run(&f, review("relinquish", &conflict), true);
    run(&f, action("sync"), true);
    assert_eq!(live(&f), "keep");
    run(&f, action("disable"), true);
    run(&f, action("automatic"), false);
    assert_eq!(live(&f), "keep");
}
#[test]
fn changed_identity_link_and_failed_save_preserve_prior_files() {
    let f = fixture();
    run(&f, trust(false), true);
    f.write(INPUT, "two");
    f.write("mnt/user/appdata/source/source-id", "beta");
    assert_eq!(run(&f, action("sync"), false)["error"], "skillshare_trust");
    f.write("mnt/user/appdata/source/source-id", "alpha");
    f.executable("bin/rsync", "#!/bin/sh\nexit 23\n");
    run(&f, action("sync"), false);
    assert_eq!(live(&f), "one");
    fs::rename(f.root().join(INPUT), f.root().join("input")).unwrap();
    symlink(f.root().join("input"), f.root().join(INPUT)).unwrap();
    run(&f, action("sync"), false);
    assert_eq!(live(&f), "one");
}
#[test]
fn refuses_target_symlink_and_source_overlap() {
    let f = fixture();
    f.write("held", "local");
    symlink(f.root().join("held"), f.root().join(LIVE)).unwrap();
    run(&f, trust(false), false);
    assert_eq!(live(&f), "local");
    let mut req = trust(false);
    req["source"]["path"] = json!("/mnt/user/appdata/claude-code/incoming");
    assert_eq!(run(&f, req, false)["error"], "storage_overlap");
}

#[test]
fn queued_manual_sync_is_tracked_and_stopping_blocks_admission() {
    let f = fixture();
    run(&f, trust(false), true);
    f.write(INPUT, "queued");
    let queue = || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
            .env("AI_CLI_MANAGER_TEST_ROOT", f.root())
            .arg("skillshare")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(action("sync").to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let out = queue();
    assert!(out.status.success(), "{out:?}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let status =
            f.json(&["status", "--tool", "claude"])["tools"]["claude"]["skillshare"].clone();
        if status["busy"] == false {
            assert_eq!(status["action"], "sync", "{status}");
            assert_eq!(
                status["next"].as_u64().unwrap() - status["checked"].as_u64().unwrap(),
                3600
            );
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(live(&f), "queued");
    f.write("run/ai-cli-manager/stopping", "stop");
    f.write(INPUT, "new");
    assert!(!queue().status.success());
    assert_eq!(live(&f), "queued");
}

#[test]
fn watchdog_restores_schedule_after_boot_and_respects_manual_mode() {
    for manual in [false, true] {
        let f = fixture();
        let settings = "boot/config/plugins/ai-cli-manager/settings.json";
        let mut cfg: Value =
            serde_json::from_slice(&fs::read(f.root().join(settings)).unwrap()).unwrap();
        cfg["codex"]["enabled"] = false.into();
        f.write(settings, &cfg.to_string());
        let mut req = trust(false);
        req["source"]["manual"] = manual.into();
        run(&f, req, true);
        fs::rename(f.root().join(STATUS), f.root().join("old-status")).unwrap();
        f.write(INPUT, "startup");
        f.json(&["__internal", "watchdog"]);
        if manual {
            assert!(!f.root().join(STATUS).exists());
            assert_eq!(live(&f), "one");
        } else {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !f.root().join(STATUS).exists() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert_eq!(live(&f), "startup");
            let report: Value =
                serde_json::from_slice(&fs::read(f.root().join(STATUS)).unwrap()).unwrap();
            assert_eq!(report["action"], "automatic");
            assert_eq!(
                report["next"].as_u64().unwrap() - report["checked"].as_u64().unwrap(),
                3600
            );
            f.write(INPUT, "later");
            f.json(&["__internal", "watchdog"]);
            assert_eq!(live(&f), "startup");
        }
        f.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
    }
}

#[test]
fn machine_overrides_bind_approval_and_preserve_local_edits() {
    let f = fixture();
    let machines = format!("{ORIGIN}/machines");
    let host = format!("{machines}/lab");
    let path = format!("{host}/extras/claude/instructions.md");
    let mut req = trust(true);
    req["source"]["machine"] = json!("../lab");
    assert_eq!(run(&f, req.clone(), false)["error"], "skillshare_trust");
    req["source"]["machine"] = json!("lab");
    assert_eq!(run(&f, req.clone(), false)["error"], "skillshare_trust");
    f.write(&path, "lab only");
    for dir in [
        &machines,
        &host,
        &format!("{host}/extras"),
        &format!("{host}/extras/claude"),
    ] {
        fs::set_permissions(f.root().join(dir), fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::set_permissions(f.root().join(&path), fs::Permissions::from_mode(0o600)).unwrap();
    let first = run(&f, req, true);
    assert_eq!(first["pending"], true);
    f.write(&path, "edited");
    assert_eq!(
        run(&f, review("approve", &first), false)["error"],
        "skillshare_trust"
    );
    let current = run(&f, action("sync"), true);
    run(&f, review("approve", &current), true);
    assert_eq!(live(&f), "edited");
    let saved = f.root().join("offline");
    fs::rename(f.root().join(&host), &saved).unwrap();
    assert_eq!(
        run(&f, action("automatic"), false)["error"],
        "skillshare_trust"
    );
    symlink(&saved, f.root().join(&host)).unwrap();
    run(&f, action("sync"), false);
    assert_eq!(live(&f), "edited");
    fs::remove_file(f.root().join(&host)).unwrap();
    fs::rename(saved, f.root().join(&host)).unwrap();
    f.write(LIVE, "local");
    assert_eq!(
        run(&f, action("sync"), false)["error"],
        "skillshare_conflict"
    );
    assert_eq!(live(&f), "local");
}
