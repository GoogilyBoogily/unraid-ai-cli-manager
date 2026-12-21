#![cfg(feature = "test-support")]
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

fn copy_sleep(path: &std::path::Path) {
    // A concurrent fork can inherit an open writer and make exec fail with ETXTBSY.
    assert!(
        Command::new("cp")
            .arg("/bin/sleep")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

fn settings(fixture: &common::Fixture, automatic: bool) {
    fixture.write("boot/config/plugins/ai-cli-manager/settings.json", &json!({"backup_interval_minutes":15,"claude":{"enabled":true,"initialized":true,"automatic_updates":automatic,"upstream_enabled":true},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}).to_string());
}
fn vendor(f: &common::Fixture) {
    f.executable(
        "bin/curl",
        r#"#!/bin/sh
set -eu
cd "$AI_CLI_MANAGER_TEST_ROOT"
while [ "$1" != "--output" ]; do shift; done
case "$3" in
  https://downloads.claude.ai/claude-code-releases/*|https://releases.openai.com/codex/*) ;;
  *) exit 22;;
esac
name=$(basename "$3")
echo "$name" >> requests
if [ "$name" = claude ] || [ "$name" = release.json ];then
  if [ -f intercept ];then . ./intercept;fi
fi
cp "upstream/$name" "$2"
"#,
    );
}
fn installer(f: &common::Fixture, version: &str) {
    vendor(f);
    f.write(
        "fixture-signing-key.asc",
        include_str!("fixtures/upstream/key.asc"),
    );
    f.write("upstream/stable", version);
    f.write("upstream/latest", version);
    f.write(
        "upstream/claude",
        &format!("#!/bin/sh\necho \"{version} (Claude Code)\"\n"),
    );
    for (file, suffix) in [("manifest.json", "json"), ("manifest.json.sig", "sig")] {
        fs::copy(
            format!("tests/fixtures/upstream/{version}.{suffix}"),
            f.root().join("upstream").join(file),
        )
        .unwrap();
    }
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
        assert!(change_policy(
            &fixture,
            json!({"tool":"claude","release_policy":{"pinned":target}})
        ));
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
    fixture.write("upstream/claude", "invalid binary");
    let before = fs::read(fixture.root().join("root/.claude/settings.json")).unwrap();
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["state"], "failed");
    assert_eq!(job["error_code"], "integrity_failed");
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

const ARCHIVE: &str = "codex-package-x86_64-unknown-linux-musl.tar.gz";
fn codex_installer(f: &common::Fixture, version: &str) {
    vendor(f);
    for tool in ["tar", "gzip"] {
        f.executable(
            &format!("bin/{tool}"),
            &format!("#!/bin/sh\nexec /usr/bin/{tool} \"$@\"\n"),
        );
    }
    f.executable("bin/cosign",r#"#!/bin/sh
set -eu
test "$1" = verify-blob && test "$2" = --bundle && test "$4" = --certificate-identity &&
test "$5" = "https://github.com/openai/codex/.github/workflows/rust-release.yml@refs/tags/rust-v$(cat "$3")" &&
test "$6" = --certificate-oidc-issuer && test "$7" = https://token.actions.githubusercontent.com && test -s "$8"
"#);
    f.write(
        "payload/codex-package.json",
        &json!({"layoutVersion":1,"version":version,"entrypoint":"bin/codex"}).to_string(),
    );
    for helper in [
        "bin/codex",
        "bin/codex-code-mode-host",
        "codex-path/rg",
        "codex-resources/bwrap",
    ] {
        f.executable(
            &format!("payload/{helper}"),
            &format!("#!/bin/sh\necho codex-cli {version}\n"),
        );
    }
    f.write(&format!("upstream/{ARCHIVE}.sigstore"), version);
    let root = f.root().join("upstream");
    assert!(
        Command::new("tar")
            .current_dir(f.root().join("payload"))
            .arg("-czf")
            .arg(root.join(ARCHIVE))
            .args(["bin", "codex-path", "codex-resources", "codex-package.json"])
            .status()
            .unwrap()
            .success()
    );
    let hash = |name: &str| {
        String::from_utf8(
            Command::new("sha256sum")
                .arg(root.join(name))
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()[..64]
            .to_owned()
    };
    f.write(
        "upstream/codex-package_SHA256SUMS",
        &format!("{}  {ARCHIVE}\n", hash(ARCHIVE)),
    );
    let assets = [
        ARCHIVE,
        "codex-package_SHA256SUMS",
        &format!("{ARCHIVE}.sigstore"),
    ]
    .map(|name| json!({"name":name,"digest":format!("sha256:{}",hash(name))}));
    let info = json!({"tag_name":format!("rust-v{version}"),"assets":assets}).to_string();
    for name in ["latest", "release.json"] {
        f.write(&format!("upstream/{name}"), &info);
    }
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
fn codex_preserves_user_hooks_and_manages_only_fixed_signals() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    codex_installer(&fixture, "1.0.0");
    let user = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"keep-me"}]}]}}"#;
    fixture.write("root/.codex/hooks.json", user);
    let policy = "etc/codex/requirements.toml";
    let admin =
        "# site policy\n[[hooks.Stop]]\nhooks = [{ type = 'command', command = 'site-hook' }]\n";
    fixture.write(policy, admin);
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let file = fixture.root().join("root/.codex/hooks.json");
    assert_eq!(fs::read_to_string(&file).unwrap(), user);
    let read = || fs::read_to_string(fixture.root().join(policy)).unwrap();
    let managed = read();
    assert!(managed.contains(admin));
    assert!(!managed.contains("keep-me"));
    assert!(!managed.contains("allow_managed_hooks_only"));
    let doc = managed.parse::<toml_edit::DocumentMut>().unwrap();
    for event in ["SessionStart", "Stop", "SessionEnd"] {
        let index = usize::from(event == "Stop");
        let command = &doc["hooks"][event][index]["hooks"][0];
        assert_eq!(command["type"].as_str(), Some("command"));
        assert_eq!(command["timeout"].as_integer(), Some(2));
        assert_eq!(
            command["command"].as_str(),
            Some("/usr/local/sbin/ai-cli-manager __internal signal --tool codex >/dev/null")
        );
    }
    let status =
        || fixture.json(&["status", "--tool", "codex"])["tools"]["codex"]["hook_health"].clone();
    assert_eq!(status(), "Managed");
    fixture.write(policy, admin);
    assert_eq!(status(), "Missing");
    fixture.write(policy, &managed);
    fixture.write("root/.codex/config.toml", "[features]\nhooks = false\n");
    assert_eq!(status(), "Disabled by policy");
    fixture.json(&["__internal", "uninstall"]);
    assert!(read().contains(admin));
    assert!(!read().contains("ai-cli-manager"));
    assert_eq!(fs::read_to_string(&file).unwrap(), user);
}

