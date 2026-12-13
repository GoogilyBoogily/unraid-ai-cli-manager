use crate::domain::Tool;

pub(crate) struct PersistenceSpec {
    pub(crate) state: &'static str,
    pub(crate) package: &'static str,
    pub(crate) exclusions: &'static [&'static str],
    pub(crate) credential: Option<&'static str>,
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
        &self.adapter().persistence
    }
}
