#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use serde_json::Value;
use std::{fs, os::unix::fs::symlink};

fn prepared() -> Fixture {
    let fixture = Fixture::new();
    fixture.mount();
    fixture.manager_programs();
    fixture.claude("1.0.0");
    fixture.write("root/.claude/history.jsonl", "original");
    for _ in 0..2 {
        let job = fixture.wait(&fixture.json(&["backup", "--tool", "claude"]));
        assert_eq!(job["state"], "succeeded", "{job}");
    }
    fixture
}

fn change(fixture: &Fixture, path: &str, choice: &str) -> Value {
    fixture.wait(&fixture.json(&[
        "__internal",
        "storage",
        "--tool",
        "claude",
        "--destination",
        path,
        "--choice",
        choice,
    ]))
}

#[test]
fn move_validates_pool_and_preserves_source_and_live_changes() {
    let fixture = prepared();
    fixture.write("root/.claude/history.jsonl", "new");
    let destination = "/mnt/cache/appdata/assistant";
    let target = fixture.root().join("mnt/cache/appdata/assistant");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    assert_eq!(change(&fixture, destination, "move")["state"], "failed");
    assert!(!target.exists());
    fixture.write(".mounted-cache", "mounted");
    let job = change(&fixture, destination, "move");
    assert_eq!(job["state"], "succeeded", "{job}");
    let original = fixture.root().join("mnt/user/appdata/claude-code");
    assert!(original.join("current").exists());
    assert!(target.join("previous").exists());
    assert_eq!(
        fs::read_to_string(target.join("current/root/.claude/history.jsonl")).unwrap(),
        "new"
    );
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(status["tools"]["claude"]["storage_path"], destination);
    fixture.write("root/.claude/history.jsonl", "after move");
    assert_eq!(
        fixture.wait(&fixture.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    assert_eq!(
        fs::read_to_string(target.join("current/root/.claude/history.jsonl")).unwrap(),
        "after move"
    );
    assert_ne!(
        fs::read_to_string(original.join("current/root/.claude/history.jsonl")).unwrap(),
        "after move"
    );
}

#[test]
fn occupied_or_redirected_paths_never_replace_live_settings() {
    let fixture = prepared();
    fixture.write("mnt/user/appdata/occupied/preserve", "unchanged");
    symlink(
        fixture.root().join("mnt/user/appdata"),
        fixture.root().join("mnt/user/redirect"),
    )
    .unwrap();
    for path in [
        "/mnt/user/appdata/occupied",
        "/mnt/user/redirect/other",
        "/mnt/user/appdata/codex",
        "/mnt/user/appdata/claude-code/sub",
        "/mnt/user/appdata/../other",
        "/boot/config/unsafe",
    ] {
        let result = change(&fixture, path, "move");
        assert_eq!(result["state"], "failed", "{path}: {result}");
    }
    assert_eq!(
        fs::read_to_string(fixture.root().join("mnt/user/appdata/occupied/preserve")).unwrap(),
        "unchanged"
    );
    assert!(!fixture.root().join("mnt/user/appdata/other").exists());
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["storage_path"],
        "/mnt/user/appdata/claude-code"
    );
}

#[test]
fn adopting_existing_storage_requires_a_choice_and_preserves_history() {
    for choice in ["keep-live", "restore-destination"] {
        let fixture = prepared();
        let original = "/mnt/user/appdata/claude-code";
        let moved = "/mnt/user/appdata/second";
        assert_eq!(change(&fixture, moved, "move")["state"], "succeeded");
        fixture.write("root/.claude/history.jsonl", "second");
        let result = change(&fixture, original, choice);
        assert_eq!(result["state"], "succeeded", "{result}");
        let expected = if choice == "keep-live" {
            "second"
        } else {
            "original"
        };
        assert_eq!(
            fs::read_to_string(fixture.root().join("root/.claude/history.jsonl")).unwrap(),
            expected
        );
        let target = fixture.root().join("mnt/user/appdata/claude-code");
        assert_eq!(
            fs::read_to_string(target.join("current/root/.claude/history.jsonl")).unwrap(),
            expected
        );
        assert_eq!(
            fs::read_to_string(target.join("previous/root/.claude/history.jsonl")).unwrap(),
            "original"
        );
        assert!(
            fixture
                .root()
                .join("mnt/user/appdata/second/current")
                .exists()
        );
    }
}

#[test]
fn failed_copy_keeps_settings_and_source_selected() {
    let fixture = prepared();
    let source = fixture.root().join("mnt/user/appdata/claude-code");
    let before = fs::read_link(source.join("current")).unwrap();
    fixture.executable("bin/rsync", "#!/bin/sh\nexit 28\n");
    assert_eq!(
        change(&fixture, "/mnt/user/appdata/other", "move")["state"],
        "failed"
    );
    assert_eq!(fs::read_link(source.join("current")).unwrap(), before);
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["storage_path"],
        "/mnt/user/appdata/claude-code"
    );
}

