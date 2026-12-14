use crate::{
    configuration::read_optional,
    credentials,
    domain::{Context, ManagerError, Operation, Result, Tool},
    environment::{self, Environment},
    generations::StorageLease,
    jobs, process, tools,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::unix::process::CommandExt,
    process::Command,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub(crate) const STORE: &str = "/mnt/user/appdata/ai-cli-manager-providers";
const INVALID: ManagerError = ManagerError::Rejected(
    "invalid_provider",
    "check the provider, endpoint, agent and model",
);
const UNAVAILABLE: ManagerError = ManagerError::Rejected(
    "provider_unavailable",
    "check the model endpoint, protocol and assigned credential",
);
const CONFLICT: ManagerError = ManagerError::Rejected(
    "provider_conflict",
    "remove assignments before changing a provider endpoint or protocol",
);

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Api {
    Anthropic,
    Responses,
    Chat,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Provider {
    api: Api,
    endpoint: String,
    model: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    provider: String,
    model: Option<String>,
    secret: Option<Vec<u8>>,
    encrypted: bool,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Registry {
    providers: BTreeMap<String, Provider>,
    agents: BTreeMap<String, Assignment>,
}
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List,
    Save {
        name: String,
        api: Api,
        endpoint: String,
        model: String,
    },
    Remove {
        name: String,
    },
    Assign {
        tool: Tool,
        provider: String,
        endpoint: String,
        api: Api,
        model: Option<String>,
        key: Option<String>,
        encrypted: bool,
        confirm: bool,
    },
    Disconnect {
        tool: Tool,
        confirm: bool,
    },
    Test {
        tool: Tool,
    },
}
fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn model(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
        && !value.contains("..")
}
fn endpoint(value: &str) -> bool {
    let secure = value.starts_with("https://");
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    let mut parts = rest.split('/');
    let authority = parts.next().unwrap_or_default();
    let host = if let Some((host, port)) = authority.split_once(':') {
        if !port.parse::<u16>().is_ok_and(|p| p > 0) {
            return false;
        }
        host
    } else {
        authority
    };
    let local = host == "localhost"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback() || ip.is_private());
    value.len() <= 512
        && (secure || local)
        && !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && parts.all(|s| identifier(s) || (model(s) && !s.contains(':')))
}
fn supported(tool: Tool, api: Api) -> bool {
    matches!(
        (tool, api),
        (Tool::Claude, Api::Anthropic)
            | (Tool::Codex, Api::Responses)
            | (Tool::Opencode, Api::Chat | Api::Responses)
            | (Tool::Pi, _)
    )
}
fn valid_key(bytes: &[u8]) -> bool {
    (1..=4096).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-+=/".contains(b))
}
fn aad(tool: Tool, name: &str, provider: &Provider) -> String {
    format!(
        "provider-v1/{}/{name}/{}/{}",
        tool.name(),
        provider.api as u8,
        provider.endpoint
    )
}
impl Registry {
    fn load(store: &StorageLease) -> Result<Self> {
        let path = store.root().join("providers.json");
        if path.is_symlink() {
            return Err(INVALID);
        }
        let registry: Self = match read_optional(&path)? {
            None => Self::default(),
            Some(bytes) => serde_json::from_slice(&Zeroizing::new(bytes))?,
        };
        if registry.providers.len() > 64
            || registry
                .providers
                .iter()
                .any(|(name, p)| !identifier(name) || !endpoint(&p.endpoint) || !model(&p.model))
        {
            return Err(INVALID);
        }
        for (name, a) in &registry.agents {
            let tool = Tool::ALL
                .into_iter()
                .find(|t| t.name() == name)
                .ok_or(INVALID)?;
            let p = registry.providers.get(&a.provider).ok_or(INVALID)?;
            if !supported(tool, p.api)
                || a.model.as_deref().is_some_and(|m| !model(m))
                || a.secret
                    .as_ref()
                    .is_some_and(|s| s.len() > 4124 || !p.endpoint.starts_with("https://"))
                || a.encrypted && a.secret.is_none()
            {
                return Err(INVALID);
            }
        }
        Ok(registry)
    }
    fn summary(&self) -> Value {
        let mut agents = serde_json::Map::new();
        for (tool, a) in &self.agents {
            agents.insert(tool.clone(),json!({"provider":a.provider,"model":a.model,"has_key":a.secret.is_some(),"encrypted":a.encrypted}));
        }
        json!({"providers":self.providers,"agents":agents})
    }
    fn resolve(&self, env: &Environment, tool: Tool) -> Result<Resolved<'_>> {
        let a = self.agents.get(tool.name()).ok_or(INVALID)?;
        let provider = self.providers.get(&a.provider).ok_or(INVALID)?;
        let secret = match &a.secret {
            None => None,
            Some(bytes) => {
                let key = if a.encrypted {
                    credentials::open(env, &aad(tool, &a.provider, provider), bytes)?
                } else {
                    Zeroizing::new(bytes.clone())
                };
                if !valid_key(&key) {
                    return Err(INVALID);
                }
                Some(key)
            }
        };
        Ok(Resolved {
            provider,
            model: a.model.as_ref().unwrap_or(&provider.model),
            secret,
        })
    }
}
impl Drop for Assignment {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.secret.zeroize();
    }
}
struct Resolved<'a> {
    provider: &'a Provider,
    model: &'a str,
    secret: Option<Zeroizing<Vec<u8>>>,
}
impl Resolved<'_> {
    fn test(&self, env: &Environment) -> Result<Value> {
        let mut headers = tempfile::NamedTempFile::new_in(env.path("/root"))
            .context("cannot isolate provider headers")?;
        let anthropic = self.provider.api == Api::Anthropic;
        if anthropic {
            headers
                .write_all(b"anthropic-version: 2023-06-01\n")
                .context("cannot stage request")?;
        }
        if let Some(key) = &self.secret {
            let prefix: &[u8] = if anthropic {
                b"x-api-key: "
            } else {
                b"Authorization: Bearer "
            };
            headers
                .write_all(prefix)
                .and_then(|_| headers.write_all(key))
                .context("cannot stage private provider request")?;
        }
        let suffix = if anthropic && !self.provider.endpoint.ends_with("/v1") {
            "/v1/models"
        } else {
            "/models"
        };
        let url = format!("{}{suffix}", self.provider.endpoint);
        let output = process::run_path(
            env,
            &env.program("curl")?,
            &[
                "--disable",
                "--silent",
                "--fail",
                "--globoff",
                "--noproxy",
                "*",
                "--proto",
                "=http,https",
                "--max-time",
                "5",
                "--max-filesize",
                "1048576",
                "--header",
                &format!("@{}", headers.path().display()),
                "--write-out",
                "%{http_code}",
                &url,
            ]
            .map(Into::into),
            Instant::now() + Duration::from_secs(8),
            None,
            Some(&env.path("/root")),
        )?;
        let body = Zeroizing::new(output.stdout);
        let data = body
            .strip_suffix(b"200")
            .filter(|_| output.success)
            .ok_or(UNAVAILABLE)?;
        #[derive(Deserialize)]
        struct Model {
            id: String,
        }
        #[derive(Deserialize)]
        struct Models {
            data: Vec<Model>,
        }
        let mut models = serde_json::from_slice::<Models>(data)
            .map_err(|_| UNAVAILABLE)?
            .data
            .into_iter()
            .map(|m| m.id)
            .filter(|id| {
                model(id)
                    && self
                        .secret
                        .as_ref()
                        .is_none_or(|s| !id.as_bytes().windows(s.len()).any(|v| v == s.as_slice()))
            })
            .take(512)
            .collect::<Vec<_>>();
        models.sort();
        models.dedup();
        Ok(json!({"connected":true,"listed":models.iter().any(|m|m==self.model),"models":models}))
    }
}

