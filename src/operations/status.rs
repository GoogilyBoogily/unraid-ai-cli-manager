use super::*;
use crate::{
    domain::{JobState, Settings},
    jobs,
    tools::AgentPersistence,
};
use serde_json::Value;

pub(crate) fn status(
    environment: &Environment,
    selection: crate::domain::ToolSelection,
) -> Result<serde_json::Value> {
    let settings = environment.settings()?;

    let running = crate::monitor::running(environment);
    let monitor_running = matches!(running, Ok(true));
    let health = match running {
        Err(error) => Err(error),
        Ok(false) => Ok(None),
        Ok(true) => {
            configuration::read_optional(&environment.path("/run/ai-cli-manager/monitor.json"))
                .and_then(|bytes| {
                    bytes
                        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
                        .transpose()
                        .map_err(Into::into)
                })
        }
    };
    let monitor = health
        .unwrap_or_else(|error| {
            Some(Value::Object(
                Tool::ALL
                    .into_iter()
                    .map(|tool| (tool.name().to_owned(), json!({"error":error.code()})))
                    .collect(),
            ))
        })
        .unwrap_or_default();
    let mut reports = serde_json::Map::new();
    for tool in selection.tools() {
        let mut report=tool_status(environment,tool,&settings,&monitor).unwrap_or_else(|error| json!({
            "status_unavailable":true,"readiness":"needs_attention","operational":false,
            "accepting_sessions":false,"conversation_recovery":"unavailable","authentication":"unknown",
            "errors":[SafeFailure::from(&error)]
        }));
        report["capabilities"] = tool.adapter().capabilities();
        reports.insert(tool.name().to_owned(), report);
    }
    Ok(
        json!({"schema_version":1,"recovery_warning":environment.path("/run/ai-cli-manager/recovery-error").exists(),"herdr":crate::herdr::status(environment,settings.herdr_enabled),"closed_session_days":settings.closed_session_days,"monitor_running":monitor_running,"save_profile":settings.save_profile,
        "diagnostics":settings.diagnostics,"backup_interval_minutes":settings.backup_interval_minutes,"tools":reports}),
    )
}

