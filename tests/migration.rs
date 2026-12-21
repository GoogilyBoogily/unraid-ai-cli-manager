#![cfg(feature = "test-support")]
mod common;
use serde_json::{Value, json};
use std::fs;

fn prepared() -> common::Fixture {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write("boot/config/plugins/ai-cli-manager/settings.json",&json!({"backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}).to_string());
    fixture.write(
        "boot/config/claude-code/claude-persist.sh",
        include_str!("fixtures/legacy/claude-persist.sh"),
    );
    let mut schedules = serde_json::Map::new();
    for tool in ["claude-code", "codex"] {
        for (action, frequency) in [
            ("restore", "start"),
            ("backup", "custom"),
            ("backup-on-stop", "stop"),
        ] {
            let path = format!("/boot/config/plugins/user.scripts/scripts/{tool}-{action}/script");
            schedules.insert(path.clone(),json!({"script":path,"frequency":frequency,"id":format!("{tool}-{action}"),"custom":"*/15 * * * *"}));
            if tool == "claude-code" {
                fixture.write(
                    path.trim_start_matches('/'),
                    &format!(
                        "#!/bin/bash\n/boot/config/claude-code/claude-persist.sh {}\n",
                        if action == "restore" {
                            "restore"
                        } else {
                            "backup"
                        }
                    ),
                );
            }
        }
    }
    schedules.insert("unrelated".to_owned(),json!({"script":"/unrelated","frequency":"daily","id":"other","custom":"","extra":"preserve"}));
    for path in [
        "boot/config/plugins/user.scripts/schedule.json",
        "tmp/user.scripts/schedule.json",
    ] {
        fixture.write(path, &Value::Object(schedules.clone()).to_string());
    }
    fixture.write("boot/config/plugins/user.scripts/customSchedule.cron","# Generated cron schedule for user.scripts\n*/15 * * * * /usr/local/emhttp/plugins/user.scripts/startCustom.php /boot/config/plugins/user.scripts/scripts/claude-code-backup/script > /dev/null 2>&1\n*/15 * * * * /usr/local/emhttp/plugins/user.scripts/startCustom.php /boot/config/plugins/user.scripts/scripts/codex-backup/script > /dev/null 2>&1\n");
    fixture.write(
        "mnt/user/appdata/claude-code/.claude/legacy.txt",
        "legacy retained",
    );
    fixture
}

#[test]
fn takeover_disables_only_selected_tool_in_both_copies_and_cron() {
    let fixture = prepared();
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    for path in [
        "boot/config/plugins/user.scripts/schedule.json",
        "tmp/user.scripts/schedule.json",
    ] {
        let schedule: Value =
            serde_json::from_slice(&fs::read(fixture.root().join(path)).expect("schedule"))
                .expect("JSON");
        for action in ["restore", "backup", "backup-on-stop"] {
            assert_eq!(
                schedule[format!(
                    "/boot/config/plugins/user.scripts/scripts/claude-code-{action}/script"
                )]["frequency"],
                "disabled"
            );
        }
        assert_eq!(
            schedule["/boot/config/plugins/user.scripts/scripts/codex-backup/script"]["frequency"],
            "custom"
        );
        assert_eq!(schedule["unrelated"]["extra"], "preserve");
    }
    let cron = fs::read_to_string(
        fixture
            .root()
            .join("boot/config/plugins/user.scripts/customSchedule.cron"),
    )
    .expect("cron");
    assert!(!cron.contains("claude-code-backup/script"));
    assert!(cron.contains("codex-backup/script"));
    assert_eq!(
        fs::read_to_string(
            fixture
                .root()
                .join("mnt/user/appdata/claude-code/legacy-migration-backup/.claude/legacy.txt")
        )
        .expect("legacy backup"),
        "legacy retained"
    );
}

#[test]
fn unknown_legacy_source_refuses_takeover_before_schedule_changes() {
    let fixture = prepared();
    let path = fixture
        .root()
        .join("boot/config/plugins/user.scripts/schedule.json");
    let before = fs::read(&path).expect("before");
    fixture.write(
        "boot/config/claude-code/claude-persist.sh",
        "#!/bin/bash\necho unknown\n",
    );
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "failed");
    assert_eq!(job["error_code"], "legacy_mismatch");
    assert_eq!(fs::read(path).expect("after"), before);
}

#[test]
fn failed_cron_takeover_rolls_back_only_owned_entries_and_live_policy() {
    let fixture = prepared();
    let cron = fixture
        .root()
        .join("boot/config/plugins/user.scripts/customSchedule.cron");
    let mut contents = fs::read_to_string(&cron).unwrap();
    let duplicate = contents.lines().nth(1).unwrap().to_owned();
    contents.push_str(&format!("{duplicate}\n"));
    fs::write(&cron, &contents).unwrap();
    let original = fs::read(
        fixture
            .root()
            .join("boot/config/plugins/user.scripts/schedule.json"),
    )
    .expect("schedule");
    fixture.executable("bin/update_cron","#!/bin/sh\nif [ ! -e \"$AI_CLI_MANAGER_TEST_ROOT/failed-once\" ]; then touch \"$AI_CLI_MANAGER_TEST_ROOT/failed-once\"; exit 1; fi\n");
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "failed", "{job}");
    assert_eq!(fs::read_to_string(&cron).unwrap(), contents);
    let after: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root()
                .join("boot/config/plugins/user.scripts/schedule.json"),
        )
        .expect("schedule"),
    )
    .expect("JSON");
    assert_eq!(
        after,
        serde_json::from_slice::<Value>(&original).expect("before")
    );
    let settings: Value = serde_json::from_slice(
        &fs::read(fixture.root().join("root/.claude/settings.json")).expect("config"),
    )
    .expect("JSON");
    assert!(settings.get("env").is_none());
}

