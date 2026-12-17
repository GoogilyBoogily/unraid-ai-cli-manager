use super::persistence::PersistenceSpec;
use super::{PackageSelection, executable, replace_link};
use crate::{
    configuration::PolicyFile,
    domain::{ManagerError, Result, Tool},
};
use crate::{domain::Context, environment::Environment};
use std::{fs, path::Path};
const INVALID: ManagerError =
    ManagerError::Rejected("invalid_package", "incomplete or unsafe agent release");
const CODEX_HELPER: &str = "/root/.local/bin/codex-code-mode-host";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    VersionedExecutable,
    CodexStandalone,
    OpenCode,
    Pi,
}

impl Layout {
    pub(crate) fn version(self, selected: &Path) -> Result<String> {
        Ok(match self {
            Layout::Pi | Layout::OpenCode => selected
                .parent()
                .and_then(Path::file_name)
                .and_then(|v| v.to_str())
                .ok_or(INVALID)?
                .to_owned(),
            Layout::VersionedExecutable => selected
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(ManagerError::Rejected(
                    "invalid_package",
                    "version filename is invalid",
                ))?
                .to_owned(),
            Layout::CodexStandalone => {
                let package =
                    selected
                        .parent()
                        .and_then(Path::parent)
                        .ok_or(ManagerError::Rejected(
                            "invalid_package",
                            "Codex package root is missing",
                        ))?;
                let metadata: serde_json::Value = serde_json::from_slice(
                    &fs::read(package.join("codex-package.json"))
                        .context("Codex package metadata is missing")?,
                )?;
                metadata["version"]
                    .as_str()
                    .ok_or(ManagerError::Rejected(
                        "invalid_package",
                        "Codex package version is missing",
                    ))?
                    .to_owned()
            }
        })
    }
    pub(super) fn validate(self, binary: &Path, selection: &PackageSelection) -> Result<()> {
        if (self == Layout::VersionedExecutable
            && binary.file_name() != Some(std::ffi::OsStr::new(&selection.version)))
            || (self == Layout::CodexStandalone && !binary.ends_with("bin/codex"))
        {
            return Err(ManagerError::Rejected(
                "invalid_package",
                "executable does not match the package selection",
            ));
        }
        executable(binary)?;
        if matches!(self, Self::Pi | Self::OpenCode) {
            let name = if self == Self::Pi { "pi" } else { "opencode" };
            let release = binary.parent().ok_or(INVALID)?;
            if !binary.ends_with(name)
                || self.version(binary)? != selection.version
                || crate::operations::version_numbers(&selection.version).is_none()
            {
                return Err(INVALID);
            }
            if self == Self::Pi {
                for asset in [
                    "package.json",
                    "theme/dark.json",
                    "theme/light.json",
                    "photon_rs_bg.wasm",
                    "native/linux/prebuilds/linux-x64/linux-platform-x11.node",
                ] {
                    let path = release.join(asset);
                    if path.canonicalize().context("missing Pi release asset")? != path
                        || !path.is_file()
                    {
                        return Err(INVALID);
                    }
                }
                let manifest: serde_json::Value = serde_json::from_slice(
                    &fs::read(release.join("package.json")).context("missing Pi manifest")?,
                )?;
                if manifest["name"] != "@earendil-works/pi-coding-agent"
                    || manifest["version"] != selection.version
                {
                    return Err(INVALID);
                }
            }
        }
        if self == Layout::CodexStandalone {
            let release = binary
                .parent()
                .and_then(Path::parent)
                .ok_or(ManagerError::Rejected(
                    "invalid_package",
                    "invalid Codex package layout",
                ))?;
            let metadata: serde_json::Value = serde_json::from_slice(
                &fs::read(release.join("codex-package.json"))
                    .context("Codex package manifest is missing")?,
            )?;
            if metadata["layoutVersion"] != 1
                || metadata["entrypoint"] != "bin/codex"
                || metadata["version"] != selection.version
            {
                return Err(ManagerError::Rejected(
                    "invalid_package",
                    "unsupported Codex package layout or version",
                ));
            }
            for relative in [
                "bin/codex-code-mode-host",
                "codex-path/rg",
                "codex-resources/bwrap",
            ] {
                let helper = release
                    .join(relative)
                    .canonicalize()
                    .context("required Codex helper is missing")?;
                if !helper.starts_with(release) {
                    return Err(ManagerError::Rejected(
                        "invalid_package",
                        "Codex helper escapes its package",
                    ));
                }
                executable(&helper)?;
            }
            if let Some(server) = metadata["execServer"].as_str() {
                if server != "bin/codex-exec-server" {
                    return Err(ManagerError::Rejected(
                        "invalid_package",
                        "unsupported Codex exec server layout",
                    ));
                }
                executable(&release.join(server))?;
            }
        }

        Ok(())
    }
    pub(crate) fn helper_launcher(self) -> Option<&'static str> {
        match self {
            Self::VersionedExecutable | Self::Pi | Self::OpenCode => None,
            Self::CodexStandalone => Some(CODEX_HELPER),
        }
    }
    pub(super) fn activate(
        self,
        environment: &Environment,
        executable: &Path,
        launcher: &Path,
    ) -> Result<()> {
        if self != Layout::CodexStandalone {
            replace_link(executable, launcher)?;
        } else {
            let release =
                executable
                    .parent()
                    .and_then(Path::parent)
                    .ok_or(ManagerError::Rejected(
                        "invalid_package",
                        "Codex release directory is missing",
                    ))?;
            let current = environment.path("/root/.codex/packages/standalone/current");
            replace_link(
                &current.join("bin/codex-code-mode-host"),
                &environment.path(CODEX_HELPER),
            )?;
            replace_link(&current.join("bin/codex"), launcher)?;
            replace_link(release, &current)?;
        }

        Ok(())
    }

    pub(crate) fn release(self, executable: &Path) -> Result<&Path> {
        match self {
            Self::VersionedExecutable => Ok(executable),
            Self::Pi | Self::OpenCode => executable.parent().ok_or(INVALID),
            Self::CodexStandalone => {
                executable
                    .parent()
                    .and_then(Path::parent)
                    .ok_or(ManagerError::Rejected(
                        "invalid_package",
                        "missing release directory",
                    ))
            }
        }
    }

    pub(crate) fn runs_selected(self, selected: &Path, executable: &Path) -> bool {
        match self {
            Self::VersionedExecutable | Self::Pi | Self::OpenCode => selected == executable,
            Self::CodexStandalone => self
                .release(selected)
                .is_ok_and(|root| executable.starts_with(root)),
        }
    }
}

