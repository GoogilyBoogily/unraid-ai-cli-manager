use crate::{
    configuration,
    domain::{Context, ManagerError, Result, Tool, ToolSelection},
    environment::{Environment, LEGACY_PROGRAMS, REQUIRED_PROGRAMS},
    generations, jobs, migration, storage, tools,
};
use serde_json::{Value, json};
use std::{os::unix::fs::MetadataExt, path::Path};

fn adoption(environment: &Environment, tool: Tool, path: &str) -> Result<Value> {
    if environment.stopping() {
        return Err(ManagerError::Rejected("stopping", "manager is stopping"));
    }
    if jobs::active(environment, tool)? {
        return Err(ManagerError::Rejected("busy", "tool job is running"));
    }
    tools::check_state_directory(environment, tool)?;
    let legacy = migration::inspect(environment, tool)?;
    let parent = storage::parent(environment, path)?;
    let root =
        storage::anchor(&parent).join(Path::new(path).file_name().expect("validated storage path"));
    if tools::entry_exists(&root)? {
        let metadata = root
            .symlink_metadata()
            .context("cannot inspect existing appdata")?;
        if !metadata.is_dir() || metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(ManagerError::Rejected(
                "unsafe_path",
                "storage must be a real root-owned directory",
            ));
        }
        if legacy == "matched" {
            migration::check_backup(environment, tool, &root)?;
        }
    }
    if !tools::entry_exists(&environment.path(tool.launcher()))? {
        return Err(ManagerError::Rejected(
            "missing_package",
            "no live installation to adopt",
        ));
    }
    tools::inspect_live(environment, tool)?;
    configuration::plan_policy(environment, tool, false, true)?;
    let marker = environment.path(tool.marker()).is_file();
    let active = tools::active_tool(environment, tool)?;
    if active && !marker {
        return Err(ManagerError::Rejected(
            "needs_attention",
            "active tool has no restore marker",
        ));
    }
    let home = environment.path("/root");
    let required = generations::required_bytes(tool, &home, Some(&home))?;
    let available = generations::available_bytes(&parent)?;
    Ok(
        json!({"passed":available>=required,"legacy":legacy,"restore_marker":marker,"active_processes":active,
        "required_bytes":required,"available_bytes":available,"error_code":(available<required).then_some("insufficient_capacity")}),
    )
}

pub(crate) fn report(environment: &Environment, selection: ToolSelection) -> Result<Value> {
    let settings = environment.settings()?;
    let missing = |list: &[&'static str]| {
        list.iter()
            .copied()
            .filter(|name| environment.program(name).is_err())
            .collect::<Vec<_>>()
    };
    let programs = missing(REQUIRED_PROGRAMS);
    let mut passed = programs.is_empty();
    let mut reports = json!({});
    for tool in selection.tools() {
        let report = adoption(environment, tool, settings.storage_path(tool)).unwrap_or_else(
            |error| json!({"passed":false,"error_code":error.code(),"error":error.to_string()}),
        );
        passed &= report["passed"] == true;
        reports[tool.name()] = report;
    }
    Ok(
        json!({"schema_version":1,"manager_version":env!("CARGO_PKG_VERSION"),"checks_passed":passed,
        "missing_programs":programs,"missing_legacy_utilities":missing(LEGACY_PROGRAMS),"tools":reports}),
    )
}
