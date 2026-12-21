use super::EVENTS;
use crate::{
    configuration::{PolicyChange, PolicyFile, read_optional},
    domain::{ManagerError, Result, Tool},
    environment::Environment,
};
use toml_edit::{Array, DocumentMut, InlineTable, Item, TableLike, Value};

fn conflict() -> ManagerError {
    ManagerError::Rejected("policy_conflict", "review Codex hook configuration")
}

fn command() -> String {
    super::signal_command(Tool::Codex)
}

// Build the trusted command entirely from manager constants. Never promote a
// command or additional options from user/project configuration.
fn group() -> InlineTable {
    let mut hook = InlineTable::new();
    hook.insert("type", "command".into());
    hook.insert("command", command().into());
    hook.insert("timeout", 2.into());
    let mut commands = Array::new();
    commands.push(hook);
    let mut group = InlineTable::new();
    group.insert("hooks", commands.into());
    group
}

fn owned(group: &dyn TableLike) -> bool {
    if group.len() != 1 {
        return false;
    }
    let Some(Item::Value(Value::Array(hooks))) = group.get("hooks") else {
        return false;
    };
    let Some(hook) = hooks.get(0).and_then(Value::as_inline_table) else {
        return false;
    };
    hooks.len() == 1
        && hook.len() == 3
        && hook.get("type").and_then(Value::as_str) == Some("command")
        && hook.get("command").and_then(Value::as_str) == Some(command().as_str())
        && hook.get("timeout").and_then(Value::as_integer) == Some(2)
}

pub(crate) fn reconcile(document: &mut DocumentMut, enabled: bool) -> Result<bool> {
    if !document.contains_key("hooks") {
        if !enabled {
            return Ok(false);
        }
        document["hooks"] = Item::Table(toml_edit::Table::new());
    }
    let hooks = document["hooks"].as_table_like_mut().ok_or_else(conflict)?;
    let mut changed = false;
    for event in EVENTS {
        if !hooks.contains_key(event) {
            if !enabled {
                continue;
            }
            hooks.insert(event, toml_edit::value(Array::new()));
        }
        let groups = hooks.get_mut(event).ok_or_else(conflict)?;
        let mut found = false;
        let mut keep = |entry: &dyn TableLike| {
            if !owned(entry) {
                return true;
            }
            let retain = enabled && !found;
            found = true;
            changed |= !retain;
            retain
        };
        let empty = match groups {
            Item::Value(Value::Array(entries)) => {
                entries.retain(|entry| entry.as_inline_table().is_none_or(|table| keep(table)));
                if enabled && !found {
                    entries.push(group());
                    changed = true;
                }
                entries.is_empty()
            }
            Item::ArrayOfTables(entries) => {
                entries.retain(|entry| keep(entry));
                if enabled && !found {
                    entries.push(group().into_table());
                    changed = true;
                }
                entries.is_empty()
            }
            _ => return Err(conflict()),
        };
        if empty && found {
            hooks.remove(event);
        }
    }
    if changed && hooks.is_empty() {
        document.remove("hooks");
    }
    Ok(changed)
}

pub(crate) fn parse(bytes: &[u8]) -> Result<DocumentMut> {
    Ok(std::str::from_utf8(bytes)
        .map_err(|_| conflict())?
        .parse()?)
}

pub(crate) fn disabled(document: &DocumentMut) -> bool {
    ["features", "feature_requirements"].iter().any(|table| {
        ["hooks", "codex_hooks"].iter().any(|key| {
            document
                .get(table)
                .and_then(|features| features.get(key))
                .and_then(Item::as_bool)
                == Some(false)
        })
    })
}

pub(crate) fn legacy(before: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut document: serde_json::Value = serde_json::from_slice(before)?;
    let mut changed = false;
    let owned = super::group(Tool::Codex);
    for event in EVENTS {
        if let Some(groups) = document
            .get_mut("hooks")
            .and_then(|hooks| hooks.get_mut(event))
            .and_then(serde_json::Value::as_array_mut)
        {
            let count = groups.len();
            groups.retain(|group| group != &owned);
            changed |= count != groups.len();
        }
    }
    if changed {
        Ok(Some(serde_json::to_vec_pretty(&document)?))
    } else {
        Ok(None)
    }
}

pub(crate) fn changes(environment: &Environment, enabled: bool) -> Result<Vec<PolicyChange>> {
    let mut changes = Vec::new();
    for file in [PolicyFile::CodexRequirements, PolicyFile::CodexHooks] {
        let path = file.path(environment);
        file.validate_hook_path(environment)?;
        let before = read_optional(&path)?;
        let after = if matches!(file, PolicyFile::CodexRequirements) {
            let mut document = parse(before.as_deref().unwrap_or_default())?;
            reconcile(&mut document, enabled)?.then(|| document.to_string().into_bytes())
        } else {
            before.as_deref().map(legacy).transpose()?.flatten()
        };
        if let Some(after) = after {
            changes.push(PolicyChange::new(file, before, after));
        }
    }
    Ok(changes)
}