pub(crate) struct SessionHooks {
    pub(crate) file: PolicyFile,
    pub(crate) requires_trust: bool,
    pub(crate) close_reasons: &'static [&'static str],
    pub(crate) resume: Option<&'static str>,
}

pub(crate) struct Daemon {
    pub(crate) root: &'static str,
    pub(crate) manifest: &'static str,
}

pub(crate) struct Adapter {
    pub(crate) persistence: PersistenceSpec,
    pub(crate) layout: Layout,
    pub(crate) releases: &'static str,
    pub(crate) process_root: &'static str,
    pub(crate) daemon: Option<Daemon>,
    pub(crate) side_by_side: bool,
    pub(crate) policy: &'static [PolicyFile],
    pub(crate) hooks: Option<SessionHooks>,
}

impl Tool {
    pub(crate) fn resume_flag(self) -> &'static str {
        match self {
            Self::Claude => "--resume",
            Self::Codex => "resume",
            Self::Opencode | Self::Pi => "--session",
        }
    }
    pub(crate) fn effort_args(self, value: &str) -> Option<[String; 2]> {
        match self {
            Self::Claude => Some(["--effort".into(), value.into()]),
            Self::Codex => Some(["-c".into(), format!("model_reasoning_effort={value}")]),
            _ => None,
        }
    }
}
impl Adapter {
    pub(crate) fn wait_for_idle(&self, user_deferred: bool) -> bool {
        !self.side_by_side || user_deferred
    }

    pub(crate) fn capabilities(&self) -> serde_json::Value {
        serde_json::json!({
            "credential_detection": self.persistence.credential.is_some(),
            "hooks": self.hooks.is_some(),
            "session_discovery": self.hooks.is_some(),
            "resume_command": self.hooks.as_ref().is_some_and(|hooks|hooks.resume.is_some()),
            "daemon_detection": self.daemon.is_some(),
            "side_by_side": self.side_by_side,
        })
    }
}

impl Tool {
    pub(crate) fn selection_name(self) -> &'static str {
        match self {
            Self::Opencode => ".aim-opencode",
            Self::Pi => ".aim-pi",
            _ => self.name(),
        }
    }
    pub(crate) fn requires_manual_launch_consent(self) -> bool {
        matches!(self, Self::Pi | Self::Opencode)
    }
    pub(crate) fn wrapped(self) -> bool {
        self.selection_name() != self.name()
    }

    pub(crate) fn adapter(self) -> &'static Adapter {
        match self {
            Self::Claude => &CLAUDE,
            Self::Codex => &CODEX,
            Self::Opencode => &OPENCODE,
            Self::Pi => &PI,
        }
    }
}

static CLAUDE: Adapter = Adapter {
    layout: Layout::VersionedExecutable,
    releases: ".local/share/claude/versions",
    process_root: "/root/.local/share/claude",
    daemon: None,
    side_by_side: true,
    policy: &[PolicyFile::ClaudeSettings],
    hooks: Some(SessionHooks {
        file: PolicyFile::ClaudeSettings,
        requires_trust: false,
        close_reasons: &["clear", "resume", "logout", "prompt_input_exit"],
        resume: Some("claude --resume"),
    }),
    persistence: PersistenceSpec {
        state: ".claude",
        credential: Some(".claude/.credentials.json"),
        package: ".local/share/claude/versions",
        exclusions: &[
            "/shell-snapshots/",
            "/session-env/",
            "/cache/",
            "/downloads/",
            "/paste-cache/",
        ],
        configuration: &[
            ".claude/settings.json",
            ".claude.json",
            ".claude/.credentials.json",
        ],
        extra_files: &[".claude.json"],
        merge_json: &[".claude/settings.json", ".claude.json"],
        sqlite: false,
    },
};