#[test]
fn rollback_preserves_concurrent_unrelated_edits_and_multiple_owned_cron_lines() {
    let fixture = prepared();
    let cron = fixture
        .root()
        .join("boot/config/plugins/user.scripts/customSchedule.cron");
    let mut contents = fs::read_to_string(&cron).unwrap();
    contents.push_str("0 * * * * /usr/local/emhttp/plugins/user.scripts/startCustom.php /boot/config/plugins/user.scripts/scripts/claude-code-restore/script > /dev/null 2>&1\n");
    fs::write(&cron, &contents).unwrap();
    fixture.executable("bin/update_cron", "#!/bin/sh\nif [ ! -e \"$AI_CLI_MANAGER_TEST_ROOT/failed-once\" ]; then\n touch \"$AI_CLI_MANAGER_TEST_ROOT/failed-once\"\n /usr/bin/python3 -c 'import json,os,pathlib; p=pathlib.Path(os.environ[\"AI_CLI_MANAGER_TEST_ROOT\"])/\"boot/config/plugins/user.scripts/schedule.json\"; d=json.loads(p.read_text()); d[\"unrelated\"][\"extra\"]=\"concurrent\"; p.write_text(json.dumps(d))'\n exit 1\nfi\n");
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "failed");
    assert_eq!(job["error_code"], "command_failed", "{job}");
    let schedule: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root()
                .join("boot/config/plugins/user.scripts/schedule.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(schedule["unrelated"]["extra"], "concurrent");
    assert_eq!(fs::read_to_string(cron).unwrap(), contents);
}

#[test]
fn interrupted_disabled_phase_rolls_back_before_a_second_takeover_attempt() {
    let fixture = prepared();
    assert_eq!(
        fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]))["state"],
        "succeeded"
    );
    let path = fixture
        .root()
        .join("boot/config/plugins/ai-cli-manager/migration-claude.json");
    let mut journal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    journal["phase"] = "Disabled".into();
    fs::write(&path, journal.to_string()).unwrap();
    let result = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(result["state"], "failed");
    assert_eq!(result["error_code"], "needs_attention", "{result}");
    let schedule: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root()
                .join("boot/config/plugins/user.scripts/schedule.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        schedule["/boot/config/plugins/user.scripts/scripts/claude-code-backup/script"]["frequency"],
        "custom"
    );
    assert!(
        fixture
            .root()
            .join("mnt/user/appdata/claude-code/.claude/legacy.txt")
            .exists()
    );
    let cron = fs::read_to_string(
        fixture
            .root()
            .join("boot/config/plugins/ai-cli-manager/schedule.cron"),
    )
    .unwrap();
    assert!(!cron.contains("--tool claude"));
    assert_eq!(
        fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]))["state"],
        "succeeded"
    );
}

