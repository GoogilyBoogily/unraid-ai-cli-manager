// Compiled only inside the disposable Core lab.
use std::io::Write;
use std::process::{Command, Stdio};
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("1.0.0 (Claude Code)");
        return;
    }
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
    let mut hook = Command::new("/manager")
        .args(["__internal", "signal", "--tool", "claude"])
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
                .replace(
                    "abc-123",
                    if new {
                        "new-123"
                    } else if plan {
                        "plan-123"
                    } else {
                        "abc-123"
                    },
                )
                .as_bytes(),
        )
        .unwrap();
    assert!(hook.wait().unwrap().success());
    print!("\x1b]7501;state=idle\x1b\\");
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap() > 0 {
        std::fs::write("/tmp/replayed", "input").unwrap();
    }
}
