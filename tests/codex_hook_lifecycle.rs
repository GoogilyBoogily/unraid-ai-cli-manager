#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::symlink,
    process::{Command, Stdio},
};

const SETTINGS: &str = "boot/config/plugins/ai-cli-manager/settings.json";
const REQUIREMENTS: &str = "etc/codex/requirements.toml";
const USER_HOOKS: &str = "root/.codex/hooks.json";
const MARKER: &str = "root/.codex-persist-restored";
const SIGNAL: &str = "/usr/local/sbin/ai-cli-manager __internal signal --tool codex >/dev/null";

fn prepared() -> Fixture {
    let f = Fixture::new();
    f.manager_programs();
    f.write(SETTINGS, &json!({"backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true},"codex":{"enabled":true,"initialized":true,"automatic_updates":true}}).to_string());
    f.write(MARKER, "legacy");
    f.write(REQUIREMENTS, "check_for_update_on_startup = false\n");
    f.write(
        USER_HOOKS,
        &json!({"hooks":{"Stop":[
            {"hooks":[{"type":"command","command":"keep-me"}]},
            {"hooks":[{"type":"command","command":SIGNAL,"timeout":2}]}
        ]}})
        .to_string(),
    );
    f
}

fn toggle(f: &Fixture, enabled: bool) -> bool {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
        .env("AI_CLI_MANAGER_TEST_ROOT", f.root())
        .args(["__internal", "settings"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({"tool":"codex","enabled":enabled})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    child.wait_with_output().unwrap().status.success()
}

fn assert_hooks(f: &Fixture, enabled: bool) {
    let requirements = fs::read_to_string(f.root().join(REQUIREMENTS)).unwrap();
    assert!(requirements.contains("check_for_update_on_startup = false"));
    assert!(!requirements.contains("keep-me"));
    assert_eq!(
        requirements.matches(SIGNAL).count(),
        if enabled { 3 } else { 0 }
    );
    let hooks: Value =
        serde_json::from_slice(&fs::read(f.root().join(USER_HOOKS)).unwrap()).unwrap();
    assert_eq!(
        hooks["hooks"]["Stop"],
        json!([{"hooks":[{"type":"command","command":"keep-me"}]}])
    );
}

#[test]
fn hot_upgrade_reconciles_existing_ram_once_and_preserves_live_configuration() {
    let f = prepared();
    let release = "root/.codex/packages/standalone/releases/1.0.0";
    f.write(
        &format!("{release}/codex-package.json"),
        r#"{"layoutVersion":1,"version":"1.0.0","entrypoint":"bin/codex"}"#,
    );
    for helper in [
        "bin/codex",
        "bin/codex-code-mode-host",
        "codex-path/rg",
        "codex-resources/bwrap",
    ] {
        f.executable(&format!("{release}/{helper}"), "#!/bin/sh\nexit 1\n");
    }
    fs::create_dir_all(f.root().join("root/.local/bin")).unwrap();
    symlink(
        f.root().join(release).join("bin/codex"),
        f.root().join("root/.local/bin/codex"),
    )
    .unwrap();
    f.write("root/.codex/config.toml", "model = 'unchanged'\n");
    let start = || {
        let report = f.json(&["__internal", "start"]);
        let job = f.wait(&report["jobs"][0]["receipt"]);
        assert_eq!(job["state"], "succeeded", "{job}");
        assert_hooks(&f, true);
    };
    start();
    let requirements = fs::read(f.root().join(REQUIREMENTS)).unwrap();
    start();
    assert_eq!(fs::read(f.root().join(REQUIREMENTS)).unwrap(), requirements);
    assert_eq!(
        fs::read_to_string(f.root().join("root/.codex/config.toml")).unwrap(),
        "model = 'unchanged'\n"
    );
    assert_eq!(fs::read_to_string(f.root().join(MARKER)).unwrap(), "legacy");
    assert!(toggle(&f, false));
    assert_hooks(&f, false);
    assert!(toggle(&f, true));
    assert_hooks(&f, true);
}

#[test]
fn disabling_requires_tool_lock_and_rolls_back_if_cron_fails() {
    let f = prepared();
    let original = fs::read(f.root().join(USER_HOOKS)).unwrap();
    f.write("var/run/codex-persist.lock", "");
    let lock = fs::File::open(f.root().join("var/run/codex-persist.lock")).unwrap();
    lock.lock().unwrap();
    assert!(!toggle(&f, false));
    drop(lock);
    assert_eq!(fs::read(f.root().join(USER_HOOKS)).unwrap(), original);
    f.executable("bin/update_cron", "#!/bin/sh\nexit 1\n");
    assert!(!toggle(&f, false));
    assert_eq!(fs::read(f.root().join(USER_HOOKS)).unwrap(), original);
    let settings: Value =
        serde_json::from_slice(&fs::read(f.root().join(SETTINGS)).unwrap()).unwrap();
    assert_eq!(settings["codex"]["enabled"], true);
    f.manager_programs();
    assert!(toggle(&f, false));
    assert!(toggle(&f, true));
    assert_hooks(&f, true);
    f.executable("bin/update_cron", "#!/bin/sh\nexit 1\n");
    assert!(!toggle(&f, false));
    assert_hooks(&f, true);
}

#[test]
fn enabling_before_restore_leaves_cold_ram_untouched() {
    let f = prepared();
    assert!(toggle(&f, false));
    fs::remove_file(f.root().join(MARKER)).unwrap();
    symlink(f.root().join(SETTINGS), f.root().join(MARKER)).unwrap();
    assert!(!toggle(&f, true));
    assert_hooks(&f, false);
    fs::remove_file(f.root().join(MARKER)).unwrap();
    fs::rename(f.root().join("root/.codex"), f.root().join("old")).unwrap();
    assert!(toggle(&f, true));
    assert!(!f.root().join("root/.codex").exists());
    assert!(
        !fs::read_to_string(f.root().join(REQUIREMENTS))
            .unwrap()
            .contains(SIGNAL)
    );
}

#[test]
fn invalid_or_linked_policy_cannot_trigger_partial_migration() {
    let f = prepared();
    let original = fs::read(f.root().join(USER_HOOKS)).unwrap();
    let policy = f.root().join(REQUIREMENTS);
    f.write(REQUIREMENTS, "[hooks]\nStop = 'unexpected'\n");
    assert!(!toggle(&f, false));
    assert_eq!(fs::read(f.root().join(USER_HOOKS)).unwrap(), original);
    fs::rename(f.root().join("etc/codex"), f.root().join("external")).unwrap();
    f.write("external/requirements.toml", "# untouched\n");
    symlink(f.root().join("external"), f.root().join("etc/codex")).unwrap();
    assert!(!toggle(&f, false));
    assert_eq!(fs::read_to_string(policy).unwrap(), "# untouched\n");
    assert_eq!(fs::read(f.root().join(USER_HOOKS)).unwrap(), original);
}