#[test]
fn initialization_waits_for_the_existing_legacy_lock() {
    let fixture = prepared();
    fs::create_dir_all(fixture.root().join("var/run")).unwrap();
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(fixture.root().join("var/run/claude-persist.lock"))
        .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let receipt = fixture.json(&["__internal", "initialize", "--tool", "claude"]);
    let job = fixture.json(&[
        "__internal",
        "job",
        "--identifier",
        receipt["job_identifier"].as_str().unwrap(),
    ]);
    assert_eq!(job["state"], "queued");
    drop(lock);
    assert_eq!(fixture.wait(&receipt)["state"], "succeeded");
}

#[test]
fn codex_takeover_preserves_an_already_committed_claude_takeover() {
    use std::os::unix::fs::symlink;
    let fixture = prepared();
    assert_eq!(
        fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]))["state"],
        "succeeded"
    );
    fixture.write(
        "boot/config/codex/codex-persist.sh",
        include_str!("fixtures/legacy/codex-persist.sh"),
    );
    for action in ["restore", "backup", "backup-on-stop"] {
        fixture.write(
            &format!("boot/config/plugins/user.scripts/scripts/codex-{action}/script"),
            &format!(
                "#!/bin/sh\n/boot/config/codex/codex-persist.sh {}\n",
                if action == "restore" {
                    "restore"
                } else {
                    "backup"
                }
            ),
        );
    }
    let release = "root/.codex/packages/standalone/releases/1.0.0-linux";
    fixture.write(
        &format!("{release}/codex-package.json"),
        r#"{"layoutVersion":1,"version":"1.0.0","entrypoint":"bin/codex"}"#,
    );
    for helper in [
        "bin/codex",
        "bin/codex-code-mode-host",
        "codex-path/rg",
        "codex-resources/bwrap",
    ] {
        fixture.executable(
            &format!("{release}/{helper}"),
            "#!/bin/sh\necho codex-cli 1.0.0\n",
        );
    }
    symlink(
        fixture.root().join(release),
        fixture
            .root()
            .join("root/.codex/packages/standalone/current"),
    )
    .unwrap();
    symlink(
        fixture.root().join(format!("{release}/bin/codex")),
        fixture.root().join("root/.local/bin/codex"),
    )
    .unwrap();
    fixture.write("root/.codex-persist-restored", "legacy marker");
    fixture.write(
        "root/.codex/config.toml",
        "approval_policy = \"on-request\"\n",
    );
    fixture.write("mnt/user/appdata/codex/.codex/old.txt", "retain old codex");
    assert_eq!(
        fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]))["state"],
        "succeeded"
    );
    for path in [
        "boot/config/plugins/user.scripts/schedule.json",
        "tmp/user.scripts/schedule.json",
    ] {
        let schedule: Value =
            serde_json::from_slice(&fs::read(fixture.root().join(path)).unwrap()).unwrap();
        for tool in ["claude-code", "codex"] {
            for action in ["restore", "backup", "backup-on-stop"] {
                assert_eq!(
                    schedule[format!(
                        "/boot/config/plugins/user.scripts/scripts/{tool}-{action}/script"
                    )]["frequency"],
                    "disabled"
                );
            }
        }
        assert_eq!(schedule["unrelated"]["extra"], "preserve");
    }
    assert!(
        fixture
            .root()
            .join("mnt/user/appdata/claude-code/current")
            .exists()
    );
    assert!(
        fixture
            .root()
            .join("mnt/user/appdata/codex/legacy-migration-backup/.codex/old.txt")
            .exists()
    );
}

#[test]
fn legacy_cleanup_requires_a_matching_takeover_and_rechecks_unknown_entries() {
    let fixture = prepared();
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let report = fixture.wait(&fixture.json(&["__internal", "usage", "--tool", "claude"]));
    let policy = report["result"]["details"]["legacy"]
        .as_str()
        .unwrap_or_else(|| panic!("{report}"));
    let cleanup = || {
        fixture.wait(&fixture.json(&[
            "__internal",
            "cleanup",
            "--tool",
            "claude",
            "--kind",
            "legacy",
            "--identifier",
            policy,
            "--confirm",
        ]))
    };
    let backup = fixture
        .root()
        .join("mnt/user/appdata/claude-code/legacy-migration-backup");
    fs::write(backup.join("unrelated"), "keep").unwrap();
    assert_eq!(cleanup()["state"], "failed");
    fs::rename(backup.join("unrelated"), fixture.root().join("unrelated")).unwrap();
    assert_eq!(cleanup()["state"], "succeeded");
    assert!(!backup.exists());
    assert!(
        fixture
            .root()
            .join("boot/config/claude-code/claude-persist.sh")
            .is_file()
    );
}