#[test]
fn codex_restores_managed_hooks_offline_without_creating_user_hooks() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    codex_installer(&f, "1.0.0");
    let job = f.wait(&f.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let requirements = f.root().join("etc/codex/requirements.toml");
    let expected = fs::read(&requirements).unwrap();
    assert!(!f.root().join("root/.codex/hooks.json").exists());
    fs::remove_file(&requirements).unwrap();
    fs::remove_file(f.root().join("root/.codex-persist-restored")).unwrap();
    fs::rename(f.root().join("root/.codex"), f.root().join("old")).unwrap();
    fs::remove_file(f.root().join("root/.local/bin/codex")).unwrap();
    let job = f.wait(&f.json(&["restore", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(fs::read(&requirements).unwrap(), expected);
    assert!(!f.root().join("root/.codex/hooks.json").exists());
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
fn deferred_automatic_update_rechecks_channel_and_obeys_disable() {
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
        copy_sleep(&program);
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
fn policy_uses_vendor_channels_and_exact_pins() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    settings(&f, true);
    for policy in [
        json!("latest_stable"),
        json!("latest"),
        json!({"pinned":"3.0.0"}),
    ] {
        assert!(change_policy(
            &f,
            json!({"tool":"claude","release_policy":policy})
        ));
        assert_eq!(
            f.json(&["status", "--tool", "claude"])["tools"]["claude"]["configured_version"],
            policy["pinned"]
        );
    }
    assert!(!change_policy(
        &f,
        json!({"tool":"claude","release_policy":"verified_only"})
    ));
    assert!(!change_policy(
        &f,
        json!({"tool":"codex","release_policy":"latest"})
    ));
    assert!(!f.root().join("requests").exists());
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
    fixture.write("intercept",r#"ln -sfn ../share/claude/versions/2.0.0 "$AI_CLI_MANAGER_TEST_ROOT/root/.local/bin/claude""#);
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
    copy_sleep(&helper);
    let mut running = Command::new(helper).arg("60").spawn().unwrap();
    let report = status();
    assert_eq!(report["restart_required"], false, "{report}");
    running.kill().unwrap();
    running.wait().unwrap();
    let daemon = packages.join("app-server-daemon/releases/old");
    fs::create_dir_all(&daemon).unwrap();
    fs::write(daemon.join("codex-package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    std::os::unix::fs::symlink("releases/old", packages.join("app-server-daemon/current")).unwrap();
    copy_sleep(&daemon.join("daemon"));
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
    assert_eq!(report["versions"]["staged_daemon"], "1.1.0");
    assert!(
        packages
            .join("app-server-daemon/current/bin/codex")
            .is_file()
    );
    assert!(daemon.join("daemon").is_file());
    assert_eq!(report["native_update_policy"]["verified_on_server"], false);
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
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    fixture.write("upstream/stable", "PRIVATE_INVALID");
    fixture.write("run/ai-cli-manager/claude-deferred.json", "{}");
    let job = fixture.wait(&fixture.json(&[
        "__internal",
        "tick",
        "--operation",
        "update",
        "--tool",
        "claude",
    ]));
    assert_eq!(job["error_code"], "invalid_release");
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["update_deferred"],
        true
    );
}

#[test]
fn installer_drift_is_rejected_before_execution() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    fixture.write(
        "upstream/claude",
        "#!/bin/bash\ntouch \"$AI_CLI_MANAGER_TEST_ROOT/ran\"\n",
    );
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["error_code"], "integrity_failed", "{job}");
    assert!(!fixture.root().join("ran").exists());
    assert!(
        fixture
            .root()
            .join("root/.local/bin/claude")
            .canonicalize()
            .unwrap()
            .ends_with("1.0.0")
    );
}

#[test]
fn codex_daemon_policy_preserves_other_settings_and_detects_drift() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    codex_installer(&fixture, "1.0.0");
    let path = "root/.codex/app-server-daemon/settings.json";
    let mut document = json!({"remoteControlEnabled":true,"featureOverrides":{"example":false},"shutdownGraceSeconds":0,
        "updater":{"autoUpdateEnabled":true,"updateIntervalMinutes":17,"future":"preserved"}});
    fixture.write(path, &document.to_string());
    fixture.write(
        "etc/codex/requirements.toml",
        "[feature_requirements]\ndaemon_updates = false\n",
    );
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    document["updater"]["autoUpdateEnabled"] = json!(false);
    let read =
        || serde_json::from_slice::<Value>(&fs::read(fixture.root().join(path)).unwrap()).unwrap();
    assert_eq!(read(), document);
    let policy = || {
        fixture.json(&["status", "--tool", "codex"])["tools"]["codex"]["native_update_policy"]
            .clone()
    };
    let requirements = fs::read_to_string(fixture.root().join("etc/codex/requirements.toml"))
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert_eq!(
        requirements["feature_requirements"]["daemon_updates"].as_bool(),
        Some(false)
    );
    assert_eq!(
        requirements["feature_requirements"]["in_app_updates"].as_bool(),
        Some(false)
    );
    assert!(!requirements.contains_key("features"));
    assert_eq!(policy()["configured"], true);
    fixture.write(path, &document.to_string());
    assert_eq!(policy()["configured"], true);
    fixture.write(path, "{}");
    assert_eq!(policy()["configured"], false);
    assert_eq!(policy()["verified_on_server"], false);
}

#[test]
fn malformed_daemon_settings_fail_before_installation() {
    for data in [
        r#"{"updater":null}"#,
        r#"{"updater":{"autoUpdateEnabled":"yes"}}"#,
        r#"{"updater":{"updateIntervalMinutes":0}}"#,
        r#"{"shutdownGraceSeconds":301}"#,
        r#"{"featureOverrides":{"x":1}}"#,
    ] {
        let fixture = common::Fixture::new();
        fixture.mount();
        fixture.manager_programs();
        codex_installer(&fixture, "1.0.0");
        let path = "root/.codex/app-server-daemon/settings.json";
        fixture.write(path, data);
        let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
        assert_eq!(job["error_code"], "invalid_settings", "{job}");
        assert_eq!(fs::read_to_string(fixture.root().join(path)).unwrap(), data);
        assert!(!fixture.root().join("root/.local/bin/codex").exists());
    }
}

#[test]
fn failed_fresh_codex_install_rolls_back_daemon_preferences() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    codex_installer(&fixture, "1.0.0");
    let path = "root/.codex/app-server-daemon/settings.json";
    fixture.write(path, "{ \"remoteControlEnabled\": false }");
    fixture.write(&format!("upstream/{ARCHIVE}"), "invalid");
    let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["error_code"], "integrity_failed", "{job}");
    assert_eq!(
        fs::read_to_string(fixture.root().join(path)).unwrap(),
        "{ \"remoteControlEnabled\": false }"
    );
    assert!(!fixture.root().join("etc/codex/requirements.toml").exists());
}

#[test]
fn daemon_lock_contention_leaves_preferences_and_selection_untouched() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    codex_installer(&fixture, "1.0.0");
    let directory = "root/.codex/app-server-daemon";
    fixture.write(&format!("{directory}/settings.json"), "{}");
    let lock = fs::File::create(fixture.root().join(directory).join("daemon.lock")).unwrap();
    lock.lock().unwrap();
    let init = || fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
    let job = init();
    assert_eq!(job["error_code"], "busy", "{job}");
    assert_eq!(
        fs::read_to_string(fixture.root().join(directory).join("settings.json")).unwrap(),
        "{}"
    );
    assert!(!fixture.root().join("root/.local/bin/codex").exists());
    drop(lock);
    assert_eq!(init()["installation"], "succeeded");
}

