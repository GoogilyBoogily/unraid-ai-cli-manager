#![cfg(feature = "test-support")]

mod common;
use common::Fixture;
use serde_json::{Value, json};
use std::os::unix::fs::symlink;

fn status(f: &Fixture, tool: &str) -> Value {
    let output = f.command(&["status", "--tool", tool, "--json"]);
    assert!(output.status.success());
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE"));
    }
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["tools"][tool].take()
}

#[test]
fn claude_local_expiry_and_refresh_evidence_control_admission() {
    let f = Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    let job = f.wait(&f.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(job["state"], "succeeded", "{job}");
    let invoked = f.root().join("vendor-command-ran");
    f.executable(
        "root/.local/share/claude/versions/1.0.0",
        &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", invoked.display()),
    );
    let path = "root/.claude/.credentials.json";
    let absent = status(&f, "claude");
    assert_eq!(absent["authentication_evidence"], "missing_or_external");
    assert_eq!(absent["accepting_sessions"], false);

    for (oauth, expected, admit) in [
        (
            json!({"accessToken":"PRIVATE","expiresAt":0}),
            "expired",
            false,
        ),
        (
            json!({"accessToken":"PRIVATE","expiresAt":1,"refreshToken":"PRIVATE","refreshTokenExpiresAt":2}),
            "expired",
            false,
        ),
        (
            json!({"accessToken":"PRIVATE","expiresAt":1,"refreshToken":"PRIVATE"}),
            "refresh_required",
            true,
        ),
        (
            json!({"accessToken":"PRIVATE","expiresAt":1,"refreshToken":"PRIVATE","refreshTokenExpiresAt":4102444800000u64}),
            "refresh_required",
            true,
        ),
        (
            json!({"accessToken":"PRIVATE","expiresAt":4102444800000u64}),
            "unverified",
            true,
        ),
        (json!({"accessToken":"PRIVATE"}), "unverified", true),
        (
            json!({"accessToken":"PRIVATE","expiresAt":"PRIVATE"}),
            "unknown",
            false,
        ),
        (json!({"accessToken":""}), "invalid", false),
    ] {
        let credentials = json!({"claudeAiOauth":oauth}).to_string();
        f.write(path, &credentials);
        let report = status(&f, "claude");
        assert_eq!(report["authentication"], "file_present");
        assert_eq!(report["authentication_evidence"], expected);
        assert_eq!(report["accepting_sessions"], admit, "{report}");
        assert_eq!(report["readiness"], "ready");
        assert_eq!(
            std::fs::read_to_string(f.root().join(path)).unwrap(),
            credentials
        );
    }
    assert!(!invoked.exists(), "status ran a vendor command");
}

#[test]
fn codex_malformed_or_external_credentials_do_not_establish_local_sign_in() {
    let f = Fixture::new();
    let path = "root/.codex/auth.json";
    for (data, expected) in [
        ("PRIVATE", "invalid"),
        ("{}", "missing_or_external"),
        (
            r#"{"OPENAI_API_KEY":null,"tokens":null}"#,
            "missing_or_external",
        ),
        (r#"{"OPENAI_API_KEY":"PRIVATE"}"#, "unverified"),
        (
            r#"{"auth_mode":"chatgpt","tokens":null,"last_refresh":"PRIVATE"}"#,
            "missing_or_external",
        ),
        (
            r#"{"tokens":{"access_token":"","refresh_token":"PRIVATE"}}"#,
            "refresh_required",
        ),
        (r#"{"tokens":{}}"#, "invalid"),
        (
            r#"{"tokens":{"access_token":"PRIVATE"},"last_refresh":"1970-01-01"}"#,
            "unverified",
        ),
    ] {
        f.write(path, data);
        assert_eq!(status(&f, "codex")["authentication_evidence"], expected);
    }
    f.write(path, &"x".repeat(1024 * 1024 + 1));
    assert_eq!(status(&f, "codex")["authentication_evidence"], "unknown");
    let external = f.root().join("root/external.json");
    std::fs::rename(f.root().join(path), &external).unwrap();
    symlink(&external, f.root().join(path)).unwrap();
    assert_eq!(
        status(&f, "codex")["authentication_evidence"],
        "missing_or_external"
    );
}