static CODEX: Adapter = Adapter {
    layout: Layout::CodexStandalone,
    releases: ".codex/packages/standalone/releases",
    process_root: "/root/.codex/packages",
    daemon: Some(Daemon {
        root: "/root/.codex/packages/app-server-daemon",
        manifest: "codex-package.json",
    }),
    side_by_side: false,
    policy: &[
        PolicyFile::DaemonSettings,
        PolicyFile::CodexConfiguration,
        PolicyFile::CodexHooks,
        PolicyFile::CodexRequirements,
        PolicyFile::CodexSelection,
        PolicyFile::DaemonSelection,
    ],
    hooks: Some(SessionHooks {
        file: PolicyFile::CodexHooks,
        requires_trust: true,
        close_reasons: &[],
        resume: Some("codex resume"),
    }),
    persistence: PersistenceSpec {
        state: ".codex",
        credential: Some(".codex/auth.json"),
        package: ".codex/packages",
        exclusions: &["/log/", "/tmp/", "/.tmp/", "install.lock", "install.lock.d"],
        configuration: &[".codex/config.toml", ".codex/auth.json"],
        extra_files: &[],
        merge_json: &[],
        sqlite: true,
    },
};

static PI: Adapter = Adapter {
    layout: Layout::Pi,
    releases: ".local/share/ai-cli-manager/pi/versions",
    process_root: "/root/.local/share/ai-cli-manager/pi/versions",
    daemon: None,
    side_by_side: true,
    policy: &[PolicyFile::PiExtension],
    hooks: Some(SessionHooks {
        file: PolicyFile::PiExtension,
        requires_trust: false,
        close_reasons: &["new", "resume", "fork", "quit"],
        resume: Some("pi --session"),
    }),
    persistence: PersistenceSpec {
        state: ".pi/agent",
        credential: Some(".pi/agent/auth.json"),
        package: ".local/share/ai-cli-manager/pi/versions",
        exclusions: &["/tmp/", "/cache/"],
        configuration: &[
            ".pi/agent/auth.json",
            ".pi/agent/settings.json",
            ".pi/agent/models.json",
        ],
        extra_files: &[],
        merge_json: &[],
        sqlite: false,
    },
};
static OPENCODE: Adapter = Adapter {
    layout: Layout::OpenCode,
    releases: ".local/share/ai-cli-manager/opencode/versions",
    process_root: "/root/.local/share/ai-cli-manager/opencode/versions",
    daemon: None,
    side_by_side: true,
    policy: &[PolicyFile::OpenCodePlugin],
    hooks: Some(SessionHooks {
        file: PolicyFile::OpenCodePlugin,
        requires_trust: false,
        close_reasons: &["switch"],
        resume: Some("opencode --session"),
    }),
    persistence: PersistenceSpec {
        state: ".opencode-managed",
        credential: Some(".opencode-managed/data/opencode/opencode.db"),
        package: ".local/share/ai-cli-manager/opencode/versions",
        exclusions: &["/data/opencode/log/", "/cache/", "/tmp/"],
        configuration: &[],
        extra_files: &[],
        merge_json: &[],
        sqlite: true,
    },
};
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_adapter_retains_package_selection_without_optional_features() {
        let limited = Adapter {
            layout: Layout::VersionedExecutable,
            releases: ".limited/versions",
            process_root: "/root/.limited/versions",
            daemon: None,
            side_by_side: false,
            hooks: None,
            policy: &[],
            persistence: PersistenceSpec {
                state: ".limited",
                credential: None,
                package: ".limited/versions",
                exclusions: &[],
                configuration: &[],
                extra_files: &[],
                merge_json: &[],
                sqlite: false,
            },
        };
        let selected = Path::new(".limited/versions/1.0.0");
        assert_eq!(limited.layout.release(selected).unwrap(), selected);
        assert!(limited.layout.runs_selected(selected, selected));
        assert!(
            !limited
                .layout
                .runs_selected(selected, Path::new(".limited/versions/1.1.0"))
        );
        assert!(
            limited
                .capabilities()
                .as_object()
                .unwrap()
                .values()
                .all(|v| v == false)
        );
    }

    #[test]
    fn codex_helpers_belong_to_the_selected_release_only() {
        let layout = Tool::Codex.adapter().layout;
        let selected = Path::new("releases/1/bin/codex");
        assert!(layout.runs_selected(selected, Path::new("releases/1/bin/helper")));
        assert!(!layout.runs_selected(selected, Path::new("releases/10/bin/helper")));
        assert!(layout.release(Path::new("codex")).is_err());
    }
}