#[test]
fn preflight_is_read_only_and_does_not_execute_the_live_package() {
    let fixture = prepared();
    for name in ["mountpoint", "curl"] {
        fixture.executable(&format!("bin/{name}"), "#!/bin/sh\nexit 1\n");
    }
    fixture.executable(
        "root/.local/share/claude/versions/1.0.0",
        "#!/bin/sh\ntouch \"$AI_CLI_MANAGER_TEST_ROOT/executed\"\nexit 1\n",
    );
    fixture.write(
        "root/.claude/settings.json",
        r#"{"sensitive":"never-print-this"}"#,
    );
    let snapshot = || {
        [
            "root/.claude/settings.json",
            "boot/config/plugins/user.scripts/schedule.json",
            "tmp/user.scripts/schedule.json",
            "boot/config/plugins/user.scripts/customSchedule.cron",
        ]
        .map(|file| fs::read(fixture.root().join(file)).unwrap())
    };
    let before = snapshot();
    let report = fixture.json(&["preflight", "--tool", "claude", "--json"]);
    assert_eq!(report["checks_passed"], true, "{report}");
    assert_eq!(report["tools"]["claude"]["legacy"], "matched");
    assert!(
        report["tools"]["claude"]["required_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(!report.to_string().contains("never-print-this"));
    assert_eq!(before, snapshot());
    for path in [
        "run/ai-cli-manager",
        "executed",
        "mnt/user/appdata/claude-code/generations",
        "mnt/user/appdata/claude-code/legacy-migration-backup",
    ] {
        assert!(!fixture.root().join(path).exists(), "{path}");
    }
}

#[test]
fn inconsistent_legacy_inputs_block_preflight_and_takeover() {
    for issue in [
        "missing_source",
        "different_id",
        "foreign_command",
        "wrong_frequency",
    ] {
        let fixture = prepared();
        let cron = fixture
            .root()
            .join("boot/config/plugins/user.scripts/customSchedule.cron");
        match issue {
            "missing_source" => fs::rename(fixture.root().join("boot/config/claude-code/claude-persist.sh"),fixture.root().join("moved")).unwrap(),
            "foreign_command" => fs::write(&cron, "*/15 * * * * other /boot/config/plugins/user.scripts/scripts/claude-code-backup/script; echo changed\n").unwrap(),
            _ => {
                let file = fixture.root().join("tmp/user.scripts/schedule.json");
                let mut entries: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                let entry=&mut entries["/boot/config/plugins/user.scripts/scripts/claude-code-backup/script"];
                if issue=="different_id" {entry["id"]=json!("changed")} else {entry["frequency"]=json!("start")}
                fs::write(file,entries.to_string()).unwrap();
            }
        }
        let before = fs::read(&cron).unwrap();
        let output = fixture.command(&["preflight", "--tool", "claude", "--json"]);
        assert!(!output.status.success());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            report["tools"]["claude"]["error_code"], "legacy_mismatch",
            "{issue} {report}"
        );
        let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
        assert_eq!(job["error_code"], "legacy_mismatch", "{issue} {job}");
        assert_eq!(before, fs::read(&cron).unwrap());
        assert!(
            !fixture
                .root()
                .join("mnt/user/appdata/claude-code/current")
                .exists()
        );
    }
}

#[test]
fn linked_codex_home_blocks_setup_before_install_or_policy_changes() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    let state = f.root().join("mnt/user/appdata/external");
    f.write("mnt/user/appdata/external/config.toml", "keep=true");
    std::os::unix::fs::symlink(&state, f.root().join("root/.codex")).unwrap();
    let result = f.command(&["preflight", "--tool", "codex", "--json"]);
    assert!(!result.status.success());
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["tools"]["codex"]["error_code"], "linked_agent_home");
    let status = f.json(&["status", "--tool", "codex", "--json"]);
    assert_eq!(status["tools"]["codex"]["linked_home"], true);
    let job = f.wait(&f.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["error_code"], "linked_agent_home", "{job}");
    assert_eq!(job["installation"], "not_attempted");
    assert_eq!(fs::read_link(f.root().join("root/.codex")).unwrap(), state);
    assert_eq!(
        fs::read_to_string(state.join("config.toml")).unwrap(),
        "keep=true"
    );
    assert_eq!(fs::read_dir(state).unwrap().count(), 1);
}
