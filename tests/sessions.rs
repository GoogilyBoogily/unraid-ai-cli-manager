#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};
const INDEX: &str = "root/.claude/.ai-cli-manager-sessions.json";
fn setup() -> Fixture {
    let f = Fixture::new();
    f.mount();
    f.manager_programs();
    f.claude("1.0.0");
    f.write("root/.claude/.credentials.json", r#"{"token":"private"}"#);
    let init = f.wait(&f.json(&["__internal", "initialize", "--tool", "claude"]));
    assert_eq!(init["state"], "succeeded", "{init}");
    f
}
fn input(f: &Fixture, args: &[&str], data: Value) -> bool {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-cli-manager"))
        .args(args)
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
        .write_all(data.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains("SECRET"));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("SECRET"));
    out.status.success()
}
fn hook(f: &Fixture, event: &str, id: &str, cwd: &str) {
    assert!(input(
        f,
        &["__internal", "signal", "--tool", "claude"],
        json!({"hook_event_name":event,"session_id":id,"cwd":cwd,"reason":"prompt_input_exit","prompt":"SECRET","last_assistant_message":"SECRET"})
    ));
}
fn sessions(f: &Fixture) -> Value {
    f.json(&["sessions", "--tool", "claude", "--json"])
}
#[test]
fn metadata_survives_restore_without_prompt_or_automatic_launch() {
    let f = setup();
    hook(&f, "SessionStart", "abc-123", "/project unavailable");
    hook(&f, "Stop", "abc-123", "/changed");
    let report = sessions(&f);
    assert_eq!(report["total"], 1);
    assert_eq!(report["sessions"][0]["cwd"], "/project unavailable");
    assert_eq!(report["sessions"][0]["resume"], "claude --resume abc-123");
    assert_eq!(report["sessions"][0]["state"], "unconfirmed");
    let file = f.root().join(INDEX);
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("SECRET"));
    let mut index: Value = serde_json::from_str(&text).unwrap();
    index["sessions"][0]["boot"] = json!("00000000-0000-0000-0000-000000000000");
    fs::write(&file, index.to_string()).unwrap();
    f.write("root/.claude/.ai-cli-manager-session-tmp-partial", "SECRET");
    assert_eq!(
        f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    fs::rename(f.root().join("root"), f.root().join("old-root")).unwrap();
    fs::create_dir(f.root().join("root")).unwrap();
    let restore = f.wait(&f.json(&["restore", "--tool", "claude"]));
    assert_eq!(restore["state"], "succeeded", "{restore}");
    assert_eq!(sessions(&f)["sessions"][0]["state"], "interrupted");
    assert!(
        !f.root()
            .join("root/.claude/.ai-cli-manager-session-tmp-partial")
            .exists()
    );
    let status = f.json(&["status", "--tool", "claude"]).to_string();
    assert!(!status.contains("abc-123") && !status.contains("/project unavailable"));
}
#[test]
fn retention_filters_only_ended_records_and_preserves_conversations() {
    let f = setup();
    f.write("root/.claude/projects/demo/a.jsonl", "conversation");
    hook(&f, "SessionEnd", "a", "/original");
    assert_eq!(sessions(&f)["sessions"][0]["state"], "closed");
    for n in 0..21 {
        hook(&f, "SessionStart", &format!("b{n}"), "/project");
    }
    assert_eq!(sessions(&f)["sessions"].as_array().unwrap().len(), 20);
    assert_eq!(
        f.json(&["sessions", "--tool", "claude", "--offset", "20"])["sessions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(!input(
        &f,
        &["__internal", "settings"],
        json!({"closed_session_days":366})
    ));
    assert!(input(
        &f,
        &["__internal", "settings"],
        json!({"closed_session_days":0})
    ));
    assert_eq!(sessions(&f)["total"], 21);
    assert_eq!(
        f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    assert!(
        !fs::read_to_string(f.root().join(INDEX))
            .unwrap()
            .contains("/original")
    );
    assert_eq!(
        fs::read_to_string(
            f.root()
                .join("mnt/user/appdata/claude-code/current/root/.claude/projects/demo/a.jsonl")
        )
        .unwrap(),
        "conversation"
    );
}
#[test]
fn bad_metadata_is_isolated_from_state_saves_and_status() {
    let f = setup();
    for (id, path) in [
        ("-option", "/ok"),
        ("bad;id", "/ok"),
        ("ok", "relative"),
        ("ok", "/bad\n"),
    ] {
        hook(&f, "SessionStart", id, path);
    }
    assert_eq!(sessions(&f)["total"], 0);
    f.write(INDEX, "SECRET invalid");
    assert_eq!(
        f.wait(&f.json(&["backup", "--tool", "claude"]))["state"],
        "succeeded"
    );
    let report = f.json(&["status", "--tool", "claude"]);
    assert_eq!(report["tools"]["claude"]["session_warning"], true);
    assert!(!report.to_string().contains("SECRET"));
    assert!(
        !f.root()
            .join("mnt/user/appdata/claude-code/current")
            .join(INDEX)
            .exists()
    );
    hook(&f, "SessionStart", "new", "/work");
    assert_eq!(sessions(&f)["total"], 1);
    let preserved = fs::read_dir(f.root().join("root/.ai-cli-manager/session-recovery"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        fs::read_to_string(preserved.join("damaged.json")).unwrap(),
        "SECRET invalid"
    );
    assert_eq!(
        f.json(&["status", "--tool", "claude"])["tools"]["claude"]["session_recovered"],
        true
    );
}
#[test]
fn codex_end_does_not_infer_intent() {
    let f = Fixture::new();
    f.write("root/.codex/config.toml", "");
    f.write("root/.codex-persist-restored", "restored");
    assert!(input(
        &f,
        &["__internal", "signal", "--tool", "codex"],
        json!({"session_id":"thr_123","cwd":"/work","hook_event_name":"SessionEnd","reason":"other"})
    ));
    let report = f.json(&["sessions", "--tool", "codex"]);
    assert_eq!(report["sessions"][0]["state"], "ended");
    assert_eq!(report["sessions"][0]["resume"], "codex resume thr_123");
}
#[test]
fn pending_policy_review_and_damaged_events_do_not_disable_local_sessions() {
    let f = setup();
    f.write("run/ai-cli-manager/events-claude.json", "invalid");
    let update = f.wait(&f.json(&["update", "--tool", "claude"]));
    assert_eq!(update["error_code"], "review_required");
    let status = f.json(&["status", "--tool", "claude"]);
    assert_eq!(
        status["tools"]["claude"]["accepting_sessions"], true,
        "{status}"
    );
    assert_eq!(
        status["tools"]["claude"]["events"][0]["code"],
        "review_required"
    );
}

#[test]
fn session_control_rejects_untrusted_arguments_and_missing_terminals() {
    let fixture = setup();
    for payload in [
        json!({"action":"create","tool":"claude","cwd":"/root","confirm":false}),
        json!({"action":"create","tool":"claude","cwd":"/root","confirm":true,"argv":["SECRET"]}),
        json!({"action":"create","tool":"codex","cwd":"/root","model":"--SECRET","confirm":true}),
        json!({"action":"create","tool":"pi","cwd":"/root","effort":"high","confirm":true}),
        json!({"action":"create","tool":"claude","cwd":"/root/../root","confirm":true}),
        json!({"action":"organize","tool":"claude","name":"private\nSECRET","id":"abc"}),
        json!({"action":"stop","tool":"claude","id":"abc","instance":"stale","confirm":true}),
        json!({"action":"retry","tool":"codex","id":"abc","confirm":true}),
    ] {
        assert!(!input(&fixture, &["session"], payload));
    }
    assert!(
        !fixture
            .root()
            .join("run/ai-cli-manager/claude-recovery/launch.json")
            .exists()
    );
}

#[test]
fn recovery_grant_requires_ready_core_but_revocation_works_offline() {
    let f = Fixture::new();
    f.mount();
    f.manager_programs();
    let args = &["__internal", "settings"];
    let path = f
        .root()
        .join("boot/config/plugins/ai-cli-manager/settings.json");
    let status = || f.json(&["status", "--tool", "all", "--json"]);
    assert!(!input(&f, args, json!({"allow_root_recovery":true})));
    for tool in ["claude", "codex", "opencode", "pi"] {
        let initial = fs::read(&path).unwrap();
        assert!(!input(
            &f,
            args,
            json!({"tool":tool,"allow_root_recovery":true})
        ));
        assert_eq!(initial, fs::read(&path).unwrap());
        let mut old: Value = serde_json::from_slice(&initial).unwrap();
        old[tool] = json!({"enabled":true,"initialized":true,"automatic_updates":true,"allow_root_recovery":true});
        fs::write(&path, old.to_string()).unwrap();
        let report = status();
        assert_eq!(report["herdr"]["enabled"], false);
        assert_eq!(
            report["tools"][tool]["root_recovery_consent_required"],
            true
        );
        assert!(input(
            &f,
            args,
            json!({"tool":tool,"allow_root_recovery":false})
        ));
        assert_ne!(
            status()["tools"][tool]["settings"]["allow_root_recovery"],
            true
        );
        fs::write(&path, initial).unwrap();
    }
    let mut settings: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    settings["herdr_enabled"] = json!(true);
    fs::write(&path, settings.to_string()).unwrap();
    assert_eq!(status()["herdr"]["ready"], false);
    assert!(!input(
        &f,
        args,
        json!({"tool":"claude","allow_root_recovery":true})
    ));
}

#[test]
fn stop_only_closes_the_matching_interrupted_instance() {
    let f = setup();
    hook(&f, "SessionStart", "managed", "/project");
    let mut index: Value =
        serde_json::from_slice(&fs::read(f.root().join(INDEX)).unwrap()).unwrap();
    let owner = json!({"identifier":99999999,"start_ticks":10});
    let session = &mut index["sessions"][0];
    session["owner"] = owner.clone();
    let journal = json!({"version":2,"tool":"claude","records":{"managed":{
        "cwd":"/project","original":"/project","inode":1,"mount":"/","boot":session["boot"],
        "owner":owner,"intent":"closed","since":session["last_activity"],"attempts":0,
        "delay":0,"next":0,"preferences":{},"terminal":"test","address":"t1","acknowledged":true
    }}});
    let path = "run/ai-cli-manager/claude-recovery/session-recovery.json";
    f.write(path, &journal.to_string());
    fs::set_permissions(f.root().join(path), fs::Permissions::from_mode(0o600)).unwrap();
    f.write(INDEX, &index.to_string());
    assert_eq!(sessions(&f)["sessions"][0]["state"], "closed");
    index["sessions"][0]["owner"]["start_ticks"] = json!(11);
    f.write(INDEX, &index.to_string());
    assert_eq!(sessions(&f)["sessions"][0]["state"], "interrupted");
}
