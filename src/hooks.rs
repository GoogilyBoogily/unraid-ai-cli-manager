pub(crate) mod codex;
use crate::{
    configuration::read_optional,
    domain::{Context, ManagerError, Result, Tool},
    environment::Environment,
};
pub(crate) use codex::changes as codex_changes;
use serde_json::{Value, json};
const EVENTS: [&str; 3] = ["SessionStart", "Stop", "SessionEnd"];

fn signal_command(tool: Tool) -> String {
    format!(
        "/usr/local/sbin/ai-cli-manager __internal signal --tool {} >/dev/null",
        tool.name()
    )
}

fn group(tool: Tool) -> Value {
    json!({"hooks":[{"type":"command","command":signal_command(tool),"timeout":2}]})
}

fn remove_owned(groups: &mut Vec<Value>, owned: &Value) -> bool {
    let mut changed = false;
    groups.retain_mut(|group| {
        let Some(commands) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = commands.len();
        commands.retain(|command| {
            command["type"] != "command" || command["command"] != owned["hooks"][0]["command"]
        });
        let removed = before != commands.len();
        changed |= removed;
        !removed || !commands.is_empty()
    });
    changed
}

pub(crate) fn install(document: &mut Value, tool: Tool) -> Result<()> {
    if tool.adapter().hooks.is_none() {
        return Ok(());
    }
    let invalid = || ManagerError::Rejected("invalid_settings", "unexpected hook configuration");
    let hooks = document
        .as_object_mut()
        .ok_or_else(invalid)?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(invalid)?;
    let owned = group(tool);
    for event in EVENTS {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(invalid)?;
        remove_owned(groups, &owned);
        groups.push(owned.clone());
    }
    Ok(())
}

pub(crate) fn health(environment: &Environment, tool: Tool) -> Result<&'static str> {
    let Some(hooks) = &tool.adapter().hooks else {
        return Ok("Unsupported");
    };
    hooks.file.validate_hook_path(environment)?;
    let Some(bytes) = read_optional(&hooks.file.path(environment))? else {
        return Ok("Missing");
    };
    if tool == Tool::Codex {
        let mut document = codex::parse(&bytes)?;
        let config = crate::configuration::PolicyFile::CodexConfiguration.path(environment);
        if codex::disabled(&document)
            || codex::disabled(&codex::parse(&read_optional(&config)?.unwrap_or_default())?)
        {
            return Ok("Disabled by policy");
        }
        if codex::reconcile(&mut document, true)? {
            return Ok("Missing");
        }
    } else if let Some(expected) = hooks.file.extension() {
        if bytes != expected {
            return Ok("Conflict");
        }
    } else {
        let document: Value = serde_json::from_slice(&bytes)?;
        if document["disableAllHooks"] == true {
            return Ok("Unsupported");
        }
        let owned = group(tool);
        if !EVENTS.iter().all(|event| {
            document["hooks"][event]
                .as_array()
                .is_some_and(|groups| groups.contains(&owned))
        }) {
            return Ok("Missing");
        }
    }
    if environment
        .path(format!("/run/ai-cli-manager/{}.seen", tool.name()))
        .exists()
    {
        Ok("Active")
    } else if tool == Tool::Codex {
        Ok("Managed")
    } else {
        Ok("Configured")
    }
}

pub(crate) fn removal(
    environment: &Environment,
    tool: Tool,
) -> Result<Vec<crate::configuration::PolicyChange>> {
    if tool == Tool::Codex {
        return codex_changes(environment, false);
    }
    Ok(remove_user_hook(environment, tool)?.into_iter().collect())
}

fn remove_user_hook(
    environment: &Environment,
    tool: Tool,
) -> Result<Option<crate::configuration::PolicyChange>> {
    let Some(hooks) = &tool.adapter().hooks else {
        return Ok(None);
    };
    let policy_file = hooks.file;
    let file = policy_file.path(environment);
    let Some(before) = read_optional(&file)? else {
        return Ok(None);
    };
    if !file
        .symlink_metadata()
        .context("cannot inspect hook configuration")?
        .is_file()
        || !file
            .parent()
            .expect("hook directory")
            .symlink_metadata()
            .context("cannot inspect hook directory")?
            .is_dir()
    {
        return Err(ManagerError::Rejected(
            "unsafe_path",
            "cannot edit linked hook configuration",
        ));
    }
    if let Some(expected) = policy_file.extension() {
        if file.ancestors().any(std::path::Path::is_symlink) || before != expected {
            return Ok(None);
        }
        return Ok(Some(crate::configuration::PolicyChange::new(
            policy_file,
            Some(before),
            Vec::new(),
        )));
    }
    let mut document: Value = serde_json::from_slice(&before)?;
    let mut changed = false;
    let owned = group(tool);
    for event in EVENTS {
        if let Some(groups) = document
            .get_mut("hooks")
            .and_then(|hooks| hooks.get_mut(event))
            .and_then(Value::as_array_mut)
        {
            changed |= remove_owned(groups, &owned);
        }
    }
    if !changed {
        return Ok(None);
    }
    Ok(Some(crate::configuration::PolicyChange::new(
        policy_file,
        Some(before),
        serde_json::to_vec_pretty(&document)?,
    )))
}