pub(crate) fn request(env: &Environment) -> Result<Value> {
    let mut input = Zeroizing::new(Vec::new());
    std::io::stdin()
        .take(16385)
        .read_to_end(&mut input)
        .context("cannot read provider request")?;
    if input.len() > 16384 {
        return Err(INVALID);
    }
    let req: Request = serde_json::from_slice(&input)?;
    let _lock = jobs::lock_file(&env.path("/run/ai-cli-manager/providers.lock"))?;
    if env.stopping() {
        return Err(UNAVAILABLE);
    }
    let parent = crate::storage::parent(env, STORE)?;
    let exists =
        tools::entry_exists(&crate::storage::anchor(&parent).join("ai-cli-manager-providers"))?;
    if matches!(req, Request::List) && !exists {
        return Ok(Registry::default().summary());
    }
    let store = StorageLease::open(
        env,
        STORE,
        !exists && matches!(req, Request::Save { .. }),
        true,
    )?;
    let mut registry = Registry::load(&store)?;
    match req {
        Request::List => return Ok(registry.summary()),
        Request::Test { tool } => return registry.resolve(env, tool)?.test(env),
        Request::Save {
            name,
            api,
            endpoint: url,
            model: default,
        } => {
            if !identifier(&name)
                || !model(&default)
                || !endpoint(&url)
                || registry.providers.len() >= 64 && !registry.providers.contains_key(&name)
            {
                return Err(INVALID);
            }
            if registry.agents.values().any(|a| a.provider == name)
                && registry
                    .providers
                    .get(&name)
                    .is_some_and(|old| old.endpoint != url || old.api != api)
            {
                return Err(CONFLICT);
            }
            registry.providers.insert(
                name,
                Provider {
                    endpoint: url,
                    model: default,
                    api,
                },
            );
        }
        Request::Remove { name } => {
            if registry.agents.values().any(|a| a.provider == name) {
                return Err(CONFLICT);
            }
            registry.providers.remove(&name).ok_or(INVALID)?;
        }
        Request::Assign {
            tool,
            provider,
            endpoint,
            api,
            model: override_model,
            key,
            encrypted,
            confirm: true,
        } => {
            let key = key.map(|s| Zeroizing::new(s.into_bytes()));
            let p = registry.providers.get(&provider).ok_or(INVALID)?;
            if p.endpoint != endpoint
                || p.api != api
                || !supported(tool, p.api)
                || override_model.as_deref().is_some_and(|v| !model(v))
                || (tool == Tool::Claude
                    && p.endpoint == "https://api.anthropic.com"
                    && key.is_none())
                || encrypted && key.is_none()
            {
                return Err(INVALID);
            }
            let secret = match key {
                Some(value) => {
                    if !valid_key(&value) || !p.endpoint.starts_with("https://") {
                        return Err(INVALID);
                    }
                    Some(if encrypted {
                        credentials::seal(env, &aad(tool, &provider, p), &value)?
                    } else {
                        value.to_vec()
                    })
                }
                None => None,
            };
            registry.agents.insert(
                tool.name().into(),
                Assignment {
                    provider,
                    model: override_model,
                    secret,
                    encrypted,
                },
            );
        }
        Request::Disconnect {
            tool,
            confirm: true,
        } => {
            registry.agents.remove(tool.name()).ok_or(INVALID)?;
        }
        _ => return Err(INVALID),
    }
    let bytes = Zeroizing::new(serde_json::to_vec(&registry)?);
    environment::replace_bytes(&store.root().join("providers.json"), &bytes)?;
    Ok(registry.summary())
}

