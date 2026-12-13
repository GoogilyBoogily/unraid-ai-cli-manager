#![cfg(feature = "test-support")]
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

fn settings(fixture: &common::Fixture, automatic: bool) {
    fixture.write("boot/config/plugins/ai-cli-manager/settings.json", &json!({"backup_interval_minutes":15,"claude":{"enabled":true,"initialized":true,"automatic_updates":automatic},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}).to_string());
}
fn installer(fixture: &common::Fixture, version: &str) {
    fixture.write(
        "boot/config/plugins/ai-cli-manager/test-approved-versions.json",
        &json!({"claude":{"version":version,"server_verified":true},"codex":null}).to_string(),
    );
    fixture.write("vendor-installer.sh", "#!/bin/bash\nset -eu\nmkdir -p \"$HOME/.local/share/claude/versions\" \"$HOME/.local/bin\" \"$HOME/.claude\"\nprintf '#!/bin/sh\\necho \"%s (Claude Code)\"\\n' \"$1\" > \"$HOME/.local/share/claude/versions/$1\"\nchmod 700 \"$HOME/.local/share/claude/versions/$1\"\nln -s \"$HOME/.local/share/claude/versions/$1\" \"$HOME/.local/bin/claude\"\n");
    fixture.executable("bin/curl", "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do if [ \"$1\" = '--output' ]; then cp \"$AI_CLI_MANAGER_TEST_ROOT/vendor-installer.sh\" \"$2\"; exit 0; fi; shift; done\nexit 22\n");
}
#[test]
fn manual_update_works_with_automatic_updates_off_and_persists() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, false);
    installer(&fixture, "1.1.0");
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["installation"], "succeeded");
    assert_eq!(job["persistence"], "succeeded");
    assert!(
        fixture
            .root()
            .join("root/.local/share/claude/versions/1.0.0")
            .exists()
    );
    assert_eq!(
        fs::read_to_string(fixture.root().join("root/.claude/settings.json"))
            .expect("settings")
            .parse::<Value>()
            .expect("JSON")["userSetting"],
        42
    );
}
#[test]
fn same_version_skips_download_and_newer_manual_version_is_not_downgraded() {
    for (installed, target) in [("1.0.0", "1.0.0"), ("2.0.0", "1.0.0")] {
        let fixture = common::Fixture::new();
        fixture.mount();
        fixture.manager_programs();
        fixture.claude(installed);
        settings(&fixture, true);
        installer(&fixture, target);
        fixture.executable("bin/curl", "#!/bin/sh\nexit 99\n");
        let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
        assert_eq!(job["state"], "succeeded", "{job}");
        assert_eq!(job["installation"], "not_attempted");
        assert!(
            fixture
                .root()
                .join(format!("root/.local/share/claude/versions/{installed}"))
                .exists()
        );
    }
}
#[test]
fn initialize_is_explicit_and_preserves_existing_user_configuration() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write("boot/config/plugins/ai-cli-manager/settings.json", &json!({"backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}).to_string());
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let configuration: Value = serde_json::from_slice(
        &fs::read(fixture.root().join("root/.claude/settings.json")).expect("config"),
    )
    .expect("JSON");
    assert_eq!(configuration["userSetting"], 42);
    assert_eq!(configuration["env"]["DISABLE_AUTOUPDATER"], "1");
    assert!(configuration["env"].get("DISABLE_UPDATES").is_none());
    let saved: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root()
                .join("boot/config/plugins/ai-cli-manager/settings.json"),
        )
        .expect("settings"),
    )
    .expect("JSON");
    assert_eq!(saved["claude"]["initialized"], true);
    assert_eq!(saved["claude"]["enabled"], true);
    assert_eq!(saved["codex"]["enabled"], false);
}
#[test]
fn invalid_settings_reject_before_writing() {
    let fixture = common::Fixture::new();
    fixture.manager_programs();
    let path = fixture
        .root()
        .join("boot/config/plugins/ai-cli-manager/settings.json");
    let before = fs::read(&path).expect("settings");
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
        .env("AI_CLI_MANAGER_TEST_ROOT", fixture.root())
        .args(["__internal", "settings"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("manager");
    child
        .stdin
        .take()
        .expect("input")
        .write_all(b"{\"backup_interval_minutes\":7}")
        .expect("write settings");
    assert!(!child.wait_with_output().expect("response").status.success());
    assert_eq!(fs::read(path).expect("settings"), before);
}

#[test]
fn failed_candidate_retains_selection_and_policy_and_no_update_receipt() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    fixture.write("vendor-installer.sh", "#!/bin/sh\nexit 17\n");
    let before = fs::read(fixture.root().join("root/.claude/settings.json")).unwrap();
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["state"], "failed");
    assert_eq!(job["error_code"], "installer_failed");
    assert!(
        fs::canonicalize(fixture.root().join("root/.local/bin/claude"))
            .unwrap()
            .ends_with("1.0.0")
    );
    assert_eq!(
        fs::read(fixture.root().join("root/.claude/settings.json")).unwrap(),
        before
    );
    assert!(
        !fixture
            .root()
            .join("mnt/user/appdata/claude-code/last-update.json")
            .exists()
    );
}

