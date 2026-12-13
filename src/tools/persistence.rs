use crate::domain::Tool;

pub(crate) struct PersistenceSpec {
    pub(crate) state: &'static str,
    pub(crate) package: &'static str,
    pub(crate) exclusions: &'static [&'static str],
    pub(crate) credential: &'static str,
    pub(crate) configuration: &'static [&'static str],
    pub(crate) extra_files: &'static [&'static str],
    pub(crate) merge_json: &'static [&'static str],
    pub(crate) sqlite: bool,
}

pub(crate) trait AgentPersistence {
    fn persistence(self) -> &'static PersistenceSpec;
}

impl AgentPersistence for Tool {
    fn persistence(self) -> &'static PersistenceSpec {
        match self {
            Self::Claude => &PersistenceSpec {
                state: ".claude",
                credential: ".claude/.credentials.json",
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
            Self::Codex => &PersistenceSpec {
                state: ".codex",
                credential: ".codex/auth.json",
                package: ".codex/packages",
                exclusions: &["/log/", "/tmp/", "/.tmp/", "install.lock", "install.lock.d"],
                configuration: &[".codex/config.toml", ".codex/auth.json"],
                extra_files: &[],
                merge_json: &[],
                sqlite: true,
            },
        }
    }
}
