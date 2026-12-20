// Compiled only inside the disposable Core lab.
use std::io::Write;
use std::process::{Command, Stdio};
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let codex = std::env::current_exe().unwrap().ends_with("bin/codex");
    if codex && args == ["--version"] {
        println!("codex-cli 1.0.0");
        return;
    }
    if args == ["--version"] {
        println!("1.0.0 (Claude Code)");
        return;
    }
    if codex {
        let flags = [
            "--no-daemon",
            "--sandbox",
            "read-only",
            "--ask-for-approval",
            "on-request",
        ];
        if args == flags {
            start("codex", "thread-123");
        } else {
            assert_eq!(args, [&["resume", "thread-123"][..], &flags].concat());
            assert_eq!(
                std::env::current_dir().unwrap().to_str(),
                Some("/tmp/fixture/moved")
            );
            let home = std::path::Path::new("/tmp/fixture/root/.codex");
            let lock =
                std::fs::File::create(home.join("thread-writer-locks/thread-123.lock")).unwrap();
            let rollout = home.join("sessions/rollout-lab-thread-123.jsonl");
            let unlocked = std::fs::File::open(&rollout).unwrap();
            idle();
            wait("lock");
            drop(unlocked);
            lock.try_lock().unwrap();
            wait("open");
            let _rollout = std::fs::File::open(rollout).unwrap();
            listen();
            return;
        }
    } else {
        let new = args == ["--model", "lab", "--effort", "high"];
        let plan = args == ["--permission-mode", "plan"];
        assert!(
            new || plan
                || args.is_empty()
                || args == ["--resume", "abc-123"]
                || args == ["--resume", "abc-123", "--permission-mode", "plan"]
        );
        assert_eq!(
            std::env::current_dir().unwrap().to_str(),
            Some(if std::path::Path::new("/tmp/remapped").exists() {
                "/tmp/fixture/moved"
            } else {
                "/tmp/fixture/project space"
            })
        );
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("/tmp/launches")
            .unwrap();
        writeln!(log, "{:?}", args).unwrap();
        start(
            "claude",
            if new {
                "new-123"
            } else if plan {
                "plan-123"
            } else {
                "abc-123"
            },
        );
    }
    idle();
    listen();
}
fn wait(step: &str) {
    std::fs::write(format!("/tmp/wait-{step}"), "").unwrap();
    while !std::path::Path::new(&format!("/tmp/go-{step}")).exists() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
fn start(tool: &str, id: &str) {
    let mut hook = Command::new("/manager")
        .args(["__internal", "signal", "--tool", tool])
        .env("AI_CLI_MANAGER_TEST_ROOT", "/tmp/fixture")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let event = r#"{"session_id":"abc-123","cwd":"/project space","hook_event_name":"SessionStart","prompt":"DO_NOT_STORE"}"#;
    let cwd = std::env::current_dir().unwrap();
    let dir = cwd.to_str().unwrap().strip_prefix("/tmp/fixture").unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(
            event
                .replace("/project space", dir)
                .replace("abc-123", id)
                .as_bytes(),
        )
        .unwrap();
    assert!(hook.wait().unwrap().success());
}
fn idle() {
    print!("\x1b]7501;state=idle\x1b\\");
    std::io::stdout().flush().unwrap();
}
fn listen() {
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap() > 0 {
        std::fs::write("/tmp/replayed", "input").unwrap();
    }
}