#[test]
fn successful_installation_reports_later_persistence_failure_separately() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    fixture.executable("bin/rsync","#!/bin/sh\nif [ -e \"$AI_CLI_MANAGER_TEST_ROOT/root/.local/share/claude/versions/1.1.0\" ]; then exit 28; fi\nexec /usr/bin/rsync \"$@\"\n");
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["state"], "failed", "{job}");
    assert_eq!(job["installation"], "succeeded");
    assert_eq!(job["persistence"], "failed");
    assert!(
        fs::canonicalize(fixture.root().join("root/.local/bin/claude"))
            .unwrap()
            .ends_with("1.1.0")
    );
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(status["tools"]["claude"]["versions"]["cached"], "1.0.0");
    assert!(
        !fixture
            .root()
            .join("mnt/user/appdata/claude-code/last-update.json")
            .exists()
    );
}

fn codex_installer(fixture: &common::Fixture, version: &str) {
    fixture.write(
        "boot/config/plugins/ai-cli-manager/test-approved-versions.json",
        &json!({"claude":null,"codex":{"version":version,"server_verified":true}}).to_string(),
    );
    fixture.write("vendor-installer.sh",r#"#!/bin/sh
set -eu
version=$2
release="$HOME/.codex/packages/standalone/releases/$version-x86_64-unknown-linux-musl"
mkdir -p "$release/bin" "$release/codex-path" "$release/codex-resources" "$HOME/.local/bin"
printf '{"layoutVersion":1,"version":"%s","entrypoint":"bin/codex"}' "$version" > "$release/codex-package.json"
for helper in bin/codex bin/codex-code-mode-host codex-path/rg codex-resources/bwrap; do
  printf '#!/bin/sh\necho codex-cli %s\n' "$version" > "$release/$helper"
  chmod 700 "$release/$helper"
done
ln -s "$release" "$HOME/.codex/packages/standalone/current"
ln -s "$release/bin/codex" "$HOME/.local/bin/codex"
printf '%s\n' "$version" > "$HOME/.codex/packages/standalone/auto-update-version"
mkdir -p "$HOME/.codex/packages/app-server-daemon/releases/candidate"
printf replaced > "$HOME/.codex/packages/app-server-daemon/releases/candidate/daemon"
"#);
    fixture.executable("bin/curl","#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do if [ \"$1\" = '--output' ]; then cp \"$AI_CLI_MANAGER_TEST_ROOT/vendor-installer.sh\" \"$2\"; exit 0; fi; shift; done\nexit 22\n");
}

#[test]
fn fresh_codex_requires_opt_in_for_host_policy_and_never_copies_updater_metadata_or_daemon() {
    for consent in [false, true] {
        let fixture = common::Fixture::new();
        fixture.mount();
        fixture.manager_programs();
        fixture.write("boot/config/plugins/ai-cli-manager/settings.json",r#"{"backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}"#);
        codex_installer(&fixture, "1.0.0");
        let mut arguments = vec!["__internal", "initialize", "--tool", "codex"];
        if consent {
            arguments.push("--host-execution-opt-in");
        }
        let job = fixture.wait(&fixture.json(&arguments));
        assert_eq!(job["state"], "succeeded", "{job}");
        let configuration: toml_edit::DocumentMut =
            fs::read_to_string(fixture.root().join("root/.codex/config.toml"))
                .unwrap()
                .parse()
                .unwrap();
        assert_eq!(
            configuration
                .get("sandbox_mode")
                .and_then(|item| item.as_str()),
            if consent {
                Some("danger-full-access")
            } else {
                None
            }
        );
        assert_eq!(
            configuration
                .get("approval_policy")
                .and_then(|item| item.as_str()),
            if consent { Some("on-request") } else { None }
        );
        assert!(
            !fixture
                .root()
                .join("root/.codex/packages/standalone/auto-update-version")
                .exists()
        );
        assert!(
            !fixture
                .root()
                .join("root/.codex/packages/app-server-daemon/releases/candidate")
                .exists()
        );
        fixture.write(
            "root/.codex/packages/standalone/auto-update-version",
            "1.0.0\n",
        );
        fixture.write(
            "root/.codex/packages/app-server-daemon/releases/old/daemon",
            "keep-running-daemon",
        );
        codex_installer(&fixture, "1.1.0");
        assert_eq!(
            fixture.wait(&fixture.json(&["update", "--tool", "codex"]))["state"],
            "succeeded"
        );
        assert_eq!(
            fs::read(
                fixture
                    .root()
                    .join("root/.codex/packages/standalone/auto-update-version")
            )
            .unwrap(),
            b""
        );
        assert_eq!(
            fs::read_to_string(
                fixture
                    .root()
                    .join("root/.codex/packages/app-server-daemon/releases/old/daemon")
            )
            .unwrap(),
            "keep-running-daemon"
        );
        assert!(
            !fixture
                .root()
                .join("root/.codex/packages/app-server-daemon/releases/candidate")
                .exists()
        );
    }
}

#[test]
fn newer_manual_version_cannot_inherit_an_older_targets_policy_verification() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("2.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.0.0");
    assert_eq!(
        fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]))["state"],
        "succeeded"
    );
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(
        status["tools"]["claude"]["native_update_policy"]["verified_on_server"],
        false
    );
}