#[test]
fn installer_failure_preserves_concurrent_daemon_edits() {
    for conflict in [false, true] {
        let fixture = common::Fixture::new();
        fixture.mount();
        fixture.manager_programs();
        codex_installer(&fixture, "1.0.0");
        let path = "root/.codex/app-server-daemon/settings.json";
        fixture.write(path, "{}");
        let edit = if conflict {
            r#"echo '{"remoteControlEnabled":true}' > "$AI_CLI_MANAGER_TEST_ROOT/root/.codex/app-server-daemon/settings.json""#
        } else {
            ""
        };
        fixture.write("intercept", &format!("{edit}\nexit 23\n"));

        let job = fixture.wait(&fixture.json(&["__internal", "initialize", "--tool", "codex"]));
        assert_eq!(
            job["error_code"],
            if conflict {
                "rollback_failed"
            } else {
                "command_failed"
            },
            "{job}"
        );
        assert_eq!(
            fs::read_to_string(fixture.root().join(path))
                .unwrap()
                .trim(),
            if conflict {
                r#"{"remoteControlEnabled":true}"#
            } else {
                "{}"
            }
        );
        assert!(!fixture.root().join("etc/codex/requirements.toml").exists());
    }
}

#[test]
fn failed_policy_receipt_restores_previous_launcher_and_settings() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    settings(&fixture, true);
    installer(&fixture, "1.1.0");
    let config = fixture.root().join("root/.claude/settings.json");
    let before = fs::read(&config).unwrap();
    fs::create_dir_all(
        fixture
            .root()
            .join("root/.ai-cli-manager/policy-claude.json"),
    )
    .unwrap();
    let job = fixture.wait(&fixture.json(&["update", "--tool", "claude"]));
    assert_eq!(job["state"], "failed", "{job}");
    let journal: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root()
                .join("mnt/user/appdata/claude-code/updates.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(journal["owned"], json!([["1.1.0", false]]));
    assert_eq!(journal["pending"], json!([]));
    assert_eq!(job["error_code"], "io_failure", "{job}");
    assert!(
        fixture
            .root()
            .join("root/.local/share/claude/versions/1.1.0")
            .is_file()
    );
    assert!(
        fixture
            .root()
            .join("root/.local/bin/claude")
            .canonicalize()
            .unwrap()
            .ends_with("1.0.0")
    );
    assert_eq!(fs::read(config).unwrap(), before);
}

