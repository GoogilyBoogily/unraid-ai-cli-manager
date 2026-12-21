use crate::{
    domain::{Context, ManagerError, Result, Settings, Tool},
    environment::{Environment, write_bytes, write_json},
    jobs,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ManagerError::Io {
            context: "cannot read manager-controlled file",
            source,
        }),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) enum PolicyFile {
    PiExtension,
    OpenCodePlugin,
    ClaudeSettings,
    CodexConfiguration,
    CodexHooks,
    CodexRequirements,
    CodexSelection,
    DaemonSelection,
    DaemonSettings,
}
impl PolicyFile {
    pub(crate) fn validate_hook_path(self, environment: &Environment) -> Result<()> {
        if matches!(self, Self::CodexRequirements | Self::CodexHooks)
            && self.path(environment).ancestors().any(Path::is_symlink)
        {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "cannot edit linked Codex hook configuration",
            ));
        }
        Ok(())
    }

    pub(crate) fn extension(self) -> Option<&'static [u8]> {
        match self {
            Self::PiExtension => Some(include_bytes!("hooks/pi.ts")),
            Self::OpenCodePlugin => Some(include_bytes!("hooks/opencode.ts")),
            _ => None,
        }
    }
    pub(crate) fn path(self, environment: &Environment) -> PathBuf {
        environment.path(match self {
            Self::PiExtension => "/root/.pi/agent/extensions/ai-cli-manager.ts",
            Self::OpenCodePlugin => {
                "/root/.opencode-managed/config/opencode/plugins/ai-cli-manager/tui.ts"
            }
            Self::ClaudeSettings => "/root/.claude/settings.json",
            Self::CodexHooks => "/root/.codex/hooks.json",
            Self::CodexConfiguration => "/root/.codex/config.toml",
            Self::CodexRequirements => "/etc/codex/requirements.toml",
            Self::CodexSelection => "/root/.codex/packages/standalone/auto-update-version",
            Self::DaemonSettings => "/root/.codex/app-server-daemon/settings.json",
            Self::DaemonSelection => "/root/.codex/packages/app-server-daemon/auto-update-version",
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PolicyChange {
    file: PolicyFile,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

impl PolicyChange {
    pub(crate) fn new(file: PolicyFile, before: Option<Vec<u8>>, after: Vec<u8>) -> Self {
        Self {
            file,
            before,
            after,
        }
    }
}

fn disable_daemon_updates(before: Option<&[u8]>) -> Result<Vec<u8>> {
    let invalid = || {
        ManagerError::Rejected(
            "invalid_settings",
            "review Codex app-server-daemon/settings.json before managing automatic updates",
        )
    };
    let mut document: Value = serde_json::from_slice(before.unwrap_or(b"{}"))?;
    let settings = document.as_object_mut().ok_or_else(invalid)?;
    if settings
        .get("shutdownGraceSeconds")
        .is_some_and(|v| !matches!(v.as_u64(), Some(0..=300)))
        || settings
            .get("remoteControlEnabled")
            .is_some_and(|v| !v.is_boolean())
        || settings.get("featureOverrides").is_some_and(|v| {
            !v.as_object()
                .is_some_and(|features| features.values().all(Value::is_boolean))
        })
    {
        return Err(invalid());
    }
    let updater = settings
        .entry("updater")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(invalid)?;
    if updater
        .get("updateIntervalMinutes")
        .is_some_and(|v| !matches!(v.as_u64(), Some(1..=4_294_967_295)))
        || updater
            .get("autoUpdateEnabled")
            .is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid());
    }
    if let Some(bytes) = before
        && updater.get("autoUpdateEnabled") == Some(&Value::Bool(false))
    {
        return Ok(bytes.to_vec());
    }
    updater.insert("autoUpdateEnabled".into(), Value::Bool(false));
    Ok(serde_json::to_vec_pretty(&document)?)
}

fn daemon_lock(environment: &Environment, changes: &[PolicyChange]) -> Result<Option<fs::File>> {
    if !changes.iter().any(|change| {
        matches!(change.file, PolicyFile::DaemonSettings)
            && change.before.as_deref() != Some(&change.after)
    }) {
        return Ok(None);
    }
    let directory = environment.path("/root/.codex/app-server-daemon");
    crate::environment::private_directory(&directory)?;
    jobs::lock_file(&directory.join("daemon.lock")).map(Some)
}

pub(crate) fn plan_policy(
    environment: &Environment,
    tool: Tool,
    fresh_host_opt_in: bool,
    enabled: bool,
) -> Result<Vec<PolicyChange>> {
    let files = tool.adapter().policy;
    let mut changes = Vec::new();
    for file in files {
        file.validate_hook_path(environment)?;
        let path = file.path(environment);
        if file.extension().is_some() && path.ancestors().any(Path::is_symlink) {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "extension path contains a symlink",
            ));
        }
        if matches!(file, PolicyFile::DaemonSettings) && path.parent().is_some_and(Path::is_symlink)
        {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "Codex daemon settings directory cannot be a link",
            ));
        }
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(ManagerError::Rejected(
                    "needs_attention",
                    "policy configuration is an externally managed symlink",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(ManagerError::Io {
                    context: "cannot inspect policy configuration",
                    source,
                });
            }
        }
        let before = read_optional(&path)?;
        let after = match file {
            PolicyFile::OpenCodePlugin | PolicyFile::PiExtension => {
                let content = file.extension().expect("extension policy");
                if before.as_deref().is_some_and(|v| v != content) {
                    return Err(ManagerError::Rejected(
                        "policy_conflict",
                        "manager extension conflicts with an existing file",
                    ));
                }
                content.to_vec()
            }
            PolicyFile::DaemonSettings => disable_daemon_updates(before.as_deref())?,
            PolicyFile::CodexHooks => {
                let Some(bytes) = &before else {
                    continue;
                };
                let Some(after) = crate::hooks::codex::legacy(bytes)? else {
                    continue;
                };
                after
            }
            PolicyFile::ClaudeSettings => {
                let mut document: Value = match &before {
                    Some(bytes) => serde_json::from_slice(bytes)?,
                    None => json!({}),
                };
                crate::hooks::install(&mut document, tool)?;
                let object = document.as_object_mut().ok_or(ManagerError::Rejected(
                    "invalid_settings",
                    "Claude settings must be an object",
                ))?;
                let environment_values = object
                    .entry("env")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or(ManagerError::Rejected(
                        "invalid_settings",
                        "Claude env settings must be an object",
                    ))?;
                environment_values.insert("DISABLE_AUTOUPDATER".to_owned(), json!("1"));
                serde_json::to_vec_pretty(&document)?
            }
            PolicyFile::CodexConfiguration | PolicyFile::CodexRequirements => {
                let text = match &before {
                    Some(bytes) => std::str::from_utf8(bytes).map_err(|_| {
                        ManagerError::Rejected(
                            "invalid_settings",
                            "Codex configuration is not UTF-8",
                        )
                    })?,
                    None => "",
                };
                let mut document: toml_edit::DocumentMut = text.parse()?;
                let features = if matches!(file, PolicyFile::CodexRequirements)
                    && document.contains_key("feature_requirements")
                {
                    if document.contains_key("features") {
                        return Err(ManagerError::Rejected(
                            "invalid_settings",
                            "Codex requirements contain two feature tables",
                        ));
                    }
                    "feature_requirements"
                } else {
                    "features"
                };
                if document
                    .get(features)
                    .is_some_and(|item| !item.is_table_like())
                {
                    return Err(ManagerError::Rejected(
                        "invalid_settings",
                        "Codex features must be a table",
                    ));
                }
                if matches!(file, PolicyFile::CodexRequirements) {
                    crate::hooks::codex::reconcile(&mut document, enabled)?;
                }
                document["check_for_update_on_startup"] = toml_edit::value(false);
                document[features]["in_app_updates"] = toml_edit::value(false);
                if matches!(file, PolicyFile::CodexConfiguration) && fresh_host_opt_in {
                    document["sandbox_mode"] = toml_edit::value("danger-full-access");
                    document["approval_policy"] = toml_edit::value("on-request");
                }
                document.to_string().into_bytes()
            }
            PolicyFile::CodexSelection | PolicyFile::DaemonSelection => {
                if before.is_none() {
                    continue;
                }
                Vec::new()
            }
        };
        changes.push(PolicyChange {
            file: *file,
            before,
            after,
        });
    }
    Ok(changes)
}