#[test]
fn codex_preserves_user_hooks_and_never_grants_trust() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    codex_installer(&fixture, "1.0.0");
    fixture.write(
        "root/.codex/hooks.json",
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"keep-me"}]}]}}"#,
    );
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let file = fixture.root().join("root/.codex/hooks.json");
    let mut hooks: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(hooks["hooks"]["Stop"][0]["hooks"][0]["command"], "keep-me");
    assert_eq!(hooks["hooks"]["Stop"][1]["hooks"][0]["type"], "command");
    let status =
        || fixture.json(&["status", "--tool", "codex"])["tools"]["codex"]["hook_health"].clone();
    assert_eq!(status(), "Awaiting trust");
    hooks["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"] = 1.into();
    fs::write(&file, hooks.to_string()).unwrap();
    assert_eq!(status(), "Missing");
}

fn change_policy(fixture: &common::Fixture, change: Value) -> bool {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
        .env("AI_CLI_MANAGER_TEST_ROOT", fixture.root())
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
        .write_all(change.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap().status.success()
}

#[test]
fn pinned_downgrade_requires_current_explicit_confirmation() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("2.0.0");
    settings(&fixture, false);
    installer(&fixture, "1.0.0");
    assert!(!change_policy(
        &fixture,
        json!({"tool":"claude","release_policy":{"pinned":"../1.0.0"}})
    ));
    assert!(change_policy(
        &fixture,
        json!({"tool":"claude","release_policy":{"pinned":"1.0.0"}})
    ));
    let ordinary = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(ordinary["installation"], "not_attempted");
    let restore = |version: &str| {
        fixture.wait(&fixture.json(&[
            "__internal",
            "restore-version",
            "--tool",
            "claude",
            "--version",
            version,
            "--confirm",
        ]))
    };
    assert_eq!(restore("1.1.0")["error_code"], "target_changed");
    assert_eq!(restore("1.0.0")["installation"], "succeeded");
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["versions"]["installed"],
        "1.0.0"
    );
    assert!(
        fixture
            .root()
            .join("root/.local/share/claude/versions/2.0.0")
            .exists()
    );
}

