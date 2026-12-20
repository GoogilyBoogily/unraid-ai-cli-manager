#![cfg(feature = "test-support")]
mod common;
use common::Fixture;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

// Keep a fork from inheriting a second test's open executable during setup.
static FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());

const INDEX: &str = "root/.codex/.ai-cli-manager-sessions.json";
const DAEMON: &str = "root/.codex/packages/app-server-daemon/releases/1/bin/codex";
const CLIENT: &str = "root/.codex/packages/standalone/releases/1/bin/codex";

fn setup() -> Fixture {
    let f = Fixture::new();
    f.write("root/.codex-persist-restored", "restored");
    for path in [CLIENT, DAEMON] {
        f.write(path, "");
        fs::copy("/bin/sh", f.root().join(path)).unwrap();
    }
    f
}

fn hook(f: &Fixture, event: &str) -> Value {
    // The shell stays alive in the daemon package while we inspect the list.
    let output = Command::new(f.root().join(DAEMON))
        .env("AI_CLI_MANAGER_TEST_ROOT", f.root())
        .env("MANAGER", env!("CARGO_BIN_EXE_ai-cli-manager"))
        .env(
            "PAYLOAD",
            json!({"session_id":"thr_123","cwd":"/work","hook_event_name":event}).to_string(),
        )
        .args([
            "-ec",
            r#"
            echo "$PAYLOAD" | "$MANAGER" __internal signal --tool codex >/dev/null
            "$MANAGER" sessions --tool codex
            true
        "#,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["sessions"][0].take()
}
fn state(f: &Fixture) -> Value {
    f.json(&["sessions", "--tool", "codex"])["sessions"][0]["state"].take()
}
fn owner(f: &Fixture) -> Value {
    serde_json::from_slice::<Value>(&fs::read(f.root().join(INDEX)).unwrap()).unwrap()["sessions"]
        [0]["owner"]
        .take()
}

struct Client(Child);
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn resume(f: &Fixture, dir: &str, id: &str) -> Client {
    f.write(&format!("{dir}/resume"), "echo ready; read -r line\n");
    let mut client = Client(
        Command::new("python3")
            .args([
                "-c",
                r#"
import os, sys
master, slave = os.openpty()
os.set_inheritable(master, True)
os.dup2(slave, 0)
os.execv(sys.argv[1], sys.argv[1:])
"#,
            ])
            .arg(f.root().join(CLIENT))
            .args([
                "resume",
                id,
                "--sandbox",
                "read-only",
                "--ask-for-approval",
                "on-request",
            ])
            .current_dir(f.root().join(dir))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(client.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "ready\n");
    client
}

#[test]
fn shared_daemon_cannot_own_a_fresh_session() {
    let _guard = FIXTURE.lock().unwrap_or_else(|err| err.into_inner());
    let f = setup();
    assert_eq!(hook(&f, "SessionStart")["state"], "unconfirmed");
    assert!(owner(&f).is_null());
    let _wrong_id = resume(&f, "work", "thr_1234");
    let _wrong_directory = resume(&f, "other", "thr_123");
    assert_eq!(hook(&f, "Stop")["state"], "unconfirmed");
    assert!(owner(&f).is_null());
    assert_eq!(hook(&f, "SessionEnd")["state"], "ended");
}

#[test]
fn resume_request_alone_is_transient_and_cannot_confirm_recovery() {
    let _guard = FIXTURE.lock().unwrap_or_else(|err| err.into_inner());
    let f = setup();
    hook(&f, "SessionEnd");
    let before = fs::read(f.root().join(INDEX)).unwrap();
    let client = resume(&f, "work", "thr_123");
    assert_eq!(state(&f), "resuming");
    assert_eq!(before, fs::read(f.root().join(INDEX)).unwrap());
    let duplicate = resume(&f, "work", "thr_123");
    assert_eq!(state(&f), "unconfirmed");
    assert_eq!(hook(&f, "SessionStart")["state"], "unconfirmed");
    assert!(owner(&f).is_null());
    drop(duplicate);
    let row = hook(&f, "SessionStart");
    assert_eq!(row["state"], "running");
    assert!(row["recovery"].is_null());
    assert_eq!(owner(&f)["identifier"], client.0.id());
    assert_eq!(hook(&f, "SessionEnd")["state"], "ended");
    drop(client);
    assert_eq!(state(&f), "ended");
}