pub(crate) fn apply_policy(environment: &Environment, changes: &[PolicyChange]) -> Result<()> {
    let _lock = daemon_lock(environment, changes)?;
    for change in changes {
        change.file.validate_hook_path(environment)?;
        let path = change.file.path(environment);
        if read_optional(&path)? != change.before {
            return Err(ManagerError::Rejected(
                "policy_conflict",
                "configuration changed before policy application",
            ));
        }
        if change.before.as_deref() != Some(&change.after) {
            if change.file.extension().is_some() && change.after.is_empty() {
                fs::remove_file(&path).context("cannot remove owned agent extension")?;
            } else {
                write_bytes(&path, &change.after)?;
            }
        }
    }
    Ok(())
}
pub(crate) fn rollback_policy(environment: &Environment, changes: &[PolicyChange]) -> Result<()> {
    // A concurrent edit to one file must not strand an earlier managed hook.
    let mut result = Ok(());
    for change in changes.iter().rev() {
        result = result.and(rollback_change(environment, change));
    }
    result
}

fn rollback_change(environment: &Environment, change: &PolicyChange) -> Result<()> {
    if change.before.as_deref() == Some(&change.after) {
        return Ok(());
    }
    change.file.validate_hook_path(environment)?;
    let path = change.file.path(environment);
    let current = read_optional(&path)?;
    if current == change.before {
        return Ok(());
    }
    let _lock = daemon_lock(environment, std::slice::from_ref(change))?;
    let expected = if change.file.extension().is_some() && change.after.is_empty() {
        None
    } else {
        Some(change.after.as_slice())
    };
    if current.as_deref() != expected || read_optional(&path)? != current {
        return Err(ManagerError::Rejected(
            "policy_conflict",
            "policy rollback would overwrite concurrent configuration edits",
        ));
    }
    match &change.before {
        Some(bytes) => write_bytes(&path, bytes)?,
        None => fs::remove_file(&path)
            .context("cannot remove manager-created policy file during rollback")?,
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingsChange {
    closed_session_days: Option<u16>,
    diagnostics: Option<crate::diagnostics::Preferences>,
    storage_reserve_mib: Option<u32>,
    ram_reserve_mib: Option<u32>,
    ram_reserve_percent: Option<u32>,
    upstream_enabled: Option<bool>,
    release_policy: Option<crate::domain::ReleasePolicy>,
    defer_while_active: Option<bool>,
    allow_root_recovery: Option<bool>,
    pub(crate) encrypt_credentials: Option<bool>,
    save_profile: Option<crate::domain::SaveProfile>,
    inherit_profile: Option<bool>,
    pub(crate) tool: Option<Tool>,
    pub(crate) enabled: Option<bool>,
    pub(crate) automatic_updates: Option<bool>,
    pub(crate) backup_interval_minutes: Option<u16>,
}

// Called only with the Codex tool lock held. A cold restore owns installation
// until the live state has a regular boot marker.
pub(crate) fn reconcile_live_codex_hooks(
    environment: &Environment,
    enabled: bool,
) -> Result<Vec<PolicyChange>> {
    if enabled {
        let marker = environment.path(Tool::Codex.marker());
        if !crate::tools::entry_exists(&marker)? {
            return Ok(Vec::new());
        }
        if !marker
            .symlink_metadata()
            .context("cannot inspect Codex restore marker")?
            .is_file()
        {
            return Err(ManagerError::Rejected(
                "needs_attention",
                "expected a regular Codex restore marker before enabling hooks",
            ));
        }
    }
    let changes = crate::hooks::codex_changes(environment, enabled)?;
    apply_policy(environment, &changes)
        .map_err(|error| error.after_rollback(rollback_policy(environment, &changes)))?;
    Ok(changes)
}

pub(crate) fn save_settings(environment: &Environment, change: SettingsChange) -> Result<()> {
    let _admission = jobs::lock_file(&environment.path("/run/ai-cli-manager/admission.lock"))?;
    if environment.stopping() {
        return Err(ManagerError::Rejected(
            "stopping",
            "settings cannot change during shutdown",
        ));
    }
    if let Some(tool) = change.tool
        && jobs::active(environment, tool)?
    {
        return Err(ManagerError::Rejected(
            "busy",
            "wait for the tool job before changing its settings",
        ));
    }
    let _lock = jobs::lock_file(&environment.path("/run/ai-cli-manager/settings.lock"))?;
    let before = environment.settings()?;
    if change.allow_root_recovery == Some(true) && change.tool.is_some() {
        crate::herdr::require_ready(environment, before.herdr_enabled)?;
    }
    let mut settings = before.clone();
    if let Some(days) = change.closed_session_days {
        if change.tool.is_some() {
            return Err(ManagerError::Rejected(
                "invalid_settings",
                "session retention is global",
            ));
        }
        settings.closed_session_days = days;
    }
    if let Some(preferences) = change.diagnostics {
        if change.tool.is_some() {
            return Err(ManagerError::Rejected(
                "invalid_settings",
                "diagnostics are global",
            ));
        }
        settings.diagnostics = preferences;
    }
    if change.inherit_profile == Some(true) {
        let tool = change
            .tool
            .filter(|_| change.save_profile.is_none())
            .ok_or(ManagerError::Rejected(
                "invalid_settings",
                "select one agent to inherit the global profile",
            ))?;
        settings.tool_mut(tool).save_profile = None;
    }
    if let Some(profile) = change.save_profile {
        if let Some(tool) = change.tool {
            settings.tool_mut(tool).save_profile = Some(profile);
        } else {
            settings.save_profile = profile;
        }
    }
    if let Some(interval) = change.backup_interval_minutes {
        settings.backup_interval_minutes = interval;
    }
    if let Some(tool) = change.tool {
        let selected = settings.tool_mut(tool);
        if let Some(value) = change.storage_reserve_mib {
            selected.storage_reserve_mib = value;
        }
        if let Some(value) = change.ram_reserve_mib {
            selected.ram_reserve_mib = value;
        }
        if let Some(value) = change.ram_reserve_percent {
            selected.ram_reserve_percent = value;
        }
        if let Some(enabled) = change.upstream_enabled {
            selected.upstream_enabled = enabled;
        }
        if let Some(policy) = change.release_policy {
            selected.release_policy = policy;
        }
        if let Some(enabled) = change.encrypt_credentials {
            if enabled {
                crate::credentials::cipher(environment)?;
            }
            selected.encrypt_credentials = enabled;
        }
        if let Some(defer) = change.defer_while_active {
            selected.defer_while_active = defer;
        }
        if let Some(enabled) = change.enabled {
            selected.enabled = enabled;
        }
        if let Some(consent) = change.allow_root_recovery {
            if consent && (!selected.enabled || !selected.initialized) {
                return Err(ManagerError::Rejected(
                    "agent_not_ready",
                    "initialize and enable the agent before allowing automatic recovery",
                ));
            }
            selected.allow_root_recovery = consent;
        }
        if let Some(automatic) = change.automatic_updates {
            selected.automatic_updates = automatic;
        }
    } else if change.enabled.is_some()
        || change.automatic_updates.is_some()
        || change.storage_reserve_mib.is_some()
        || change.ram_reserve_mib.is_some()
        || change.ram_reserve_percent.is_some()
        || change.upstream_enabled.is_some()
        || change.release_policy.is_some()
        || change.defer_while_active.is_some()
        || change.allow_root_recovery.is_some()
        || change.encrypt_credentials.is_some()
    {
        return Err(ManagerError::Rejected(
            "invalid_settings",
            "select a tool before changing tool settings",
        ));
    }
    settings.validate()?;
    let toggle_codex = settings.tool(Tool::Codex).enabled != before.tool(Tool::Codex).enabled;
    let _codex_lock = toggle_codex
        .then(|| jobs::lock_file(&environment.path(Tool::Codex.lock())))
        .transpose()?;
    let mut hooks = Vec::new();
    if toggle_codex {
        if crate::migration::recovery_required(environment, Tool::Codex)? {
            return Err(ManagerError::Rejected(
                "migration_recovery_required",
                "recover the interrupted migration before changing Codex management",
            ));
        }
        hooks = reconcile_live_codex_hooks(environment, settings.tool(Tool::Codex).enabled)?;
    }
    let path = environment.path("/boot/config/plugins/ai-cli-manager/settings.json");
    let publish = || -> Result<()> {
        write_json(&path, &settings)?;
        crate::unraid::reconcile_cron(environment)?;
        if let Some(tool) = change.tool
            && (!settings.tool(tool).enabled
                || !settings.tool(tool).upstream_enabled
                || !settings.tool(tool).automatic_updates
                || settings.tool(tool).release_policy != before.tool(tool).release_policy)
        {
            crate::operations::clear_deferred(environment, tool)?;
        }
        Ok(())
    };
    if let Err(error) = publish() {
        let rollback =
            write_json(&path, &before).and_then(|()| crate::unraid::reconcile_cron(environment));
        return Err(error
            .after_rollback(rollback)
            .after_rollback(rollback_policy(environment, &hooks)));
    }
    Ok(())
}

pub(crate) fn activate(environment: &Environment, tool: Tool, fresh: bool) -> Result<()> {
    let _lock = jobs::lock_file(&environment.path("/run/ai-cli-manager/settings.lock"))?;
    let mut settings: Settings = environment.settings()?;
    let selected = settings.tool_mut(tool);
    if fresh {
        selected.upstream_enabled = true;
    }
    selected.initialized = true;
    selected.enabled = true;
    write_json(
        &environment.path("/boot/config/plugins/ai-cli-manager/settings.json"),
        &settings,
    )
}

pub(crate) fn restore_tool_settings(
    environment: &Environment,
    tool: Tool,
    before: &crate::domain::ToolSettings,
) -> Result<()> {
    let _lock = jobs::lock_file(&environment.path("/run/ai-cli-manager/settings.lock"))?;
    let mut settings = environment.settings()?;
    let mut activated = before.clone();
    activated.enabled = true;
    activated.initialized = true;
    let mut fresh = activated.clone();
    fresh.upstream_enabled = true;
    if settings.tool(tool) != before
        && settings.tool(tool) != &activated
        && settings.tool(tool) != &fresh
    {
        return Err(ManagerError::Rejected(
            "settings_conflict",
            "initialization rollback would overwrite changed tool settings",
        ));
    }
    *settings.tool_mut(tool) = before.clone();
    write_json(
        &environment.path("/boot/config/plugins/ai-cli-manager/settings.json"),
        &settings,
    )
}

pub(crate) fn policy_is_current(
    environment: &Environment,
    tool: Tool,
    enabled: bool,
) -> Result<bool> {
    Ok(plan_policy(environment, tool, false, enabled)?
        .iter()
        .all(|change| change.before.as_deref() == Some(change.after.as_slice())))
}

pub(crate) fn record_policy(environment: &Environment, tool: Tool) -> Result<()> {
    write_json(
        &environment.path(format!("/root/.ai-cli-manager/policy-{}.json", tool.name())),
        &json!({"applied_at":crate::generations::timestamp()?,"processes":crate::tools::running_processes(environment,tool)?.into_iter().map(|entry|entry.0).collect::<Vec<_>>()}),
    )
}
