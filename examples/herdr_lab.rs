//! Disposable Core experiment. Only the lab's two synthetic agent programs can run.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    error::Error,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Tool {
    Claude,
    Codex,
}
impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    fn command(self, id: &str) -> [&str; 3] {
        match self {
            Self::Claude => ["/lab/claude", "--resume", id],
            Self::Codex => ["/lab/codex", "resume", id],
        }
    }
}

#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    tool: Tool,
    session_id: String,
    cwd: PathBuf,
    state: State,
}
#[derive(Deserialize, Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum State {
    Active,
    Closed,
    Claimed,
    Running,
}

fn read(path: &str) -> Result<Value> {
    Ok(serde_json::from_reader(File::open(path)?)?)
}

fn hc(args: &[&str]) -> Result<Value> {
    let output = Command::new("/hc").args(args).output()?;
    if !output.status.success() {
        return Err("Core request failed; reconcile before retrying".into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn ready(status: &Value, tool: Tool) -> bool {
    let t = &status["tools"][tool.name()];
    status["schema_version"] == 1
        && t["settings"]["enabled"] == true
        && t["settings"]["initialized"] == true
        && t["readiness"] == "ready"
        && t["operational"] == true
        && t["operation"] == "idle"
        && t["accepting_sessions"] == true
        && t["authentication"] == "file_present"
        && t["conversation_recovery"] == "state_ready"
        && t["native_update_policy"]["configured"] == true
        && t["restart_required"] == false
        && t["session_warning"] == false
        && t["session_recovered"] == false
        && t["errors"].as_array().is_some_and(Vec::is_empty)
}

fn validate(entries: &[Entry]) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    for e in entries {
        if !e.name.starts_with("lab-")
            || e.name.len() > 32
            || !e
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !names.insert(&e.name)
            || !sessions.insert((e.tool, &e.session_id))
            || !(1..=128).contains(&e.session_id.len())
            || !e.session_id.as_bytes()[0].is_ascii_alphanumeric()
            || !e
                .session_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !e.cwd.starts_with("/projects")
            || e.cwd
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err("invalid or duplicate lab record".into());
        }
    }
    Ok(())
}

fn save(entries: &[Entry]) -> Result<()> {
    let mut out = tempfile::NamedTempFile::new_in("/state")?;
    serde_json::to_writer(&mut out, entries)?;
    out.flush()?;
    out.as_file().sync_all()?;
    out.persist("/state/active.json")?;
    File::open("/state")?.sync_all()?;
    Ok(())
}

fn matches_terminal(entry: &Entry, terminal: &Value) -> bool {
    terminal["name"] == entry.name
        && terminal["labels"]["manager"] == "lab"
        && terminal["state"] == "live"
        && terminal["pid"].as_u64().is_some_and(|pid| pid > 1)
        && terminal["argv"] == serde_json::json!(entry.tool.command(&entry.session_id))
        && terminal["cwd"]
            .as_str()
            .is_some_and(|cwd| Path::new(cwd) == entry.cwd)
}

fn observed(entry: &Entry, expected: &str) -> Result<bool> {
    let tool = entry.tool.name();
    let page = read(&format!("/state/{tool}.json"))?;
    let rows = page["sessions"]
        .as_array()
        .ok_or("session rows unavailable")?;
    if page["schema_version"] != 1
        || page["tool"] != tool
        || page["offset"] != 0
        || page["total"] != rows.len()
    {
        return Err("expected complete synthetic session list".into());
    }
    let mut matching = rows
        .iter()
        .filter(|row| row["session_id"] == entry.session_id);
    Ok(matching.next().is_some_and(|row| {
        row["state"] == expected
            && row["cwd"]
                .as_str()
                .is_some_and(|cwd| Path::new(cwd) == entry.cwd)
    }) && matching.next().is_none())
}

fn reconcile(entries: &mut [Entry], capture: bool) -> Result<()> {
    if !Path::new("/state/storage-ready").is_file() {
        return if capture {
            Err("capture prerequisites unavailable".into())
        } else {
            Ok(())
        };
    }
    let status = read("/state/status.json")?;
    if !capture
        && !entries
            .iter()
            .any(|e| e.state != State::Closed && ready(&status, e.tool))
    {
        return Ok(());
    }
    if !capture {
        hc(&["server", "start"])?;
    }
    let report = hc(&["ls", "--all", "--json"])?;
    let terminals = report["terminals"]
        .as_array()
        .ok_or("invalid Core report")?;
    let mut failed = false;
    for index in 0..entries.len() {
        if entries[index].state == State::Closed {
            continue;
        }
        if !ready(&status, entries[index].tool) {
            failed |= capture;
            continue;
        }
        if let Err(error) = reconcile_one(entries, index, capture, terminals) {
            eprintln!("record {index}: {error}");
            failed = true;
        }
    }
    save(entries)?;
    if failed {
        return Err("reconciliation needs review".into());
    }
    Ok(())
}

fn reconcile_one(
    entries: &mut [Entry],
    index: usize,
    capture: bool,
    terminals: &[Value],
) -> Result<()> {
    let e = &entries[index];

    let live = terminals
        .iter()
        .find(|t| t["name"] == e.name && t["state"] == "live");
    if let Some(row) = live {
        let address = row["address"].as_str().ok_or("missing Core address")?;
        let terminal = hc(&["get", address, "--json"])?;
        if !matches_terminal(e, &terminal) {
            return Err("terminal identity conflict".into());
        }
        if capture {
            entries[index].state = if observed(e, "running")? {
                State::Active
            } else {
                State::Closed
            };
        } else if e.state != State::Claimed {
            entries[index].state = State::Running;
        }
        return Ok(());
    }
    let last = terminals
        .iter()
        .filter(|t| t["name"] == e.name)
        .max_by_key(|t| {
            t["address"]
                .as_str()
                .and_then(|s| s.strip_prefix('t'))
                .and_then(|s| s.parse::<u64>().ok())
        });
    if last.is_some_and(|row| row["reason"] != "server_stop") {
        entries[index].state = State::Closed;
        return Ok(());
    }
    if capture {
        return Ok(());
    }
    if !matches!(e.state, State::Active | State::Running)
        || !observed(e, "interrupted")?
        || !e.cwd.is_dir()
        || e.cwd.canonicalize()? != e.cwd
        || !ready(&read("/state/status.json")?, e.tool)
        || !Path::new("/state/storage-ready").is_file()
    {
        return Ok(());
    }
    entries[index].state = State::Claimed;
    save(entries)?;
    let e = &entries[index];
    let [program, flag, id] = e.tool.command(&e.session_id);
    let launch = hc(&[
        "run",
        "--bg",
        "--name",
        &e.name,
        "--label",
        "manager=lab",
        "--cwd",
        e.cwd.to_str().ok_or("invalid cwd")?,
        "--",
        program,
        flag,
        id,
    ])?;
    let address = launch["address"].as_str().ok_or("missing launch address")?;
    if !matches_terminal(e, &hc(&["get", address, "--json"])?) {
        return Err("ambiguous launch, retained claim".into());
    }
    entries[index].state = State::Running;
    save(entries)
}

fn main() -> Result<()> {
    if std::env::var("HC_SESSION").as_deref() != Ok("ai-manager-lab")
        || fs::read_to_string("/lab/sentinel")? != "synthetic-only\n"
        || !Path::new("/lab/claude").is_file()
        || !Path::new("/lab/codex").is_file()
    {
        return Err("requires disposable lab".into());
    }
    let lock = File::create("/state/recovery.lock")?;
    lock.try_lock()?;
    let mut entries: Vec<Entry> = serde_json::from_reader(File::open("/state/active.json")?)?;
    validate(&entries)?;
    match std::env::args().nth(1).as_deref() {
        Some("capture") => reconcile(&mut entries, true),
        Some("recover") => reconcile(&mut entries, false),
        _ => Err("expected capture or recover".into()),
    }
}