#[test]
fn ambiguous_assets_and_invalid_digest_fail_before_download() {
    for digest in ["a".repeat(64), "short".to_owned(), "G".repeat(64)] {
        let f = common::Fixture::new();
        f.mount();
        f.manager_programs();
        codex_installer(&f, "1.0.0");
        let entry = json!({"name":"codex-package_SHA256SUMS","digest":format!("sha256:{digest}")});
        let assets = if digest.starts_with('a') {
            vec![entry.clone(), entry]
        } else {
            vec![entry]
        };
        f.write(
            "upstream/release.json",
            &json!({"tag_name":"rust-v1.0.0","assets":assets}).to_string(),
        );
        let job = f.wait(&f.json(&["__internal", "initialize", "--tool", "codex"]));
        assert_eq!(job["error_code"], "invalid_release", "{job}");
        assert_eq!(
            fs::read_to_string(f.root().join("requests")).unwrap(),
            "latest\nrelease.json\n"
        );
    }
}

#[test]
fn legacy_automatic_updates_wait_for_review_and_keep_saving() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("2.1.332");
    installer(&f, "1.1.0");
    let status = f.json(&["status", "--tool", "all"]);
    let tool = &status["tools"]["claude"];
    assert_eq!(tool["upstream_review_required"], true);
    assert_eq!(tool["versions"]["installed"], "2.1.332");
    assert_eq!(tool["vendor_approved"], true);
    assert_eq!(status["tools"]["codex"]["approved_versions"], json!([]));
    assert_eq!(
        f.wait(&f.json(&["update", "--tool", "claude"]))["error_code"],
        "review_required"
    );
    assert_eq!(
        f.wait(&f.json(&[
            "__internal",
            "tick",
            "--operation",
            "update",
            "--tool",
            "claude"
        ]))["result"]["details"]["skipped"],
        "review_required"
    );
    assert_eq!(
        f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    assert!(!f.root().join("requests").exists());
    assert!(change_policy(
        &f,
        json!({"tool":"claude","upstream_enabled":true})
    ));
    f.write("upstream/stable", "PRIVATE_INVALID");
    assert_eq!(
        f.wait(&f.json(&["update", "--tool", "claude"]))["error_code"],
        "invalid_release"
    );
    let status = f.json(&["status", "--tool", "claude"]);
    assert_eq!(
        status["tools"]["claude"]["versions"]["installed"],
        "2.1.332"
    );
    assert!(!status.to_string().contains("PRIVATE_INVALID"));
}