fn tool_status(
    environment: &Environment,
    tool: Tool,
    settings: &Settings,
    monitor: &Value,
) -> Result<Value> {
    let setting = settings.tool(tool);
    let storage = crate::storage::available(environment, settings.storage_path(tool))?;
    let mut errors = Vec::new();
    let migration_blocked = crate::migration::recovery_required(environment, tool)?;
    if migration_blocked {
        errors.push(SafeFailure{code:"migration_recovery_required".to_owned(),message:"migration was interrupted; review and run Initialize/Adopt to recover before scheduling".to_owned()});
    }
    let hook_health = if setting.initialized {
        match crate::hooks::health(environment, tool) {
            Ok(state) => state,
            Err(error) => {
                errors.push(SafeFailure::from(&error));
                "Unsupported"
            }
        }
    } else {
        "Disabled"
    };
    let installed = match tools::inspect_live(environment, tool) {
        Ok(package) => Some(package.version),
        Err(error) => {
            if setting.initialized {
                errors.push(SafeFailure::from(&error));
            }
            None
        }
    };
    let cached = if storage {
        match generations::status_summary(environment, tool) {
            Ok(summary) => summary,
            Err(error) => {
                errors.push(SafeFailure::from(&error));
                json!({})
            }
        }
    } else {
        json!({})
    };
    let latest = match jobs::latest(environment, tool) {
        Ok(job) => job,
        Err(error) => {
            errors.push(SafeFailure::from(&error));
            None
        }
    };
    let busy = match jobs::active(environment, tool) {
        Ok(active) => active,
        Err(error) => {
            errors.push(SafeFailure::from(&error));
            false
        }
    };
    if let Some(job) = &latest
        && matches!(job.state, JobState::Failed | JobState::Cancelling)
        && !job.admission_refusal()
    {
        errors.push(SafeFailure {
            code: job.error_code.clone().unwrap_or("job_failed".to_owned()),
            message: job
                .error_message
                .clone()
                .unwrap_or("tool job failed".to_owned()),
        });
    }
    let entries: &[&str] = match tool {
        Tool::Claude => &["2.1.332", "2.1.346"],
        Tool::Codex | Tool::Pi | Tool::Opencode => &[],
    };
    let approved = installed.as_deref().is_some_and(|v| entries.contains(&v));
    let configured_version = match &setting.release_policy {
        ReleasePolicy::Pinned(v) => Some(v),
        _ => None,
    };
    let deferred = configuration::read_optional(&deferred_path(environment, tool))?
        .map(|bytes| serde_json::from_slice::<Value>(&bytes))
        .transpose()?;
    let deferral_reason = deferred.as_ref().map(|entry| {
        if entry["reason"] == "busy" {
            "busy"
        } else {
            "sessions_or_preflight"
        }
    });
    let policy_path =
        environment.path(format!("/root/.ai-cli-manager/policy-{}.json", tool.name()));
    let policy: Option<serde_json::Value> = configuration::read_optional(&policy_path)?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?;
    let processes = tools::running_processes(environment, tool)?;
    let old_processes: Vec<process::ProcessIdentity> = policy
        .as_ref()
        .and_then(|value| value.get("processes"))
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()?
        .unwrap_or_default();
    let policy_current = match configuration::policy_is_current(environment, tool) {
        Ok(current) => current,
        Err(error) => {
            if setting.initialized {
                errors.push(SafeFailure::from(&error));
            }
            false
        }
    };
    if setting.initialized && !policy_current {
        errors.push(SafeFailure {code:"native_update_policy_changed".to_owned(),message:"native update suppression differs from manager policy; initialize or restore after reviewing configuration".to_owned()});
    }
    let policy_restart = processes
        .iter()
        .any(|entry| old_processes.contains(&entry.0));
    let mut daemon_versions = Vec::new();
    let mut running_versions = std::collections::BTreeSet::new();
    let mut running_previous = false;
    for (_, executable) in &processes {
        if let Some(manifest) = daemon_manifest(environment, tool, executable) {
            let mut found = false;
            for ancestor in executable.ancestors().skip(1) {
                if !ancestor.starts_with(environment.path(tool.adapter().process_root)) {
                    break;
                }
                if let Some(bytes) = configuration::read_optional(&ancestor.join(manifest))? {
                    let metadata: serde_json::Value = serde_json::from_slice(&bytes)?;
                    if let Some(version) = metadata["version"]
                        .as_str()
                        .filter(|v| version_numbers(v).is_some())
                    {
                        daemon_versions.push(version.to_owned());
                        found = true;
                        break;
                    }
                }
            }
            if !found {
                daemon_versions.push("unknown".to_owned());
            }
        } else if let Ok(selected) = environment
            .path(tool.launcher())
            .with_file_name(tool.selection_name())
            .canonicalize()
        {
            let version = tool
                .adapter()
                .layout
                .version(executable)
                .ok()
                .filter(|v| version_numbers(v).is_some())
                .unwrap_or_else(|| "unknown".into());
            running_versions.insert(version);
            running_previous |= !tool.adapter().layout.runs_selected(&selected, executable);
        }
    }
    daemon_versions.sort();
    daemon_versions.dedup();
    let staged = tool.adapter().daemon.as_ref().and_then(|daemon| {
        let base = environment.path(daemon.root);
        let release = base.join("current").canonicalize().ok()?;
        if release.parent() != Some(base.join("releases").as_path()) {
            return None;
        }
        tool.adapter()
            .layout
            .version(&release.join("bin/codex"))
            .ok()
            .filter(|v| version_numbers(v).is_some())
    });
    let daemon_restart = daemon_versions
        .iter()
        .any(|version| Some(version) != installed.as_ref());
    let restart_required = policy_restart || running_previous || daemon_restart;
    let stopping = environment.stopping();
    let restored = environment
        .path(tool.marker())
        .symlink_metadata()
        .is_ok_and(|m| m.is_file());
    let operational = setting.enabled
        && setting.initialized
        && restored
        && installed.is_some()
        && !migration_blocked;
    let authentication = match tool
        .persistence()
        .credential
        .map(|file| environment.path("/root").join(file).metadata())
    {
        None => "unsupported",
        Some(Ok(meta)) if tool.wrapped() && meta.is_file() => {
            let root = environment.path("/root").join(tool.persistence().state);
            let present: Result<bool> = (|| {
                if tool == Tool::Opencode {
                    return Ok(tools::opencode_database(&root, false)?.query_row(
                        "SELECT EXISTS(SELECT 1 FROM credential WHERE active=1)",
                        [],
                        |row| row.get(0),
                    )?);
                }
                let path = root.join("auth.json");
                if path.is_symlink() {
                    return Ok(false);
                }
                let value: serde_json::Value = serde_json::from_slice(
                    &configuration::read_optional(&path)?.unwrap_or_default(),
                )?;
                Ok(value.as_object().is_some_and(|object| !object.is_empty()))
            })();
            match present {
                Ok(true) => "file_present",
                Ok(false) => "missing_or_external",
                Err(_) => "unknown",
            }
        }
        Some(result) => match result {
            Ok(metadata) if metadata.is_file() && metadata.len() > 0 => "file_present",
            Ok(_) => "invalid",
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "missing_or_external",
            Err(_) => "unknown",
        },
    };
    let recovery = if !operational || !storage || cached["version"].is_null() {
        "unavailable"
    } else if cached["recovery_warning"] == true {
        "previous_generation"
    } else {
        "state_ready"
    };
    let accepting_sessions = operational
        && !busy
        && !stopping
        && policy_current
        && errors.is_empty()
        && !restart_required
        && recovery == "state_ready"
        && authentication == "file_present";
    let events = crate::diagnostics::recent(environment, tool);
    let log_error = events.as_ref().err().map(ManagerError::code);
    let readiness = if !setting.enabled {
        "disabled"
    } else if stopping {
        "stopping"
    } else if !storage {
        "waiting_for_storage"
    } else if !operational || recovery == "unavailable" || !errors.is_empty() {
        "needs_attention"
    } else if cached["recovery_warning"] == true {
        "degraded"
    } else if restart_required {
        "restart_required"
    } else {
        "ready"
    };
    let operation = if busy { "busy" } else { "idle" };
    let storage_usage = latest
        .as_ref()
        .filter(|job| job.operation == Operation::Usage && job.state == JobState::Succeeded)
        .and_then(|job| job.result.as_ref())
        .map(|result| &result.details);
    let session_warning = environment
        .path(format!("/run/ai-cli-manager/{}-session-error", tool.name()))
        .exists();
    let mut report = json!({
        "root_recovery_consent_required":tool.requires_root_consent() && !setting.allow_root_recovery,
        "session_recovered":environment.path(format!("/run/ai-cli-manager/{}-index-recovered",tool.name())).exists(),
        "session_warning":session_warning || environment.path(format!("/run/ai-cli-manager/{}-index-invalid",tool.name())).exists(),
        "readiness":readiness,"operational":operational,"operation":operation,
        "authentication":authentication,"conversation_recovery":recovery,
        "accepting_sessions":accepting_sessions,"vendor_approved":approved,
        "settings":setting,"hook_health":hook_health,"monitor":monitor[tool.name()],
        "restart_required":restart_required,
        "release_integrity":installed.as_deref().filter(|_|tool.wrapped()).map(|version|if upstream::pinned_digest(tool,version).is_some(){"pinned"}else{"github_digest"}),
        "restart_reasons":{"policy":policy_restart,"cli":running_previous,"daemon":daemon_restart},
        "updates":cached["updates"],"versions":{"running":running_versions,"installed":installed,"cached":cached["version"],"staged_daemon":staged,"daemon":daemon_versions},
        "approved_versions":entries,"upstream_review_required":setting.initialized && !setting.upstream_enabled,
        "configured_version":configured_version,"update_deferred":deferred.is_some(),"deferral_reason":deferral_reason,
        "version_mismatch":configured_version.is_some() && configured_version!=installed.as_ref(),
        "native_update_policy":{"configured":policy_current,"verified_on_server":setting.initialized && policy_current && approved && !restart_required,"restart_required":policy_restart},
        "errors":errors,"events":events.unwrap_or_default(),"log_error":log_error,
        "job":latest.as_ref().map(|job|json!({"job_identifier":job.job_identifier,"state":job.state,"diagnostic_error":job.diagnostic_error,"refusal":job.admission_refusal().then_some(&job.error_message)}))
    });
    report["skillshare"] = crate::skillshare::status(environment, tool)
        .unwrap_or_else(|error| json!({"error":error.code()}));
    report["storage_path"] = json!(settings.storage_path(tool));
    report["storage_usage"] = json!(storage_usage);
    for (key, source) in [
        ("storage_available_bytes", "available_bytes"),
        ("recovery_warning", "recovery_warning"),
        ("persistence_method", "persistence_method"),
        ("last_backup_package_error", "live_package_error"),
        ("last_successful_backup", "last_backup"),
        ("last_successful_update", "last_update"),
    ] {
        report[key] = cached[source].clone();
    }
    Ok(report)
}
