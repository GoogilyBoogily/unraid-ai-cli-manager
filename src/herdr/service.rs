use super::*;
use process::ProcessIdentity;
use std::io::BufRead;

fn socket(env: &Environment) -> PathBuf {
    control(env).join("core.sock")
}

pub(crate) fn running(env: &Environment) -> Result<Option<ProcessIdentity>> {
    let Some(bytes) = configuration::read_optional(&control(env).join("server.json"))? else {
        return Ok(None);
    };
    let id: ProcessIdentity = serde_json::from_slice(&bytes)?;
    if !process::alive(&id)? {
        return Ok(None);
    }
    let exe = fs::read_link(format!("/proc/{}/exe", id.identifier))
        .context("cannot verify Core process")?;
    if exe != package::executable(env) {
        return Err(CONFLICT);
    }
    Ok(Some(id))
}

pub(super) fn endpoint(env: &Environment, id: &ProcessIdentity) -> Result<UnixStream> {
    let path = socket(env);
    let meta = path.symlink_metadata().context("Core socket unavailable")?;
    if !meta.file_type().is_socket()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(CONFLICT);
    }
    let stream = UnixStream::connect(path).context("cannot reach managed Core")?;
    let peer = rustix::net::sockopt::socket_peercred(&stream)
        .map_err(io::Error::from)
        .context("cannot inspect Core peer")?;
    if peer.pid.as_raw_nonzero().get() as u32 != id.identifier
        || peer.uid != rustix::process::geteuid()
        || !process::alive(id)?
    {
        return Err(CONFLICT);
    }
    Ok(stream)
}

fn rpc(env: &Environment, id: &ProcessIdentity, method: &str, deadline: Instant) -> Result<Value> {
    call(env, id, method, json!({}), deadline)
}

pub(crate) fn call(
    env: &Environment,
    id: &ProcessIdentity,
    method: &str,
    params: Value,
    deadline: Instant,
) -> Result<Value> {
    let mut stream = endpoint(env, id)?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(TIMEOUT);
    }
    stream
        .set_read_timeout(Some(remaining))
        .context("cannot bound Core response")?;
    stream
        .set_write_timeout(Some(remaining))
        .context("cannot bound Core request")?;
    writeln!(
        stream,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
    )
    .context("cannot request Core operation")?;
    let mut raw = String::new();
    io::BufReader::new(stream.take(4 * 1024 * 1024))
        .read_line(&mut raw)
        .context("cannot read Core reply")?;
    let reply: Value = serde_json::from_str(&raw)?;
    if reply["id"] != 1 || reply["jsonrpc"] != "2.0" || !reply["result"].is_object() {
        return Err(CONFLICT);
    }
    Ok(reply["result"].clone())
}

pub(crate) fn require_idle(env: &Environment) -> Result<()> {
    if let Some(id) = running(env)?
        && rpc(
            env,
            &id,
            "server.status",
            Instant::now() + Duration::from_secs(1),
        )?["live"]
            != 0
    {
        return Err(BUSY);
    }
    Ok(())
}

pub(super) fn check_link(env: &Environment) -> Result<()> {
    let path = env.path(LINK);
    if tools::entry_exists(&path)?
        && path.read_link().ok() != Some(env.path("/usr/local/sbin/ai-cli-manager"))
    {
        return Err(CONFLICT);
    }
    for name in [
        "/usr/local/bin/herdr-core",
        "/usr/bin/herdr-core",
        "/bin/herdr-core",
    ] {
        if tools::entry_exists(&env.path(name))? {
            return Err(CONFLICT);
        }
    }
    Ok(())
}

pub(super) fn link(env: &Environment) -> Result<()> {
    check_link(env)?;
    let link = env.path(LINK);
    if !tools::entry_exists(&link)? {
        private_directory(link.parent().expect("launcher parent"))?;
        std::os::unix::fs::symlink(env.path("/usr/local/sbin/ai-cli-manager"), link)
            .context("cannot register Core connector")?;
    }
    Ok(())
}

pub(super) fn unlink(env: &Environment) -> Result<()> {
    let link = env.path(LINK);
    if link.read_link().ok() == Some(env.path("/usr/local/sbin/ai-cli-manager")) {
        fs::remove_file(link).context("cannot retire managed connector")?;
    }
    Ok(())
}