#[test]
fn signature_failures_stop_before_activation_and_extraction() {
    for tool in ["claude", "codex"] {
        let f = common::Fixture::new();
        f.mount();
        f.manager_programs();
        if tool == "claude" {
            installer(&f, "1.1.0");
            fs::copy(
                "tests/fixtures/upstream/1.2.0.sig",
                f.root().join("upstream/manifest.json.sig"),
            )
            .unwrap();
        } else {
            codex_installer(&f, "1.1.0");
            f.executable("bin/cosign", "#!/bin/sh\nexit 1\n");
            f.executable(
                "bin/tar",
                "#!/bin/sh\ntouch \"$AI_CLI_MANAGER_TEST_ROOT/extracted\"\nexit 1\n",
            );
        }
        let job = f.wait(&f.json(&["__internal", "initialize", "--tool", tool]));
        assert_eq!(
            job["error_code"],
            if tool == "claude" {
                "integrity_failed"
            } else {
                "signature_unverified"
            },
            "{job}"
        );
        assert!(!f.root().join("extracted").exists());
        assert!(!f.root().join("root/.local/bin").join(tool).is_symlink());
    }
}

#[test]
fn reserves_prevent_downloads_without_blocking_saves() {
    for (key, error) in [
        ("ram_reserve_mib", "insufficient_memory"),
        ("storage_reserve_mib", "insufficient_capacity"),
    ] {
        let f = common::Fixture::new();
        f.mount();
        f.manager_programs();
        f.claude("1.0.0");
        settings(&f, true);
        installer(&f, "1.1.0");
        assert!(change_policy(&f, json!({"tool":"claude",(key):u32::MAX})));
        assert_eq!(
            f.wait(&f.json(&["update", "--tool", "claude"]))["error_code"],
            error
        );
        assert_eq!(
            fs::read_to_string(f.root().join("requests")).unwrap(),
            "stable\n"
        );
        assert_eq!(
            f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
            "succeeded"
        );
    }
}

