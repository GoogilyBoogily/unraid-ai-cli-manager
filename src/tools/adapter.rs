use super::persistence::PersistenceSpec;
use super::{PackageSelection, executable, replace_link};
use crate::{
    configuration::PolicyFile,
    domain::{ManagerError, Result, Tool},
};
use crate::{domain::Context, environment::Environment};
use std::{fs, path::Path};
const CODEX_HELPER: &str = "/root/.local/bin/codex-code-mode-host";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    VersionedExecutable,
    CodexStandalone,
}

impl Layout {
    pub(super) fn version(self, selected: &Path) -> Result<String> {
        Ok(match self {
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
            Self::VersionedExecutable => None,
            Self::CodexStandalone => Some(CODEX_HELPER),
        }
    }
    pub(super) fn activate(
        self,
        environment: &Environment,
        executable: &Path,
        launcher: &Path,
    ) -> Result<()> {
        if self == Layout::VersionedExecutable {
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
            Self::VersionedExecutable => selected == executable,
            Self::CodexStandalone => self
                .release(selected)
                .is_ok_and(|root| executable.starts_with(root)),
        }
    }
}

pub(crate) struct Installer {
    pub(crate) url: &'static str,
    pub(crate) shell: &'static str,
    pub(crate) version_flag: Option<&'static str>,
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
    pub(crate) installer: Installer,
    pub(crate) side_by_side: bool,
    pub(crate) policy: &'static [PolicyFile],
    pub(crate) hooks: Option<SessionHooks>,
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
    pub(crate) fn adapter(self) -> &'static Adapter {
        match self {
            Self::Claude => &CLAUDE,
            Self::Codex => &CODEX,
        }
    }
}

static CLAUDE: Adapter = Adapter {
    layout: Layout::VersionedExecutable,
    releases: ".local/share/claude/versions",
    process_root: "/root/.local/share/claude",
    daemon: None,
    installer: Installer {
        url: "https://claude.ai/install.sh",
        shell: "bash",
        version_flag: None,
    },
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
    installer: Installer {
        url: "https://chatgpt.com/codex/install.sh",
        shell: "sh",
        version_flag: Some("--release"),
    },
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
            installer: Installer {
                url: "https://example.invalid/install",
                shell: "sh",
                version_flag: None,
            },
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