// io::copy can splice in both directions on Linux. With SSH pipes, a
// pending socket read can hold the output pipe while sshd waits to read
// it, preventing sshd from forwarding the next request.
fn relay(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    let mut buffer = [0; 32 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                to.write_all(&buffer[..n])?;
                to.flush()?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

pub(crate) fn connect(env: &Environment) -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args != ["connect"] && args != ["connect", "--session", "aim"] {
        return Err(CONFLICT);
    }
    let lock = jobs::lock_file(&control(env).join("service.lock"))?;
    if env.stopping() || !env.settings()?.herdr_enabled || !storage::available(env, STORE)? {
        return Err(STOPPING);
    }
    let mut stream = endpoint(env, &running(env)?.ok_or(CONFLICT)?)?;
    drop(lock);
    let mut input = stream.try_clone().context("cannot open Core stream")?;
    thread::Builder::new()
        .spawn(move || {
            if relay(io::stdin().lock(), &mut input).is_err() {
                std::process::exit(1);
            }
            let _ = input.shutdown(std::net::Shutdown::Write);
        })
        .context("cannot start Core input relay")?;
    relay(&mut stream, io::stdout().lock()).context("Core connection closed")
}

pub(super) fn start(env: &Environment) -> Result<std::process::Child> {
    let base = control(env);
    let live = base.join("live");
    if let Ok(stream) = UnixStream::connect(socket(env)) {
        drop(stream);
        return Err(CONFLICT);
    }
    let mut child = Command::new(package::executable(env))
        .arg("serve")
        .env_clear()
        .env("HOME", env.path("/root"))
        .env("SHELL", "/bin/bash")
        .env("USER", "root")
        .env("LOGNAME", "root")
        .env(
            "PATH",
            "/root/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .env("HC_SESSION", "aim")
        .env("HC_SOCKET", socket(env))
        .env("XDG_CONFIG_HOME", live.join("config"))
        .env("XDG_STATE_HOME", live.join("state"))
        .current_dir(env.path("/root"))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot launch Core")?;
    if let Err(error) =
        process::identity(child.id()).and_then(|id| write_json(&base.join("server.json"), &id))
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

pub(super) fn wait_ready(env: &Environment, child: &mut std::process::Child) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if env.stopping() {
            return Err(STOPPING);
        }
        if child.try_wait().context("cannot check Core")?.is_some() {
            return Err(CONFLICT);
        }
        if socket(env).exists()
            && let Some(id) = running(env)?
            && endpoint(env, &id).is_ok()
        {
            let report = rpc(env, &id, "server.status", deadline)?;
            if report["pid"] != child.id() || report["version"] != VERSION {
                return Err(CONFLICT);
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(TIMEOUT)
}

pub(super) fn stop_process(env: &Environment, deadline: Instant) -> Result<()> {
    let Some(id) = running(env)? else {
        return Ok(());
    };
    let reply = rpc(env, &id, "server.stop", deadline);
    while process::alive(&id)? {
        if Instant::now() >= deadline {
            return Err(TIMEOUT);
        }
        thread::sleep(Duration::from_millis(10));
    }
    if let Ok(reply) = reply
        && reply["stopped"] != true
    {
        return Err(CONFLICT);
    }
    Ok(())
}

pub(super) fn stop(env: &Environment, deadline: Instant) -> Result<()> {
    let base = control(env);
    if !tools::entry_exists(&base.join("server.json"))? {
        return Ok(());
    }
    stop_process(env, deadline)?;
    if Instant::now() >= deadline {
        return Err(TIMEOUT);
    }
    for entry in fs::read_dir(&base).context("cannot inspect Core runtime")? {
        let path = entry.context("cannot inspect Core endpoints")?.path();
        if path.extension().is_some_and(|ext| ext == "sock") && UnixStream::connect(&path).is_ok() {
            return Err(BUSY);
        }
    }
    let lease = StorageLease::open(env, STORE, false, false)?;
    state::save(&base.join("live"), &lease.root())?;
    state::retire(&base)?;
    fs::remove_file(base.join("server.json")).context("cannot retire Core identity")?;
    unlink(env)
}