#[test]
fn rollback_is_offline_preserves_new_state_and_blocks_reinstallation() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    settings(&f, true);
    for v in ["1.1.0", "1.2.0"] {
        installer(&f, v);
        assert_eq!(
            f.wait(&f.json(&["update", "--tool", "claude"]))["state"],
            "succeeded"
        );
    }
    let status = || f.json(&["status", "--tool", "claude"])["tools"]["claude"].clone();
    assert_eq!(status()["updates"]["previous"], json!(["1.1.0", "1.0.0"]));
    f.write("root/.claude/history.jsonl", "new session\n");
    let save = || {
        assert_eq!(
            f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
            "succeeded"
        )
    };
    for _ in 0..3 {
        save();
    }
    let count = || {
        fs::read_dir(f.root().join("mnt/user/appdata/claude-code/generations"))
            .unwrap()
            .count()
    };
    assert_eq!(count(), 4);
    f.executable("bin/curl", "#!/bin/sh\nexit 99\n");
    let action = |name: &str, v: &str| {
        f.wait(&f.json(&[
            "__internal",
            name,
            "--tool",
            "claude",
            "--version",
            v,
            "--confirm",
        ]))
    };
    let job = action("rollback", "1.0.0");
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(status()["versions"]["installed"], "1.0.0");
    assert_eq!(
        fs::read_to_string(f.root().join("root/.claude/history.jsonl")).unwrap(),
        "new session\n"
    );
    assert_eq!(
        action("accept-version", "1.2.0")["error_code"],
        "update_changed"
    );
    assert_eq!(action("accept-version", "1.0.0")["state"], "succeeded");
    save();
    assert_eq!(count(), 2);
    installer(&f, "1.2.0");
    let job = f.wait(&f.json(&[
        "__internal",
        "tick",
        "--tool",
        "claude",
        "--operation",
        "update",
    ]));
    assert_eq!(
        job["result"]["details"]["skipped"], "failed_release",
        "{job}"
    );
    assert_eq!(
        f.wait(&f.json(&["update", "--tool", "claude"]))["installation"],
        "succeeded"
    );
}