#[test]
fn deferred_automatic_update_rechecks_catalog_and_obeys_disable() {
    for cancel in [true, false] {
        let fixture = common::Fixture::new();
        fixture.mount();
        fixture.manager_programs();
        fixture.claude("1.0.0");
        settings(&fixture, true);
        installer(&fixture, "1.1.0");
        assert!(change_policy(
            &fixture,
            json!({"tool":"claude","defer_while_active":true})
        ));
        let program = fixture.root().join("root/.local/share/claude/sleep");
        fs::copy("/bin/sleep", &program).unwrap();
        let mut session = Command::new(program).arg("20").spawn().unwrap();
        let refused = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
        assert_eq!(refused["error_code"], "sessions_active");
        let report = fixture.json(&["status", "--tool", "claude"]);
        assert!(report["tools"]["claude"]["job"]["refusal"].is_string());
        assert!(
            !report["tools"]["claude"]["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["code"] == "sessions_active")
        );
        let job = fixture.wait(&fixture.json(&[
            "__internal",
            "tick",
            "--operation",
            "update",
            "--tool",
            "claude",
        ]));
        assert_eq!(job["result"]["details"]["deferred"], true, "{job}");
        assert!(session.try_wait().unwrap().is_none());
        if cancel {
            assert!(change_policy(
                &fixture,
                json!({"tool":"claude","automatic_updates":false})
            ));
        }
        installer(&fixture, "1.2.0");
        session.kill().unwrap();
        session.wait().unwrap();
        fixture.json(&["__internal", "watchdog"]);
        let status = || fixture.json(&["status", "--tool", "claude"])["tools"]["claude"].clone();
        if !cancel {
            let job = fixture.wait(&status()["job"]);
            assert_eq!(job["installation"], "succeeded", "{job}");
        }
        let report = status();
        assert_eq!(report["update_deferred"], false);
        assert_eq!(
            report["versions"]["installed"],
            if cancel { "1.0.0" } else { "1.2.0" }
        );
        fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
    }
}

#[test]
fn daily_update_survives_a_busy_save_lock() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    fixture.write("var/run/claude-persist.lock", "");
    let lock = fs::File::open(fixture.root().join("var/run/claude-persist.lock")).unwrap();
    lock.lock().unwrap();
    let result = fixture.json(&[
        "__internal",
        "tick",
        "--operation",
        "update",
        "--tool",
        "claude",
    ]);
    assert_eq!(result["deferred"], true);
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["deferral_reason"],
        "busy"
    );
    drop(lock);
    fixture.json(&["__internal", "watchdog"]);
    let status = fixture.json(&["status", "--tool", "claude"]);
    let job = fixture.wait(&status["tools"]["claude"]["job"]);
    assert_eq!(job["installation"], "succeeded", "{job}");
    fixture.json(&["__internal", "shutdown", "--budget-milliseconds", "6000"]);
}

#[test]
fn policy_selects_only_verified_stable_or_pinned_releases() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, false);
    fixture.write("boot/config/plugins/ai-cli-manager/test-approved-versions.json",&json!({
        "claude":{"version":"1.0.0","server_verified":true,"latest_stable":true},
        "additional_claude":[{"version":"1.10.0","server_verified":true},{"version":"1.2.0","server_verified":true},{"version":"3.0.0","server_verified":false}],"codex":null
    }).to_string());
    for (policy, expected) in [
        (json!("latest_stable"), json!("1.0.0")),
        (json!("verified_only"), json!("1.10.0")),
        (json!({"pinned":"1.2.0"}), json!("1.2.0")),
        (json!({"pinned":"3.0.0"}), Value::Null),
    ] {
        assert!(change_policy(
            &fixture,
            json!({"tool":"claude","release_policy":policy})
        ));
        assert_eq!(
            fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["configured_version"],
            expected
        );
    }
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["error_code"], "unapproved_target");
}

