#![cfg(feature = "test-support")]
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};

fn request(f: &common::Fixture, payload: Value, success: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
        .arg("providers")
        .env("AI_CLI_MANAGER_TEST_ROOT", f.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!format!("{out:?}").contains("private-test-token"));
    assert_eq!(out.status.success(), success, "{out:?}");
    if success {
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        Value::Null
    }
}
#[test]
fn assignments_bind_endpoint_protocol_and_agent_and_never_return_keys() {
    let f = common::Fixture::new();
    f.mount();
    let endpoint = "https://example.test/v1";
    let key = "run/ai-cli-manager/credentials.key";
    f.write(key, &"k".repeat(32));
    fs::set_permissions(f.root().join(key), fs::Permissions::from_mode(0o600)).unwrap();
    let mut save = json!({"operation":"save","name":"demo","api":"responses","model":"first","endpoint":endpoint});
    request(&f, save.clone(), true);
    let mut assign = json!({"operation":"assign","provider":"demo","tool":"codex","api":"responses","endpoint":endpoint,"encrypted":true,"confirm":true,"model":"override","key":"private-test-token"});
    request(&f, assign.clone(), true);
    let path = f
        .root()
        .join("mnt/user/appdata/ai-cli-manager-providers/providers.json");
    let raw = fs::read_to_string(&path).unwrap();
    let mut stored: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        stored["agents"]["codex"]["secret"]
            .as_array()
            .unwrap()
            .len(),
        18 + 28
    );
    let list = request(&f, json!({"operation":"list"}), true);
    assert_eq!(list["agents"]["codex"]["model"], "override");
    assert!(list["agents"]["codex"].get("secret").is_none());
    save["endpoint"] = json!("https://other.test");
    request(&f, save, false);
    assign["endpoint"] = json!("https://other.test");
    request(&f, assign.clone(), false);
    assign["endpoint"] = json!(endpoint);
    assign["tool"] = json!("claude");
    request(&f, assign, false);
    f.executable(
        "bin/curl",
        r#"#!/bin/sh
case "$*" in *private-test-token*) exit 1;; esac
printf '{"data":[{"id":"available"},{"id":"private-test-token"}]}200'
"#,
    );
    fs::create_dir_all(f.root().join("root")).unwrap();
    let probe = request(&f, json!({"operation":"test","tool":"codex"}), true);
    assert_eq!(probe["models"], json!(["available"]));
    stored["agents"]["pi"] = stored["agents"]["codex"].clone();
    fs::write(path, stored.to_string()).unwrap();
    request(&f, json!({"operation":"test","tool":"pi"}), false);
    request(
        &f,
        json!({"operation":"disconnect","tool":"codex","confirm":true}),
        true,
    );
    request(&f, json!({"operation":"test","tool":"codex"}), false);
}
#[test]
fn local_endpoints_are_keyless() {
    let f = common::Fixture::new();
    f.mount();
    let endpoint = "http://localhost:11434/v1";
    request(
        &f,
        json!({"operation":"save","name":"local","api":"chat","model":"demo","endpoint":endpoint}),
        true,
    );
    let mut payload = json!({"operation":"assign","provider":"local","tool":"pi","endpoint":endpoint,"api":"chat","confirm":true,"encrypted":false,"key":"private-test-token"});
    request(&f, payload.clone(), false);
    payload["key"] = Value::Null;
    request(&f, payload, true);
}

#[test]
fn native_login_and_logout_queue_saves_and_provider_launch_is_explicit() {
    let f = common::Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    assert_eq!(
        f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    f.executable("root/.local/share/claude/versions/1.0.0",r#"#!/bin/sh
set -eu
case "$*" in
  --version) echo '1.0.0 (Claude Code)' ;;
  "auth login") test "$AIM_AUTH_SESSION" = 1; echo '{"account":"fake"}' >"$HOME/.claude/.credentials.json";;
  "auth logout") mv "$HOME/.claude/.credentials.json" "$HOME/signed-out";;
  "") test "$AIM_PROVIDER_SESSION" = 1 && test "$ANTHROPIC_MODEL" = demo && test "$ANTHROPIC_API_KEY" = private-test-token && test -z "${ANTHROPIC_AUTH_TOKEN:-}" && test -z "${OPENAI_API_KEY:-}" ;;
  *) exit 2;;
esac
"#);
    let endpoint = "https://example.test";
    request(
        &f,
        json!({"operation":"save","name":"demo","api":"anthropic","model":"demo","endpoint":endpoint}),
        true,
    );
    request(
        &f,
        json!({"operation":"assign","provider":"demo","tool":"claude","endpoint":endpoint,"api":"anthropic","confirm":true,"encrypted":false,"key":"private-test-token"}),
        true,
    );
    let launch = || {
        Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
            .env("AI_CLI_MANAGER_TEST_ROOT", f.root())
            .env("ANTHROPIC_AUTH_TOKEN", "unexpected")
            .env("OPENAI_API_KEY", "wrong-agent")
            .args(["launch", "--tool", "claude"])
            .output()
            .unwrap()
    };
    assert!(launch().status.success());
    let login = f.wait(&f.json(&["auth", "--tool", "claude"]));
    assert_eq!(login["state"], "succeeded", "{login}");
    assert!(!launch().status.success());
    let logout = f.wait(&f.json(&["auth", "--tool", "claude", "--logout"]));
    assert_eq!(logout["state"], "succeeded", "{logout}");
    let store = f.root().join("mnt/user/appdata/claude-code");
    assert!(
        !store
            .join("current/root/.claude/.credentials.json")
            .exists()
    );
    let receipt: Value =
        serde_json::from_slice(&fs::read(store.join("authentication.json")).unwrap()).unwrap();
    assert_eq!(receipt["valid_for"], json!([]));
    assert!(launch().status.success());
}
