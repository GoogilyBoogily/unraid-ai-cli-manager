#![cfg(feature = "test-support")]
mod common;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    thread,
    time::{Duration, Instant},
};

fn prepared() -> common::Fixture {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.write("root/.claude/settings.json", "{\"answer\":42}");
    fixture.write("root/.claude.json", "{\"secret\":\"fixture-only-secret\"}");
    fixture.write("root/.claude-persist-restored", "restored");
    fixture.executable(
        "root/.local/share/claude/versions/1.0.0",
        "#!/bin/sh\necho '1.0.0 (Claude Code)'\n",
    );
    fs::create_dir_all(fixture.root().join("root/.local/bin")).expect("launcher directory");
    symlink(
        "../share/claude/versions/1.0.0",
        fixture.root().join("root/.local/bin/claude"),
    )
    .expect("launcher");
    fixture.executable("bin/rsync", "#!/bin/sh\nexec /usr/bin/rsync \"$@\"\n");
    fixture
}

fn backup(fixture: &common::Fixture) -> serde_json::Value {
    let receipt = fixture.json(&["backup", "--tool", "claude", "--json"]);
    let identifier = receipt["jobs"][0]["receipt"]["job_identifier"]
        .as_str()
        .expect("job identifier");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let job = fixture.json(&["__internal", "job", "--identifier", identifier]);
        if job["state"] == "succeeded" || job["state"] == "failed" {
            return job;
        }
        assert!(Instant::now() < deadline, "backup did not finish");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn publishes_private_immutable_generations_and_retains_two() {
    let fixture = prepared();
    for answer in [1, 2, 3] {
        fixture.write(
            "root/.claude/settings.json",
            &format!("{{\"answer\":{answer}}}"),
        );
        let job = backup(&fixture);
        assert_eq!(job["state"], "succeeded", "{job}");
    }
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    assert_eq!(
        fs::read_dir(root.join("generations"))
            .expect("generations")
            .count(),
        2
    );
    let selected = root.join(fs::read_link(root.join("current")).expect("selector"));
    assert_eq!(
        fs::read_to_string(selected.join("root/.claude/settings.json")).expect("settings"),
        "{\"answer\":3}"
    );
    assert_eq!(
        fs::metadata(selected.join("root/.claude.json"))
            .expect("credential mode")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn failed_transfer_preserves_previous_selection_and_success_time() {
    let fixture = prepared();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let before = fs::read_link(root.join("current")).expect("selector");
    let receipt = fs::read(root.join("last-success.json")).expect("success receipt");
    fixture.executable("bin/rsync", "#!/bin/sh\nexit 23\n");
    assert_eq!(backup(&fixture)["state"], "failed");
    assert_eq!(
        fs::read_link(root.join("current")).expect("selector"),
        before
    );
    assert_eq!(
        fs::read(root.join("last-success.json")).expect("success receipt"),
        receipt
    );
}

#[test]
fn missing_mount_or_restore_marker_cannot_publish() {
    let fixture = prepared();
    fs::rename(
        fixture.root().join(".storage-mounted"),
        fixture.root().join(".storage-hidden"),
    )
    .expect("simulate unmount");
    assert_eq!(backup(&fixture)["state"], "failed");
    assert!(!fixture.root().join("mnt/user/appdata/claude-code").exists());
}

#[test]
fn insufficient_capacity_keeps_the_only_good_generation() {
    let fixture = common::Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    assert_eq!(
        fixture.wait(&fixture.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    let current = fixture.root().join("mnt/user/appdata/claude-code/current");
    let before = std::fs::read_link(&current).unwrap();
    let sparse =
        std::fs::File::create(fixture.root().join("root/.claude/huge-fixture-file")).unwrap();
    let capacity = rustix::fs::statvfs(fixture.root()).unwrap();
    sparse
        .set_len(capacity.f_bavail * capacity.f_frsize + 128 * 1024 * 1024)
        .unwrap();
    let job = fixture.wait(&fixture.json(&["backup", "--tool", "claude"]));
    assert_eq!(job["error_code"], "insufficient_capacity", "{job}");
    assert_eq!(std::fs::read_link(current).unwrap(), before);
}

#[test]
fn partial_transfer_or_disk_full_cannot_publish_or_advance_success() {
    for error in [23, 28] {
        let fixture = prepared();
        assert_eq!(backup(&fixture)["state"], "succeeded");
        let root = fixture.root().join("mnt/user/appdata/claude-code");
        let current = fs::read_link(root.join("current")).unwrap();
        let receipt = fs::read(root.join("last-success.json")).unwrap();
        fixture.executable("bin/rsync",&format!("#!/bin/sh\nfor destination; do :; done\nprintf partial > \"$destination/partial\"\nexit {error}\n"));
        assert_eq!(backup(&fixture)["state"], "failed");
        assert_eq!(fs::read_link(root.join("current")).unwrap(), current);
        assert_eq!(fs::read(root.join("last-success.json")).unwrap(), receipt);
    }
}

#[test]
fn claude_state_saves_survive_package_loss_but_reject_invalid_configuration() {
    let fixture = prepared();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    fs::rename(
        fixture.root().join("root/.local/share/claude/versions"),
        fixture.root().join("held-versions"),
    )
    .unwrap();
    fixture.write("root/.claude/history.jsonl", "latest");
    assert_eq!(backup(&fixture)["state"], "succeeded");
    assert_eq!(
        fs::read_to_string(root.join("current/root/.claude/history.jsonl")).unwrap(),
        "latest"
    );
    let selected = fs::read_link(root.join("current")).unwrap();
    fixture.write("root/.claude/settings.json", "{");
    assert_eq!(backup(&fixture)["state"], "failed");
    assert_eq!(fs::read_link(root.join("current")).unwrap(), selected);
}

#[test]
fn old_combined_generation_can_seed_a_separate_package_cache() {
    let fixture = prepared();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let generation = root.join("current");
    let manifest_path = generation.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let cache = root
        .join("packages")
        .join(manifest["package_identifier"].as_str().unwrap());
    fs::rename(cache.join(".local"), generation.join("root/.local")).unwrap();
    manifest["format_version"] = 1.into();
    manifest
        .as_object_mut()
        .unwrap()
        .remove("package_identifier");
    manifest
        .as_object_mut()
        .unwrap()
        .remove("live_package_error");
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::rename(
        fixture.root().join("root/.local"),
        fixture.root().join("held-local"),
    )
    .unwrap();
    let saved = backup(&fixture);
    assert_eq!(saved["state"], "succeeded", "{saved}");
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(
        status["tools"]["claude"]["last_backup_package_error"],
        "io_failure"
    );
    assert_eq!(status["tools"]["claude"]["versions"]["cached"], "1.0.0");
    assert!(!generation.join("root/.local").exists());
}

#[test]
fn package_reference_must_stay_inside_managed_cache() {
    let fixture = prepared();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let current = fixture.root().join("mnt/user/appdata/claude-code/current");
    let selected = fs::read_link(&current).unwrap();
    let manifest_path = current.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["package_identifier"] = "../other".into();
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert_eq!(backup(&fixture)["error_code"], "invalid_generation");
    assert_eq!(fs::read_link(current).unwrap(), selected);
}

#[test]
fn failed_external_upgrade_or_mid_save_launcher_loss_keeps_valid_state() {
    for during_transfer in [false, true] {
        let fixture = prepared();
        assert_eq!(backup(&fixture)["state"], "succeeded");
        let store = fixture.root().join("mnt/user/appdata/claude-code");
        fixture.write("root/.claude/history.jsonl", "latest");
        if during_transfer {
            fixture.executable(
                "bin/rsync",
                r#"#!/bin/sh
launcher="$AI_CLI_MANAGER_TEST_ROOT/root/.local/bin/claude"
if test -L "$launcher"; then mv "$launcher" "$launcher.held"; fi
exec /usr/bin/rsync "$@"
"#,
            );
        } else {
            fixture.executable(
                "root/.local/share/claude/versions/2.0.0",
                "#!/bin/sh\nexit 1\n",
            );
            let launcher = fixture.root().join("root/.local/bin/claude");
            fs::rename(&launcher, launcher.with_extension("held")).unwrap();
            symlink("../share/claude/versions/2.0.0", launcher).unwrap();
        }
        let result = backup(&fixture);
        assert_eq!(result["state"], "succeeded", "{result}");
        let status = fixture.json(&["status", "--tool", "claude"]);
        assert_eq!(status["tools"]["claude"]["versions"]["cached"], "1.0.0");
        assert!(status["tools"]["claude"]["last_backup_package_error"].is_string());
        assert_eq!(
            fs::read_to_string(store.join("current/root/.claude/history.jsonl")).unwrap(),
            "latest"
        );
    }
}

#[test]
fn incremental_save_reuses_only_unchanged_files_even_with_matching_timestamps() {
    use std::os::unix::fs::MetadataExt;
    let fixture = prepared();
    fixture.write("root/.claude/history.jsonl", "stable");
    let live = fixture.root().join("root/.claude/settings.json");
    let modified = live.metadata().unwrap().modified().unwrap();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let first = root.join("current/root/.claude").canonicalize().unwrap();
    fixture.write("root/.claude/settings.json", r#"{"answer":43}"#);
    fs::File::open(&live)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let current = root.join("current/root/.claude");
    assert_eq!(
        first.join("history.jsonl").metadata().unwrap().ino(),
        current.join("history.jsonl").metadata().unwrap().ino()
    );
    assert_eq!(
        fs::read_to_string(first.join("settings.json")).unwrap(),
        r#"{"answer":42}"#
    );
    assert_eq!(
        fs::read_to_string(current.join("settings.json")).unwrap(),
        r#"{"answer":43}"#
    );
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(status["tools"]["claude"]["persistence_method"], "hardlink");
}

fn simulate_cold_boot(fixture: &common::Fixture) {
    fs::rename(fixture.root().join("root"), fixture.root().join("old-root")).unwrap();
    fs::create_dir(fixture.root().join("root")).unwrap();
}

#[test]
fn damaged_manifest_recovers_previous_without_resurrecting_credentials() {
    let fixture = prepared();
    fixture.write("root/.claude/.credentials.json", r#"{"token":"fixture"}"#);
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let store = fixture.root().join("mnt/user/appdata/claude-code");
    let first = fs::read_link(store.join("current")).unwrap();
    fs::rename(
        fixture.root().join("root/.claude/.credentials.json"),
        fixture.root().join("held-credential"),
    )
    .unwrap();
    fixture.write("root/.claude/settings.json", "{}");
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let damaged = store.join(fs::read_link(store.join("current")).unwrap());
    fs::write(damaged.join("manifest.json"), "{").unwrap();
    simulate_cold_boot(&fixture);
    let result = fixture.wait(&fixture.json(&["restore", "--tool", "claude"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    assert_eq!(fs::read_link(store.join("current")).unwrap(), first);
    assert!(
        !fixture
            .root()
            .join("root/.claude/.credentials.json")
            .exists()
    );
    assert!(fixture.root().join("root/.claude/settings.json").is_file());
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["recovery_warning"],
        true
    );
    assert_eq!(backup(&fixture)["state"], "succeeded");
    assert!(damaged.join("manifest.json").is_file());
}

#[test]
fn lost_selector_recovers_only_confirmed_unchanged_credentials() {
    for changed in [false, true] {
        let fixture = prepared();
        let credential = "root/.claude/.credentials.json";
        fixture.write(credential, r#"{"account":"old"}"#);
        assert_eq!(backup(&fixture)["state"], "succeeded");
        if changed {
            fixture.write(credential, r#"{"account":"new"}"#);
        }
        assert_eq!(backup(&fixture)["state"], "succeeded");
        let root = fixture.root().join("mnt/user/appdata/claude-code");
        fs::rename(root.join("current"), root.join("lost-selector")).unwrap();
        simulate_cold_boot(&fixture);
        let result = fixture.wait(&fixture.json(&["restore", "--tool", "claude"]));
        assert_eq!(result["state"], "succeeded", "{result}");
        assert_eq!(fixture.root().join(credential).is_file(), !changed);
        let record = fs::read_to_string(root.join("authentication.json")).unwrap();
        assert!(!record.contains("account"));
    }
}

#[test]
fn two_invalid_generations_never_initialize_empty_state() {
    let fixture = prepared();
    for _ in 0..2 {
        assert_eq!(backup(&fixture)["state"], "succeeded");
    }
    for selector in ["current", "previous"] {
        fixture.write(
            &format!("mnt/user/appdata/claude-code/{selector}/manifest.json"),
            "{",
        );
    }
    simulate_cold_boot(&fixture);
    let result = fixture.wait(&fixture.json(&["restore", "--tool", "claude"]));
    assert_eq!(result["state"], "failed");
    assert!(
        !fixture
            .root()
            .join("root/.claude-persist-restored")
            .exists()
    );
    assert!(!fixture.root().join("root/.claude").exists());
}

#[test]
fn missing_current_with_existing_recovery_point_is_not_a_first_save() {
    let fixture = prepared();
    for _ in 0..2 {
        assert_eq!(backup(&fixture)["state"], "succeeded");
    }
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let previous = root.join("previous").canonicalize().unwrap();
    fs::rename(root.join("current"), root.join("lost-selector")).unwrap();
    let result = backup(&fixture);
    assert_eq!(result["state"], "failed", "{result}");
    assert!(previous.join("manifest.json").is_file());
}

#[test]
fn wrong_cached_version_falls_back_before_touching_live_state() {
    let fixture = prepared();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let store = fixture.root().join("mnt/user/appdata/claude-code");
    let first = fs::read_link(store.join("current")).unwrap();
    fixture.executable(
        "root/.local/share/claude/versions/2.0.0",
        "#!/bin/sh\necho 2.0.0\n",
    );
    let launcher = fixture.root().join("root/.local/bin/claude");
    fs::rename(&launcher, launcher.with_extension("old")).unwrap();
    symlink("../share/claude/versions/2.0.0", &launcher).unwrap();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(store.join("current/manifest.json")).unwrap()).unwrap();
    fs::write(
        store
            .join("packages")
            .join(manifest["package_identifier"].as_str().unwrap())
            .join(".local/share/claude/versions/2.0.0"),
        "#!/bin/sh\necho 9.9.9\n",
    )
    .unwrap();
    simulate_cold_boot(&fixture);
    let job = fixture.wait(&fixture.json(&["restore", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(fs::read_link(store.join("current")).unwrap(), first);
    assert!(launcher.canonicalize().unwrap().ends_with("1.0.0"));
}

#[test]
fn failed_authentication_publication_preserves_both_selectors() {
    let fixture = prepared();
    for _ in 0..2 {
        assert_eq!(backup(&fixture)["state"], "succeeded");
    }
    let store = fixture.root().join("mnt/user/appdata/claude-code");
    let selectors = || ["current", "previous"].map(|name| fs::read_link(store.join(name)).unwrap());
    let before = selectors();
    fs::rename(store.join("authentication.json"), store.join("held-auth")).unwrap();
    fs::create_dir(store.join("authentication.json")).unwrap();
    assert_eq!(backup(&fixture)["state"], "failed");
    assert_eq!(selectors(), before);
}

#[test]
fn interrupted_selector_publication_repairs_previous_on_cold_boot() {
    let fixture = prepared();
    let store = fixture.root().join("mnt/user/appdata/claude-code");
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let previous = fs::read_link(store.join("current")).unwrap();
    assert_eq!(backup(&fixture)["state"], "succeeded");
    let current = fs::read_link(store.join("current")).unwrap();
    fs::rename(store.join("previous"), store.join("held")).unwrap();
    fs::write(
        store.join("publication.json"),
        serde_json::json!({
            "current":current.file_name().unwrap().to_str().unwrap(),
            "previous":previous.file_name().unwrap().to_str().unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    simulate_cold_boot(&fixture);
    let result = fixture.wait(&fixture.json(&["restore", "--tool", "claude"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    assert_eq!(fs::read_link(store.join("previous")).unwrap(), previous);
    assert_eq!(fs::read_link(store.join("current")).unwrap(), current);
    assert!(!store.join("publication.json").exists());
}

#[test]
fn sealed_credentials_require_original_key_and_survive_failed_save() {
    let f = prepared();
    let config = f
        .root()
        .join("boot/config/plugins/ai-cli-manager/settings.json");
    let mut settings: serde_json::Value =
        serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    settings["claude"]["encrypt_credentials"] = true.into();
    fs::write(config, settings.to_string()).unwrap();
    let key = "run/ai-cli-manager/credentials.key";
    let auth = "root/.claude/.credentials.json";
    let data = r#"{"token":"private-fixture"}"#;
    f.write(auth, data);
    f.write(key, &"a".repeat(32));
    fs::set_permissions(f.root().join(key), fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(backup(&f)["error_code"], "credential_key_unavailable");
    fs::set_permissions(f.root().join(key), fs::Permissions::from_mode(0o600)).unwrap();
    for _ in 0..2 {
        let job = backup(&f);
        assert_eq!(job["state"], "succeeded", "{job}");
    }
    let root = f.root().join("mnt/user/appdata/claude-code");
    assert!(!root.join("current").join(auth).exists());
    assert!(root.join("current/credential.aes").is_file());
    let receipt = fs::read(root.join("authentication.json")).unwrap();
    f.executable("bin/rsync", "#!/bin/sh\nexit 23\n");
    assert_eq!(backup(&f)["state"], "failed");
    assert_eq!(fs::read(root.join("authentication.json")).unwrap(), receipt);
    f.executable("bin/rsync", "#!/bin/sh\nexec /usr/bin/rsync \"$@\"\n");
    simulate_cold_boot(&f);
    let restore = || f.wait(&f.json(&["restore", "--tool", "claude"]));
    f.write(key, &"b".repeat(32));
    assert_eq!(restore()["error_code"], "credential_unavailable");
    assert!(!f.root().join("root/.claude-persist-restored").exists());
    f.write(key, &"a".repeat(32));
    let job = restore();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(fs::read_to_string(f.root().join(auth)).unwrap(), data);
}

#[test]
fn disabling_encryption_after_key_loss_replaces_only_from_live_state() {
    let f = prepared();
    let config = f
        .root()
        .join("boot/config/plugins/ai-cli-manager/settings.json");
    let mut settings: serde_json::Value =
        serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    settings["claude"]["encrypt_credentials"] = true.into();
    fs::write(&config, settings.to_string()).unwrap();
    let key = "run/ai-cli-manager/credentials.key";
    let auth = "root/.claude/.credentials.json";
    f.write(auth, r#"{"account":"first"}"#);
    f.write(key, &"a".repeat(32));
    fs::set_permissions(f.root().join(key), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(backup(&f)["state"], "succeeded");
    fs::rename(f.root().join(key), f.root().join("held-key")).unwrap();
    f.write(auth, r#"{"account":"second"}"#);
    assert_eq!(backup(&f)["error_code"], "credential_key_unavailable");
    settings["claude"]["encrypt_credentials"] = false.into();
    fs::write(config, settings.to_string()).unwrap();
    let job = backup(&f);
    assert_eq!(job["state"], "succeeded", "{job}");
    let store = f.root().join("mnt/user/appdata/claude-code");
    let receipt: serde_json::Value =
        serde_json::from_slice(&fs::read(store.join("authentication.json")).unwrap()).unwrap();
    assert_eq!(
        receipt["valid_for"],
        serde_json::json!([fs::read_link(store.join("current"))
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()])
    );
    fs::rename(store.join("current"), store.join("lost-selector")).unwrap();
    simulate_cold_boot(&f);
    let job = f.wait(&f.json(&["restore", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!f.root().join(auth).exists());
}

const CHAT: &str = "root/.claude/projects/example/chat.jsonl";
const RECEIPT: &str = "run/ai-cli-manager/restore-claude.json";
fn restored_job(f: &common::Fixture) -> serde_json::Value {
    f.wait(&f.json(&["restore", "--tool", "claude"]))
}
fn saved_conversation() -> common::Fixture {
    let f = prepared();
    f.write(CHAT, "saved");
    f.write("root/.claude/history.jsonl", "one\ntwo\n");
    assert_eq!(backup(&f)["state"], "succeeded");
    simulate_cold_boot(&f);
    f
}
#[test]
fn completed_restore_cannot_authorize_another_copy_after_marker_loss() {
    let f = saved_conversation();
    assert_eq!(restored_job(&f)["state"], "succeeded");
    fs::remove_file(f.root().join("root/.claude-persist-restored")).unwrap();
    f.write(CHAT, "newer");
    assert_eq!(restored_job(&f)["error_code"], "needs_attention");
    assert_eq!(fs::read_to_string(f.root().join(CHAT)).unwrap(), "newer");
    assert!(!f.root().join(RECEIPT).exists());
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(
            f.root()
                .join("mnt/user/appdata/claude-code/current/manifest.json"),
        )
        .unwrap(),
    )
    .unwrap();
    f.write(
        RECEIPT,
        &serde_json::json!({"generation_identifier":manifest["generation_identifier"]}).to_string(),
    );
    f.write(CHAT, "saved");
    assert_eq!(restored_job(&f)["error_code"], "needs_attention");
}

fn interrupted_copy() -> common::Fixture {
    let f = saved_conversation();
    f.executable(
        "bin/rsync",
        r#"#!/bin/sh
for destination; do :; done
/usr/bin/rsync "$@" || exit 1
case "$destination" in */root/.claude/) exit 23;; esac
"#,
    );
    assert_eq!(restored_job(&f)["error_code"], "command_failed");
    assert!(f.root().join(RECEIPT).is_file());
    assert!(f.root().join(CHAT).is_file());
    f.executable("bin/rsync", "#!/bin/sh\nexec /usr/bin/rsync \"$@\"\n");
    f
}

#[test]
fn interrupted_restore_preserves_changed_conversation() {
    let f = interrupted_copy();
    f.write(CHAT, "newer");
    assert_eq!(restored_job(&f)["error_code"], "needs_attention");
    assert_eq!(fs::read_to_string(f.root().join(CHAT)).unwrap(), "newer");
    assert!(!f.root().join("root/.claude-persist-restored").exists());
}

#[test]
fn interrupted_restore_retries_partial_copy_and_merges_settings_and_history() {
    let f = interrupted_copy();
    fs::remove_file(f.root().join(CHAT)).unwrap();
    f.write("root/.claude/history.jsonl", "two\nthree\n");
    f.write("root/.claude/settings.json", r#"{"answer":123}"#);
    let result = restored_job(&f);
    assert_eq!(result["state"], "succeeded", "{result}");
    assert_eq!(fs::read_to_string(f.root().join(CHAT)).unwrap(), "saved");
    assert_eq!(
        fs::read_to_string(f.root().join("root/.claude/history.jsonl")).unwrap(),
        "one\ntwo\nthree\n"
    );
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root().join("root/.claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["answer"], 123);
    assert!(!f.root().join(RECEIPT).exists());
}

#[test]
fn interrupted_restore_rejects_redirected_state_and_package_parents() {
    let f = interrupted_copy();
    let home = f.root().join("root");
    fs::rename(home.join(".claude/projects"), home.join("outside")).unwrap();
    symlink(home.join("outside"), home.join(".claude/projects")).unwrap();
    assert_eq!(restored_job(&f)["error_code"], "needs_attention");
    fs::create_dir_all(home.join(".local")).unwrap();
    symlink(home.join("outside"), home.join(".local/share")).unwrap();
    assert_eq!(restored_job(&f)["error_code"], "unsafe_path");
    assert!(!home.join("outside/claude").exists());
}

#[test]
fn stale_receipt_does_not_block_a_clean_restore() {
    let f = saved_conversation();
    f.write(RECEIPT, r#"{"generation_identifier":"old"}"#);
    let result = restored_job(&f);
    assert_eq!(result["state"], "succeeded", "{result}");
    assert!(!f.root().join(RECEIPT).exists());
}
