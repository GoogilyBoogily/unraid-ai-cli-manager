#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use serde_json::{Value, json};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

fn until(mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(12);
    while !condition() {
        assert!(Instant::now() < end, "timed out waiting for state monitor");
        thread::sleep(Duration::from_millis(50));
    }
}

fn prepared() -> Fixture {
    let fixture = Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write("root/.claude/projects/test/session.jsonl", "initial");
    fixture.write(
        "root/.claude/settings.json",
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"user-command"}]}]}}"#,
    );
    fixture.write("boot/config/plugins/ai-cli-manager/settings.json",&json!({"save_profile":"conservative","backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true,"save_profile":"fast"},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}).to_string());
    let result = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    fixture
}

#[test]
fn inotify_and_hook_use_the_same_worker_and_shutdown_drains_monitor() {
    let fixture = prepared();
    let runtime = fixture.root().join("run/ai-cli-manager");
    assert_eq!(fixture.json(&["__internal", "watchdog"])["started"], true);
    until(|| runtime.join("monitor.json").exists());
    assert_eq!(fixture.json(&["__internal", "watchdog"])["started"], false);
    let saved = fixture
        .root()
        .join("mnt/user/appdata/claude-code/current/root/.claude/projects/test/session.jsonl");
    fixture.write("root/.claude/projects/test/session.jsonl", "changed");
    until(|| fs::read_to_string(&saved).is_ok_and(|s| s == "changed"));
    fixture.write("root/.claude/projects/test/session.jsonl", "expedited");
    for _ in 0..3 {
        fixture.json(&["__internal", "signal", "--tool", "claude"]);
    }
    until(|| fs::read_to_string(&saved).is_ok_and(|s| s == "expedited"));
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(status["tools"]["claude"]["hook_health"], "Active");
    assert_eq!(status["tools"]["claude"]["monitor"]["watching"], true);
    fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
    assert!(!runtime.join("monitor.sock").exists());
    assert_eq!(fixture.json(&["__internal", "watchdog"])["started"], false);
}

#[test]
fn hook_install_is_idempotent_and_uninstall_preserves_user_commands() {
    let fixture = prepared();
    let settings = || {
        serde_json::from_slice::<Value>(
            &fs::read(fixture.root().join("root/.claude/settings.json")).unwrap(),
        )
        .unwrap()
    };
    let result = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    assert_eq!(settings()["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(
        settings()["hooks"]["SessionStart"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        settings()["hooks"]["SessionEnd"].as_array().unwrap().len(),
        1
    );
    fixture.json(&["__internal", "uninstall"]);
    let remaining = settings();
    assert_eq!(remaining["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert_eq!(
        remaining["hooks"]["Stop"][0]["hooks"][0]["command"],
        "user-command"
    );
    assert_eq!(remaining["hooks"]["SessionEnd"], json!([]));
}

#[test]
fn delayed_mount_retries_without_writing_under_the_unmounted_share() {
    let fixture = prepared();
    for (live, held) in [
        ("root", "saved-root"),
        (".storage-mounted", "unmounted"),
        ("mnt/user", "saved-share"),
    ] {
        fs::rename(fixture.root().join(live), fixture.root().join(held)).unwrap();
    }
    fs::create_dir(fixture.root().join("root")).unwrap();
    fixture.json(&["__internal", "event", "disks_mounted"]);
    until(|| {
        fixture
            .root()
            .join("run/ai-cli-manager/monitor.sock")
            .exists()
    });
    until(|| {
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["job"]["state"] == "failed"
    });
    assert!(!fixture.root().join("mnt/user").exists());
    fs::rename(
        fixture.root().join("saved-share"),
        fixture.root().join("mnt/user"),
    )
    .unwrap();
    fixture.mount();
    until(|| {
        fixture
            .root()
            .join("root/.claude-persist-restored")
            .is_file()
    });
    assert_eq!(
        fs::read_to_string(
            fixture
                .root()
                .join("root/.claude/projects/test/session.jsonl")
        )
        .unwrap(),
        "initial"
    );
    fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
}

#[test]
fn external_launcher_change_is_saved_without_a_conversation_write() {
    let fixture = prepared();
    let health = fixture.root().join("run/ai-cli-manager/monitor.json");
    fixture.json(&["__internal", "watchdog"]);
    until(|| fs::read_to_string(&health).is_ok_and(|s| s.contains("\"watching\":true")));
    fixture.executable(
        "root/.local/share/claude/versions/2.0.0",
        "#!/bin/sh\necho 2.0.0\n",
    );
    let staged = fixture.root().join("root/.local/bin/staged");
    std::os::unix::fs::symlink("../share/claude/versions/2.0.0", &staged).unwrap();
    fs::rename(staged, fixture.root().join("root/.local/bin/claude")).unwrap();
    until(|| {
        fs::read_to_string(
            fixture
                .root()
                .join("mnt/user/appdata/claude-code/current/manifest.json"),
        )
        .is_ok_and(|s| s.contains("2.0.0"))
    });
    fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
}

#[test]
fn failed_credential_save_retries_without_another_signal() {
    let fixture = prepared();
    let health = fixture.root().join("run/ai-cli-manager/monitor.json");
    fixture.json(&["__internal", "watchdog"]);
    until(|| fs::read_to_string(&health).is_ok_and(|s| s.contains("\"watching\":true")));
    fixture.executable("bin/rsync","#!/bin/sh\nif mkdir \"$AI_CLI_MANAGER_TEST_ROOT/failure\" 2>/dev/null; then exit 28; fi\nexec /usr/bin/rsync \"$@\"\n");
    fixture.write("root/.claude/.credentials.json", r#"{"token":"test-only"}"#);
    until(|| fixture.root().join("failure").exists());
    until(|| {
        fixture
            .root()
            .join("mnt/user/appdata/claude-code/current/root/.claude/.credentials.json")
            .is_file()
    });
    fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
}

#[test]
fn missing_monitor_reports_periodic_fallback_without_failing_a_hook() {
    let fixture = prepared();
    let result = fixture.json(&["__internal", "signal", "--tool", "claude"]);
    assert_eq!(result["queued"], false);
    assert_eq!(result["fallback"], "periodic_save");
}

#[test]
fn repair_and_uninstall_preserve_neighboring_user_commands() {
    let fixture = prepared();
    let path = fixture.root().join("root/.claude/settings.json");
    let read = || serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
    let mut settings = read();
    let user = json!({"type":"command","command":"echo ai-cli-manager __internal signal"});
    settings["hooks"]["Stop"][1]["hooks"][0]["timeout"] = 10.into();
    settings["hooks"]["Stop"][1]["hooks"]
        .as_array_mut()
        .unwrap()
        .push(user.clone());
    fs::write(&path, settings.to_string()).unwrap();
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let mut repaired = read();
    assert_eq!(repaired["hooks"]["Stop"][1]["hooks"][0], user);
    assert_eq!(repaired["hooks"]["Stop"][2]["hooks"][0]["timeout"], 2);
    repaired["hooks"]["Stop"][2]["hooks"][0]["timeout"] = 9.into();
    fs::write(&path, repaired.to_string()).unwrap();
    fixture.json(&["__internal", "uninstall"]);
    let remaining = read();
    assert_eq!(remaining["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(remaining["hooks"]["Stop"][1]["hooks"][0], user);
}

#[test]
fn failed_uninstall_keeps_hooks_and_scheduling_and_respects_array_stop() {
    for stopping in [false, true] {
        let fixture = prepared();
        let files = || {
            [
                "root/.claude/settings.json",
                "boot/config/plugins/ai-cli-manager/schedule.cron",
            ]
            .map(|file| fs::read(fixture.root().join(file)).unwrap())
        };
        let before = files();
        if stopping {
            fixture.json(&["__internal", "event", "stopping"]);
            fixture.executable("bin/update_cron", "#!/bin/sh\nexit 1\n");
        } else {
            fs::rename(
                fixture.root().join("root/.claude-persist-restored"),
                fixture.root().join("moved"),
            )
            .unwrap();
        }
        let result = fixture.command(&["__internal", "uninstall"]);
        assert!(!result.status.success());
        assert_eq!(before, files());
        assert_eq!(
            fixture.root().join("run/ai-cli-manager/stopping").exists(),
            stopping
        );
        assert!(
            !fixture
                .root()
                .join("run/ai-cli-manager/maintenance")
                .exists()
        );
        if !stopping {
            fixture.json(&["__internal", "event", "stopping"]);
        }
    }
}

#[test]
fn cron_failure_does_not_skip_array_restore() {
    let fixture = prepared();
    fixture.executable("bin/update_cron", "#!/bin/sh\nexit 1\n");
    let result = fixture.command(&["__internal", "start"]);
    assert!(!result.status.success());
    let report: Value = serde_json::from_slice(
        &fs::read(fixture.root().join("run/ai-cli-manager/start.json")).unwrap(),
    )
    .unwrap();
    let job = fixture.wait(&report[0]["receipt"]);
    assert_eq!(job["state"], "succeeded", "{job}");
    let errors: Value = serde_json::from_slice(
        &fs::read(fixture.root().join("run/ai-cli-manager/start-errors.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(errors["cron"]["code"], "command_failed");
    fixture.json(&["__internal", "event", "stopping"]);
}

#[test]
fn resuming_an_upgrade_cannot_override_an_array_stop() {
    let fixture = prepared();
    fixture.json(&["__internal", "upgrade"]);
    assert!(
        fixture
            .root()
            .join("run/ai-cli-manager/maintenance")
            .exists()
    );
    fixture.json(&["__internal", "event", "stopping"]);
    assert_eq!(fixture.json(&["__internal", "resume"])["enqueued"], false);
    assert!(
        !fixture
            .root()
            .join("run/ai-cli-manager/maintenance")
            .exists()
    );
    let blocked = fixture.command(&["backup", "--tool", "claude"]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("stopping"));
}

#[test]
fn upgrade_preserves_existing_settings_schedules_and_conversation() {
    let fixture = prepared();
    let config = fixture.root().join("boot/config/plugins/ai-cli-manager");
    let settings = fs::read(config.join("settings.json")).unwrap();
    let cron = fs::read(config.join("schedule.cron")).unwrap();
    let session = "root/.claude/projects/test/session.jsonl";
    fixture.write(session, "work in progress");
    fixture.json(&["__internal", "upgrade"]);
    assert_eq!(fixture.json(&["__internal", "resume"])["enqueued"], true);
    let runtime = fixture.root().join("run/ai-cli-manager");
    until(|| runtime.join("start.json").exists() && runtime.join("monitor.json").exists());
    until(|| {
        let status = fixture.json(&["status", "--tool", "claude"]);
        status["tools"]["claude"]["operation"] == "idle"
            && status["tools"]["claude"]["monitor"]["watching"] == true
    });
    assert_eq!(settings, fs::read(config.join("settings.json")).unwrap());
    assert_eq!(cron, fs::read(config.join("schedule.cron")).unwrap());
    for dir in ["", "mnt/user/appdata/claude-code/current/"] {
        assert_eq!(
            fs::read_to_string(fixture.root().join(format!("{dir}{session}"))).unwrap(),
            "work in progress"
        );
    }
    fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
}