#[test]
fn usage_counts_shared_files_once_and_cleanup_requires_matching_preview() {
    let fixture = prepared();
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let result = fixture.wait(&fixture.json(&["__internal", "usage", "--tool", "claude"]));
    assert_eq!(result["state"], "succeeded", "{result}");
    let report = &result["result"]["details"];
    assert!(report["stored_bytes"].as_u64().unwrap() > 0);
    assert!(report["shared_bytes"].as_u64().unwrap() > 0);
    let old = report["previous"].as_str().unwrap();
    assert_eq!(
        fixture.wait(&fixture.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    let current = fs::read_link(root.join("current")).unwrap();
    let previous = fs::read_link(root.join("previous")).unwrap();
    let cleanup = |identifier: &str| {
        fixture.wait(&fixture.json(&[
            "__internal",
            "cleanup",
            "--tool",
            "claude",
            "--kind",
            "previous",
            "--identifier",
            identifier,
            "--confirm",
        ]))
    };
    assert_eq!(cleanup(old)["state"], "failed");
    assert_eq!(
        cleanup(current.file_name().unwrap().to_str().unwrap())["state"],
        "failed"
    );
    assert_eq!(
        cleanup(previous.file_name().unwrap().to_str().unwrap())["state"],
        "succeeded"
    );
    assert_eq!(fs::read_link(root.join("current")).unwrap(), current);
    assert!(root.join("current/root/.claude/history.jsonl").is_file());
    assert!(!root.join("previous").is_symlink());
}

#[test]
fn only_unreferenced_owned_packages_can_be_cleaned() {
    let fixture = prepared();
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let package = || {
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("current/manifest.json")).unwrap()).unwrap();
        manifest["package_identifier"].as_str().unwrap().to_owned()
    };
    let old = package();
    fs::rename(
        fixture.root().join("root/.local/bin/claude"),
        fixture.root().join("held"),
    )
    .unwrap();
    fixture.claude("2.0.0");
    for _ in 0..2 {
        assert_eq!(
            fixture.wait(&fixture.json(&["backup", "--tool", "claude"]))["state"],
            "succeeded"
        );
    }
    let current = package();
    let report = fixture.wait(&fixture.json(&["__internal", "usage", "--tool", "claude"]));
    assert_eq!(
        report["result"]["details"]["packages"],
        serde_json::json!([old])
    );
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(
        status["tools"]["claude"]["storage_usage"],
        report["result"]["details"]
    );
    let cleanup = |id: &str| {
        fixture.wait(&fixture.json(&[
            "__internal",
            "cleanup",
            "--tool",
            "claude",
            "--kind",
            "package",
            "--identifier",
            id,
            "--confirm",
        ]))
    };
    assert_eq!(cleanup(&current)["state"], "failed");
    assert_eq!(cleanup(&old)["state"], "succeeded");
    assert!(root.join("packages").join(current).is_dir());
    assert!(!root.join("packages").join(old).exists());
}

#[test]
fn keep_live_cannot_silently_substitute_another_stores_package() {
    let fixture = prepared();
    let original = "/mnt/user/appdata/claude-code";
    let moved = "/mnt/user/appdata/second";
    assert_eq!(change(&fixture, moved, "move")["state"], "succeeded");
    fs::rename(
        fixture.root().join("root/.local/bin/claude"),
        fixture.root().join("held"),
    )
    .unwrap();
    fixture.claude("2.0.0");
    assert_eq!(
        fixture.wait(&fixture.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    fs::rename(
        fixture.root().join("root/.local/bin/claude"),
        fixture.root().join("missing"),
    )
    .unwrap();
    let result = change(&fixture, original, "keep-live");
    assert_eq!(result["state"], "failed", "{result}");
    assert_eq!(
        fixture.json(&["status", "--tool", "claude"])["tools"]["claude"]["storage_path"],
        moved
    );
}

#[test]
fn incomplete_retention_warns_without_failing_committed_saves() {
    let fixture = prepared();
    let root = fixture.root().join("mnt/user/appdata/claude-code");
    let generations = root.join("generations");
    let orphan = generations.join("generation-private-orphan");
    fs::create_dir(&orphan).unwrap();
    fs::write(orphan.join("keep"), "unowned").unwrap();
    let mut last = fs::read_link(root.join("current")).unwrap();
    for value in ["new", "newer"] {
        fixture.write("root/.claude/history.jsonl", value);
        let job = fixture.wait(&fixture.json(&["backup", "--tool", "claude"]));
        assert_eq!(job["state"], "succeeded", "{job}");
        assert_eq!(fs::read_link(root.join("previous")).unwrap(), last);
        last = fs::read_link(root.join("current")).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("current/root/.claude/history.jsonl")).unwrap(),
            value
        );
        let receipt: Value =
            serde_json::from_slice(&fs::read(root.join("last-success.json")).unwrap()).unwrap();
        assert_eq!(
            receipt["generation_identifier"],
            last.file_name().unwrap().to_str().unwrap()
        );
        assert_eq!(fs::read_dir(&generations).unwrap().count(), 3);
        assert_eq!(fs::read_to_string(orphan.join("keep")).unwrap(), "unowned");
        let status = fixture.json(&["status", "--tool", "claude"]);
        assert_eq!(status["tools"]["claude"]["cleanup_warning"], true);
        assert!(!status.to_string().contains("private-orphan"));
    }
    fs::rename(orphan, root.join("quarantined")).unwrap();
    let job = fixture.wait(&fixture.json(&["backup", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let status = fixture.json(&["status", "--tool", "claude"]);
    assert_eq!(status["tools"]["claude"]["cleanup_warning"], false);
    assert_eq!(fs::read_dir(generations).unwrap().count(), 2);
}