#[test]
fn pending_updates_bound_storage_and_retire_only_managed_releases() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    codex_installer(&f, "1.0.0");
    assert_eq!(
        f.wait(&f.json(&["__internal", "initialize", "--tool", "codex"]))["state"],
        "succeeded"
    );
    let releases = f.root().join("root/.codex/packages/standalone/releases");
    f.write(
        "root/.codex/packages/standalone/releases/unmanaged/note",
        "keep",
    );
    let update = |v: &str| {
        codex_installer(&f, v);
        f.wait(&f.json(&["update", "--tool", "codex"]))
    };
    for v in ["1.1.0", "1.2.0"] {
        assert_eq!(update(v)["state"], "succeeded");
    }
    assert_eq!(update("1.3.0")["error_code"], "acceptance_required");
    assert_eq!(
        f.wait(&f.json(&[
            "__internal",
            "accept-version",
            "--tool",
            "codex",
            "--version",
            "1.2.0",
            "--confirm"
        ]))["state"],
        "succeeded"
    );
    let job = update("1.3.0");
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!releases.join("1.0.0-x86_64-unknown-linux-musl").exists());
    for v in ["1.1.0", "1.2.0", "1.3.0"] {
        assert!(
            releases
                .join(format!("{v}-x86_64-unknown-linux-musl/bin/codex"))
                .exists()
        )
    }
    assert!(releases.join("unmanaged/note").is_file());
}

#[test]
fn repeat_alerts_obey_cooldown_and_severity() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    f.executable(
        "bin/notify",
        "#!/bin/sh\necho \"$@\" >> \"$AI_CLI_MANAGER_TEST_ROOT/messages\"\n",
    );
    let save = || f.wait(&f.json(&["backup", "--tool", "claude"]));
    assert_eq!(save()["state"], "succeeded");
    let mut prefs = json!({"diagnostics":{"saves":true,"updates":true,"initialization":true,"recovery":true,"persistent":false,"size_kib":16,"files":2,"minimum_severity":"alert","cooldown_minutes":1,"session_summaries":true}});
    assert!(change_policy(&f, prefs.clone()));
    prefs["diagnostics"]["cooldown_minutes"] = json!(1441);
    assert!(!change_policy(&f, prefs));
    f.executable("bin/rsync", "#!/bin/sh\nexit 23\n");
    let messages = || fs::read_to_string(f.root().join("messages")).unwrap();
    for _ in 0..2 {
        assert_eq!(save()["state"], "failed");
    }
    assert_eq!(messages().lines().count(), 1);
    let path = f
        .root()
        .join("run/ai-cli-manager/notification-claude-save.json");
    let mut marker: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    marker["time"] = json!(1);
    fs::write(path, marker.to_string()).unwrap();
    assert_eq!(save()["state"], "failed");
    assert_eq!(messages().lines().count(), 2);
    f.executable("bin/rsync", "#!/bin/sh\nexec /usr/bin/rsync \"$@\"\n");
    assert_eq!(save()["state"], "succeeded");
    assert!(!messages().contains("recovered"));
}

