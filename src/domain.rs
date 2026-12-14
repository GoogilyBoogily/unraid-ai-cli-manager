use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};

pub(crate) type Result<T> = std::result::Result<T, ManagerError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttemptOutcome {
    NotAttempted,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JobState {
    Queued,
    Running,
    Cancelling,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SafeFailure {
    pub(crate) code: String,
    #[serde(rename = "error")]
    pub(crate) message: String,
}
impl From<&ManagerError> for SafeFailure {
    fn from(error: &ManagerError) -> Self {
        Self {
            code: error.code().to_owned(),
            message: error.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OperationOutcome {
    pub(crate) installation: AttemptOutcome,
    pub(crate) persistence: AttemptOutcome,
    pub(crate) details: serde_json::Value,
    pub(crate) failure: Option<SafeFailure>,
}
impl OperationOutcome {
    pub(crate) fn persisted(details: serde_json::Value) -> Self {
        Self {
            installation: AttemptOutcome::NotAttempted,
            persistence: AttemptOutcome::Succeeded,
            details,
            failure: None,
        }
    }
    pub(crate) fn unchanged(details: serde_json::Value) -> Self {
        Self {
            installation: AttemptOutcome::NotAttempted,
            persistence: AttemptOutcome::NotAttempted,
            details,
            failure: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ManagerError {
    #[error("{1}")]
    Rejected(&'static str, &'static str),
    #[error("{context}")]
    Io {
        context: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("invalid JSON document")]
    Json(#[from] serde_json::Error),
    #[error("SQLite backup or validation failed")]
    Database(#[from] rusqlite::Error),
    #[error("invalid TOML configuration")]
    Toml(#[from] toml_edit::TomlError),
    #[error("{operation}; rollback failed: {rollback}")]
    Rollback {
        operation: Box<ManagerError>,
        rollback: Box<ManagerError>,
    },
}

impl ManagerError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Rejected(code, _) => code,
            Self::Io { .. } => "io_failure",
            Self::Json(_) | Self::Toml(_) => "invalid_data",
            Self::Database(_) => "database_failure",
            Self::Rollback { .. } => "rollback_failed",
        }
    }
    pub(crate) fn after_rollback(self, rollback: Result<()>) -> Self {
        match rollback {
            Ok(()) => self,
            Err(rollback) => Self::Rollback {
                operation: Box::new(self),
                rollback: Box::new(rollback),
            },
        }
    }
}

pub(crate) trait Context<T> {
    fn context(self, context: &'static str) -> Result<T>;
}

impl<T> Context<T> for io::Result<T> {
    fn context(self, context: &'static str) -> Result<T> {
        self.map_err(|source| ManagerError::Io { context, source })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Tool {
    Claude,
    Codex,
    Opencode,
    Pi,
}

impl Tool {
    pub(crate) const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Opencode, Self::Pi];
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
            Self::Pi => "pi",
        }
    }
    pub(crate) fn legacy_name(self) -> &'static str {
        match self {
            Self::Claude => "claude-code",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
            Self::Pi => "pi",
        }
    }
    pub(crate) fn persistent(self) -> &'static str {
        match self {
            Self::Claude => "/mnt/user/appdata/claude-code",
            Self::Codex => "/mnt/user/appdata/codex",
            Self::Opencode => "/mnt/user/appdata/opencode",
            Self::Pi => "/mnt/user/appdata/pi",
        }
    }
    pub(crate) fn marker(self) -> String {
        format!("/root/.{}-persist-restored", self.name())
    }
    pub(crate) fn lock(self) -> String {
        format!("/var/run/{}-persist.lock", self.name())
    }
    pub(crate) fn launcher(self) -> PathBuf {
        PathBuf::from(format!("/root/.local/bin/{}", self.name()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ToolSelection {
    Claude,
    Codex,
    Opencode,
    Pi,
    All,
}
impl ToolSelection {
    pub(crate) fn tools(self) -> Vec<Tool> {
        match self {
            Self::Claude => vec![Tool::Claude],
            Self::Codex => vec![Tool::Codex],
            Self::Opencode => vec![Tool::Opencode],
            Self::Pi => vec![Tool::Pi],
            Self::All => Tool::ALL.to_vec(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CleanupKind {
    Previous,
    Package,
    Legacy,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StorageChoice {
    Move,
    KeepLive,
    RestoreDestination,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Usage,
    Cleanup {
        kind: CleanupKind,
        identifier: String,
    },
    Storage {
        destination: String,
        choice: StorageChoice,
    },
    Initialize,
    Restore,
    Backup,
    Install,
    Update,
    ScheduledUpdate,
    AcceptVersion {
        version: String,
    },
    Rollback {
        version: String,
    },
    RestoreVersion {
        version: String,
    },
    #[cfg(feature = "test-support")]
    Probe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SaveProfile {
    Fast,
    #[default]
    Balanced,
    Conservative,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReleasePolicy {
    #[default]
    LatestStable,
    Latest,
    VerifiedOnly,
    Pinned(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) skillshare: Option<crate::skillshare::Trust>,
    #[serde(default = "default_storage_reserve_mib")]
    pub(crate) storage_reserve_mib: u32,
    #[serde(default = "default_ram_reserve_mib")]
    pub(crate) ram_reserve_mib: u32,
    #[serde(default = "default_ram_reserve_percent")]
    pub(crate) ram_reserve_percent: u32,
    #[serde(default)]
    pub(crate) upstream_enabled: bool,
    #[serde(default)]
    pub(crate) release_policy: ReleasePolicy,
    #[serde(default)]
    pub(crate) defer_while_active: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) allow_root_recovery: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) encrypt_credentials: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) save_profile: Option<SaveProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) storage_path: Option<String>,
    pub(crate) enabled: bool,
    pub(crate) initialized: bool,
    pub(crate) automatic_updates: bool,
}
impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            storage_reserve_mib: default_storage_reserve_mib(),
            ram_reserve_mib: default_ram_reserve_mib(),
            ram_reserve_percent: default_ram_reserve_percent(),
            upstream_enabled: false,
            release_policy: ReleasePolicy::default(),
            defer_while_active: false,
            skillshare: None,
            allow_root_recovery: false,
            encrypt_credentials: false,
            save_profile: None,
            storage_path: None,
            enabled: false,
            initialized: false,
            automatic_updates: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) herdr_enabled: bool,
    #[serde(default = "default_retention")]
    pub(crate) closed_session_days: u16,
    #[serde(default)]
    pub(crate) diagnostics: crate::diagnostics::Preferences,
    #[serde(default)]
    pub(crate) save_profile: SaveProfile,
    pub(crate) backup_interval_minutes: u16,
    pub(crate) claude: ToolSettings,
    pub(crate) codex: ToolSettings,
    #[serde(default)]
    pub(crate) opencode: ToolSettings,
    #[serde(default)]
    pub(crate) pi: ToolSettings,
}
fn default_retention() -> u16 {
    30
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            herdr_enabled: false,
            closed_session_days: default_retention(),
            diagnostics: Default::default(),
            save_profile: SaveProfile::default(),
            backup_interval_minutes: 15,
            claude: ToolSettings::default(),
            codex: ToolSettings::default(),
            opencode: ToolSettings::default(),
            pi: ToolSettings::default(),
        }
    }
}
impl Settings {
    pub(crate) fn tool(&self, tool: Tool) -> &ToolSettings {
        match tool {
            Tool::Claude => &self.claude,
            Tool::Codex => &self.codex,
            Tool::Opencode => &self.opencode,
            Tool::Pi => &self.pi,
        }
    }
    pub(crate) fn tool_mut(&mut self, tool: Tool) -> &mut ToolSettings {
        match tool {
            Tool::Claude => &mut self.claude,
            Tool::Codex => &mut self.codex,
            Tool::Opencode => &mut self.opencode,
            Tool::Pi => &mut self.pi,
        }
    }
    pub(crate) fn storage_path(&self, tool: Tool) -> &str {
        self.tool(tool)
            .storage_path
            .as_deref()
            .unwrap_or(tool.persistent())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.diagnostics.validate()?;
        if self.closed_session_days > 365 {
            return Err(ManagerError::Rejected(
                "invalid_settings",
                "choose 0–365 days of closed session metadata",
            ));
        }
        for tool in Tool::ALL {
            crate::storage::validate_path(self.storage_path(tool))?;
            crate::storage::check_overlap(self.storage_path(tool), crate::providers::STORE)?;
            if self.herdr_enabled {
                crate::storage::check_overlap(self.storage_path(tool), crate::herdr::STORE)?;
            }
            let selected = self.tool(tool);
            crate::storage::check_overlap(self.storage_path(tool), crate::skillshare::STORE)?;
            if let Some(source) = &selected.skillshare {
                source.validate(self)?;
            }
            if selected.allow_root_recovery && !tool.requires_root_consent() {
                return Err(ManagerError::Rejected(
                    "invalid_settings",
                    "unsupported recovery consent",
                ));
            }
            if selected.ram_reserve_percent > 100 {
                return Err(ManagerError::Rejected(
                    "invalid_settings",
                    "choose a RAM reserve between 0 and 100 percent",
                ));
            }
            if (selected.release_policy == ReleasePolicy::VerifiedOnly && selected.upstream_enabled)
                || (selected.release_policy == ReleasePolicy::Latest && tool != Tool::Claude)
            {
                return Err(ManagerError::Rejected(
                    "invalid_settings",
                    "select a supported vendor channel or pin",
                ));
            }
            if let ReleasePolicy::Pinned(version) = &self.tool(tool).release_policy
                && crate::operations::version_numbers(version).is_none()
            {
                return Err(ManagerError::Rejected(
                    "invalid_settings",
                    "pin a stable numeric version",
                ));
            }
        }
        for (index, first) in Tool::ALL.iter().enumerate() {
            for other in &Tool::ALL[index + 1..] {
                crate::storage::check_overlap(
                    self.storage_path(*first),
                    self.storage_path(*other),
                )?;
            }
        }

        if ![5, 15, 30, 60].contains(&self.backup_interval_minutes) {
            return Err(ManagerError::Rejected(
                "invalid_settings",
                "backup interval must be 5, 15, 30, or 60",
            ));
        }
        if Tool::ALL
            .iter()
            .any(|tool| self.tool(*tool).enabled && !self.tool(*tool).initialized)
        {
            return Err(ManagerError::Rejected(
                "initialization_required",
                "initialize a tool before enabling it",
            ));
        }
        Ok(())
    }
}

fn default_storage_reserve_mib() -> u32 {
    5120
}

fn default_ram_reserve_mib() -> u32 {
    1024
}

fn default_ram_reserve_percent() -> u32 {
    5
}