fn agent(env: &Environment, tool: Tool) -> Result<Command> {
    let settings = env.settings()?;
    if env.stopping() || !settings.tool(tool).enabled || !env.path(tool.marker()).is_file() {
        return Err(ManagerError::Rejected(
            "not_ready",
            "initialize and enable the agent before launch",
        ));
    }
    let selected = tools::inspect_live(env, tool)?;
    let mut cmd = Command::new(if tool.wrapped() {
        env.path(tool.launcher())
    } else {
        env.path("/root").join(selected.relative_executable)
    });
    cmd.env("HOME", env.path("/root"))
        .env("DISABLE_AUTOUPDATER", "1");
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "OPENAI_API_KEY",
        "OPENAI_BASE_URL",
        "CODEX_API_KEY",
        "OPENCODE_CONFIG_CONTENT",
        "OPENCODE_CONFIG",
        "OPENCODE_CONFIG_DIR",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "AIM_PROVIDER_KEY",
    ] {
        cmd.env_remove(name);
    }

    Ok(cmd)
}
pub(crate) fn launch(env: &Environment, tool: Tool) -> Result<Value> {
    let mut cmd = agent(env, tool)?;
    cmd.env("AIM_PROVIDER_SESSION", "1");
    {
        let lease = StorageLease::open(env, STORE, false, false)?;
        let registry = Registry::load(&lease)?;
        let assigned = registry.resolve(env, tool)?;
        let p = assigned.provider;
        let model = assigned.model;
        let key = assigned
            .secret
            .as_ref()
            .map(|k| std::str::from_utf8(k).map_err(|_| INVALID))
            .transpose()?
            .unwrap_or("local");
        match tool {
            Tool::Claude => {
                if p.endpoint != "https://api.anthropic.com"
                    && tools::entry_exists(&env.path("/root/.claude/.credentials.json"))?
                {
                    return Err(ManagerError::Rejected(
                        "provider_conflict",
                        "use a separate Claude profile for custom endpoints while signed in",
                    ));
                }
                cmd.env("ANTHROPIC_BASE_URL", &p.endpoint)
                    .env("ANTHROPIC_API_KEY", key)
                    .env("ANTHROPIC_MODEL", model);
            }
            Tool::Codex => {
                let provider = format!(
                    "model_providers.aim={{name=\"Managed\",base_url=\"{}\",env_key=\"AIM_PROVIDER_KEY\",wire_api=\"responses\"}}",
                    p.endpoint
                );
                cmd.env("AIM_PROVIDER_KEY", key).args([
                    "-c",
                    &provider,
                    "-c",
                    "model_provider=\"aim\"",
                    "--model",
                    model,
                ]);
            }
            Tool::Opencode => {
                let package = if p.api == Api::Responses {
                    "@opencode/ai/providers/openai-compatible/responses"
                } else {
                    "@opencode/ai/providers/openai-compatible"
                };
                let config = json!({"model":format!("aim/{model}"),"providers":{"aim":{"name":"Managed","env":["AIM_PROVIDER_KEY"],"package":package,"settings":{"baseURL":p.endpoint},"models":{(model):{"name":model}}}}});
                cmd.env("AIM_PROVIDER_KEY", key)
                    .env("OPENCODE_CONFIG_CONTENT", config.to_string());
            }
            Tool::Pi => {
                let api = match p.api {
                    Api::Chat => "openai-completions",
                    Api::Responses => "openai-responses",
                    Api::Anthropic => "anthropic-messages",
                };
                let path = env.path("/run/ai-cli-manager/provider.ts");
                environment::write_bytes(&path, include_bytes!("hooks/provider.ts"))?;
                cmd.env("AIM_PROVIDER_KEY", key)
                    .env("AIM_ENDPOINT", &p.endpoint)
                    .env("AIM_MODEL", model)
                    .env("AIM_API", api)
                    .arg("--extension")
                    .arg(path)
                    .args(["--provider", "aim", "--model", model]);
            }
        }
    }
    Err(ManagerError::Io {
        context: "cannot start assigned agent",
        source: cmd.exec(),
    })
}