#[test]
fn fresh_setup_retries_without_adopting_after_save_or_cron_failure() {
    for failure in ["save", "cron", "cron_reboot"] {
        let f = common::Fixture::new();
        f.mount();
        f.manager_programs();
        installer(&f, "1.1.0");
        let settings = "boot/config/plugins/ai-cli-manager/settings.json";
        f.write(settings,r#"{"backup_interval_minutes":15,"claude":{"enabled":false,"initialized":false,"automatic_updates":true},"codex":{"enabled":false,"initialized":false,"automatic_updates":true}}"#);
        if failure == "save" {
            f.executable("bin/rsync", "#!/bin/sh\nexit 28\n");
        } else {
            f.executable("bin/update_cron", "#!/bin/sh\nmkdir \"$AI_CLI_MANAGER_TEST_ROOT/failed-once\" 2>/dev/null && exit 1\nexit 0\n");
        }
        let init = || f.wait(&f.json(&["__internal", "initialize", "--tool", "claude"]));
        let first = init();
        assert_eq!(first["state"], "failed", "{first}");
        assert_eq!(first["installation"], "succeeded", "{first}");
        assert_eq!(
            first["persistence"],
            if failure == "save" {
                "failed"
            } else {
                "succeeded"
            },
            "{first}"
        );
        assert!(f.root().join("root/.local/bin/claude").exists());
        assert!(!f.root().join("root/.claude-persist-restored").exists());
        let receipt = f
            .root()
            .join("mnt/user/appdata/claude-code/fresh-install.json");
        assert!(receipt.is_file());
        if failure == "save" {
            let launcher = f.root().join("root/.local/bin/claude");
            let original = fs::read_link(&launcher).unwrap();
            let replacement = f.root().join("root/.local/share/claude/versions/1.2.0");
            fs::copy(&launcher, &replacement).unwrap();
            fs::remove_file(&launcher).unwrap();
            std::os::unix::fs::symlink(&replacement, &launcher).unwrap();
            assert_eq!(init()["error_code"], "selection_changed");
            assert_eq!(fs::read_link(&launcher).unwrap(), replacement);
            fs::remove_file(&launcher).unwrap();
            std::os::unix::fs::symlink(original, launcher).unwrap();
        }
        if failure == "cron_reboot" {
            fs::rename(f.root().join("root"), f.root().join("prior-ram")).unwrap();
            fs::create_dir(f.root().join("root")).unwrap();
            fs::rename(f.root().join("run"), f.root().join("prior-run")).unwrap();
            fs::rename(f.root().join("usr/local/bin"), f.root().join("prior-bin")).unwrap();
        }
        f.manager_programs();
        f.executable("bin/curl", "#!/bin/sh\nexit 1\n");
        let retry = init();
        assert_eq!(retry["state"], "succeeded", "{retry}");
        assert_eq!(retry["installation"], "not_attempted");
        assert_eq!(retry["persistence"], "succeeded");
        assert!(f.root().join("root/.claude-persist-restored").is_file());
        assert!(!receipt.exists());
        let saved: Value =
            serde_json::from_slice(&fs::read(f.root().join(settings)).unwrap()).unwrap();
        assert_eq!(saved["claude"]["upstream_enabled"], true);
        assert!(
            fs::read_to_string(
                f.root()
                    .join("boot/config/plugins/ai-cli-manager/schedule.cron")
            )
            .unwrap()
            .contains("--operation update --tool claude")
        );
    }
}

#[test]
fn manual_codex_maintenance_respects_disabled_management() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    codex_installer(&f, "1.0.0");
    let job = f.wait(&f.json(&["__internal", "initialize", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(change_policy(&f, json!({"tool":"codex","enabled":false})));
    codex_installer(&f, "1.1.0");
    let job = f.wait(&f.json(&["update", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let policy = f.root().join("etc/codex/requirements.toml");
    assert!(
        !fs::read_to_string(&policy)
            .unwrap()
            .contains("ai-cli-manager")
    );
    assert_eq!(
        f.json(&["status", "--tool", "codex"])["tools"]["codex"]["hook_health"],
        "Disabled"
    );
    fs::remove_file(f.root().join("root/.codex-persist-restored")).unwrap();
    fs::rename(f.root().join("root/.codex"), f.root().join("old")).unwrap();
    fs::remove_file(f.root().join("root/.local/bin/codex")).unwrap();
    let job = f.wait(&f.json(&["restore", "--tool", "codex"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(
        !fs::read_to_string(&policy)
            .unwrap()
            .contains("ai-cli-manager")
    );
}