#[test]
fn external_update_during_download_keeps_its_selection() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    fixture.executable(
        "root/.local/share/claude/versions/2.0.0",
        "#!/bin/sh\necho 2.0.0\n",
    );
    let mut script = fs::OpenOptions::new()
        .append(true)
        .open(fixture.root().join("vendor-installer.sh"))
        .unwrap();
    writeln!(script,r#"ln -sfn ../share/claude/versions/2.0.0 "$AI_CLI_MANAGER_TEST_ROOT/root/.local/bin/claude""#).unwrap();
    let result = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(result["error_code"], "selection_changed", "{result}");
    assert!(
        fixture
            .root()
            .join("root/.local/bin/claude")
            .canonicalize()
            .unwrap()
            .ends_with("2.0.0")
    );
}

#[test]
fn codex_switches_both_launchers_through_one_selector() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    codex_installer(&fixture, "1.0.0");
    let result = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    codex_installer(&fixture, "1.1.0");
    let result = fixture.wait(&fixture.json(&["update", "--tool", "codex"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    let current = fixture
        .root()
        .join("root/.codex/packages/standalone/current");
    assert!(
        current
            .canonicalize()
            .unwrap()
            .ends_with("1.1.0-x86_64-unknown-linux-musl")
    );
    for name in ["codex", "codex-code-mode-host"] {
        let launcher = fixture.root().join("root/.local/bin").join(name);
        assert_eq!(
            fs::read_link(launcher).unwrap(),
            current.join("bin").join(name)
        );
    }
    assert!(
        fixture
            .root()
            .join(
                "root/.codex/packages/standalone/releases/1.0.0-x86_64-unknown-linux-musl/bin/codex"
            )
            .is_file()
    );
}

#[test]
fn live_codex_helpers_match_their_release_and_daemon_survives_switch() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    codex_installer(&fixture, "1.0.0");
    let start = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(start["state"], "succeeded", "{start}");
    let status = || fixture.json(&["status", "--tool", "codex"])["tools"]["codex"].clone();
    let packages = fixture.root().join("root/.codex/packages");
    let helper = packages.join("standalone/current/codex-path/rg");
    fs::copy("/bin/sleep", &helper).unwrap();
    let mut running = Command::new(helper).arg("60").spawn().unwrap();
    let report = status();
    assert_eq!(report["restart_required"], false, "{report}");
    running.kill().unwrap();
    running.wait().unwrap();
    let daemon = packages.join("app-server-daemon/releases/old");
    fs::create_dir_all(&daemon).unwrap();
    fs::write(daemon.join("codex-package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    fs::copy("/bin/sleep", daemon.join("daemon")).unwrap();
    let mut process = Command::new(daemon.join("daemon"))
        .arg("60")
        .spawn()
        .unwrap();
    codex_installer(&fixture, "1.1.0");
    let update = fixture.wait(&fixture.json(&[
        "__internal",
        "tick",
        "--tool",
        "codex",
        "--operation",
        "update",
    ]));
    assert_eq!(update["installation"], "succeeded", "{update}");
    assert!(process.try_wait().unwrap().is_none());
    let report = status();
    assert_eq!(report["versions"]["daemon"], json!(["1.0.0"]));
    assert_eq!(report["versions"]["installed"], "1.1.0");
    assert_eq!(report["restart_required"], true);
    process.kill().unwrap();
    process.wait().unwrap();
    assert_eq!(status()["restart_required"], false);
}

#[test]
fn readiness_is_local_isolated_and_stops_admission() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write(
        "root/.claude/.credentials.json",
        r#"{"token":"PRIVATE-TOKEN"}"#,
    );
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    fixture.write("root/.ai-cli-manager/policy-codex.json", "PRIVATE-BROKEN");
    let status = || fixture.json(&["status", "--tool", "all", "--json"])["tools"].clone();
    let report = status();
    assert_eq!(report["codex"]["status_unavailable"], true);
    assert_eq!(report["codex"]["accepting_sessions"], false);
    assert_eq!(report["claude"]["vendor_approved"], false);
    assert_eq!(report["claude"]["readiness"], "ready", "{report}");
    assert_eq!(report["claude"]["accepting_sessions"], true);
    assert!(!report.to_string().contains("PRIVATE"));
    fixture.write(
        "run/ai-cli-manager/events-claude.json",
        r#"[{"secret":"PRIVATE"}]"#,
    );
    let isolated = status();
    assert_eq!(isolated["claude"]["log_error"], "invalid_data");
    assert_eq!(isolated["claude"]["accepting_sessions"], true);
    assert!(!isolated.to_string().contains("PRIVATE"));
    let lock = fixture.root().join("run/ai-cli-manager/monitor.lock");
    fs::rename(&lock, lock.with_extension("old")).unwrap();
    fs::create_dir(&lock).unwrap();
    let unavailable = status();
    assert_eq!(unavailable["claude"]["monitor"]["error"], "io_failure");
    assert_eq!(unavailable["claude"]["operational"], true);
    fixture.json(&["__internal", "event", "stopping"]);
    assert_eq!(status()["claude"]["accepting_sessions"], false);
}

#[test]
fn optional_logs_and_recovery_notifications_are_isolated() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write("root/.claude/history.jsonl", "PRIVATE-HISTORY");
    fixture.executable(
        "bin/notify",
        "#!/bin/sh\necho \"$@\" >> \"$AI_CLI_MANAGER_TEST_ROOT/messages\"\n",
    );
    let save = || fixture.wait(&fixture.json(&["backup", "--tool", "claude"]));
    let log = fixture
        .root()
        .join("mnt/user/appdata/claude-code/ai-cli-manager-events-0.jsonl");
    assert_eq!(save()["state"], "succeeded");
    assert!(!log.exists());
    let mut preferences = json!({"diagnostics":{"saves":true,"updates":false,"initialization":true,"recovery":true,"persistent":true,"size_kib":16,"files":2}});
    assert!(change_policy(&fixture, preferences.clone()));
    preferences["diagnostics"]["files"] = json!(11);
    assert!(!change_policy(&fixture, preferences));
    fixture.executable("bin/rsync", "#!/bin/sh\necho PRIVATE-ERROR >&2\nexit 23\n");
    assert_eq!(save()["state"], "failed");
    assert_eq!(
        fixture.wait(&fixture.json(&["update", "--tool", "claude"]))["state"],
        "failed"
    );
    assert_eq!(save()["state"], "failed");
    assert!(!fs::read_to_string(&log).unwrap().contains("PRIVATE"));
    fs::write(&log, "x".repeat(16384)).unwrap();
    fixture.executable("bin/rsync", "#!/bin/sh\nexec /usr/bin/rsync \"$@\"\n");
    assert_eq!(save()["state"], "succeeded");
    assert!(log.with_file_name("ai-cli-manager-events-1.jsonl").exists());
    let event: Value = serde_json::from_slice(&fs::read(&log).unwrap()).unwrap();
    assert_eq!(event["state"], "succeeded");
    fixture.json(&["__internal", "test-notification"]);
    let messages = fs::read_to_string(fixture.root().join("messages")).unwrap();
    assert_eq!(messages.lines().count(), 3, "{messages}");
    assert!(
        messages.contains("-i alert")
            && messages.contains("recovered")
            && messages.contains("test")
    );
    assert!(!messages.contains("PRIVATE"));
    assert!(
        !fixture
            .json(&["status", "--tool", "claude"])
            .to_string()
            .contains("PRIVATE")
    );
}

#[test]
fn deferred_update_survives_failed_target_resolution() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write("run/ai-cli-manager/claude-deferred.json", "{}");
    let job = fixture.wait(&fixture.json(&[
        "__internal",
        "tick",
        "--operation",
        "update",
        "--tool",
        "claude",
    ]));
    assert_eq!(job["error_code"], "unapproved_target");
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["update_deferred"],
        true
    );
}