pub(crate) fn authenticate(
    env: &Environment,
    tool: Tool,
    logout: bool,
    provider: Option<String>,
) -> Result<Value> {
    let mut cmd = agent(env, tool)?;
    cmd.env("AIM_AUTH_SESSION", "1");
    let action = if logout { "logout" } else { "login" };
    if provider.is_some() && tool != Tool::Pi {
        return Err(INVALID);
    }
    match tool {
        Tool::Pi => {
            let id = provider.filter(|id| identifier(id)).ok_or(INVALID)?;
            cmd.args(["auth", action, &id]);
            if !logout {
                cmd.arg("--no-browser");
            }
        }
        Tool::Codex => {
            cmd.arg(action);
            if !logout {
                cmd.arg("--device-auth");
            }
        }
        Tool::Claude | Tool::Opencode => {
            cmd.args(["auth", action]);
        }
    }
    let lock = jobs::lock_file(&env.path(tool.lock()))?;
    let _auth =
        jobs::lock_file(&env.path(format!("/run/ai-cli-manager/{}-auth.lock", tool.name())))?;
    {
        let storage = StorageLease::acquire(env, tool, false)?;
        if env.settings()?.tool(tool).encrypt_credentials {
            credentials::cipher(env)?;
        }
        credentials::revoke(&storage.root())?;
    }
    drop(lock);
    let status = cmd.status().context("cannot start native sign-in")?;
    drop(_auth);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let receipt = loop {
        match jobs::submit(env, tool, Operation::Backup, false, 600_000) {
            Err(ManagerError::Rejected("busy", _)) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
            result => break result?,
        }
    };
    if !status.success() {
        return Err(ManagerError::Rejected(
            "authentication_failed",
            "native authorization failed; check terminal and save status",
        ));
    }
    Ok(receipt)
}
