#![forbid(unsafe_code)]

mod configuration;
mod credentials;
mod diagnostics;
mod domain;
mod environment;
mod generations;
mod herdr;
mod hooks;
mod jobs;
mod migration;
mod monitor;
mod operations;
mod preflight;
mod process;
mod providers;
mod sessions;
mod skillshare;
mod sqlite;
mod storage;
mod tools;
mod unraid;

use clap::{Parser, Subcommand};
use domain::{ManagerError, Operation, OperationOutcome, Result, Tool, ToolSelection};
use environment::Environment;
use serde_json::{Value, json};

#[derive(Parser)]
#[command(version, about = "Host-native AI CLI persistence for Unraid")]
struct Arguments {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Queue a Skillshare request from JSON on stdin.
    Skillshare,
    /// Manage a session from JSON on stdin.
    Session,
    /// Read one provider registry request as JSON from stdin.
    Providers,
    /// Launch an interactive agent with its explicit provider assignment.
    Launch {
        #[arg(long, value_enum)]
        tool: Tool,
    },
    /// Run native sign-in or sign-out, then save the agent.
    Auth {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long)]
        logout: bool,
        #[arg(long)]
        provider: Option<String>,
    },
    /// Inspect adoption prerequisites without writing files or invoking a vendor CLI.
    Preflight {
        #[arg(long, value_enum, default_value = "all")]
        tool: ToolSelection,
        #[arg(long)]
        json: bool,
    },
    Recovery {
        #[arg(value_enum)]
        decision: sessions::recovery::Decision,
        #[arg(long, value_enum)]
        tool: crate::domain::Tool,
        #[arg(long)]
        session_id: String,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        confirm: bool,
    },
    Sessions {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long, default_value_t = 0)]
        offset: u32,
        #[arg(long)]
        json: bool,
    },
    Status {
        #[arg(long, value_enum, default_value = "all")]
        tool: ToolSelection,
        #[arg(long)]
        json: bool,
    },
    Restore {
        #[arg(long, value_enum)]
        tool: ToolSelection,
        #[arg(long)]
        json: bool,
    },
    Backup {
        #[arg(long, value_enum)]
        tool: ToolSelection,
        #[arg(long)]
        json: bool,
    },
    Install {
        #[arg(long, value_enum)]
        tool: ToolSelection,
        #[arg(long)]
        json: bool,
    },
    Update {
        #[arg(long, value_enum)]
        tool: ToolSelection,
        #[arg(long)]
        json: bool,
    },
    #[command(name = "__internal", hide = true)]
    Internal {
        #[command(subcommand)]
        action: InternalAction,
    },
}

#[derive(Subcommand)]
enum InternalAction {
    SkillshareWorker {
        #[arg(long)]
        background: bool,
    },
    Herdr {
        #[arg(value_enum)]
        action: herdr::Action,
        #[arg(long, required = true)]
        confirm: bool,
    },
    HerdrWorker {
        #[arg(value_enum)]
        action: herdr::Action,
    },
    Monitor,
    Watchdog,
    Rollback {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long)]
        version: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
    AcceptVersion {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long)]
        version: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
    RestoreVersion {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long)]
        version: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
    Signal {
        #[arg(long, value_enum)]
        tool: Tool,
    },
    Supervise {
        #[arg(long)]
        identifier: String,
    },
    Worker {
        #[arg(long)]
        identifier: String,
    },
    Job {
        #[arg(long)]
        identifier: String,
    },
    Initialize {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long)]
        host_execution_opt_in: bool,
    },
    Usage {
        #[arg(long, value_enum)]
        tool: Tool,
    },
    Cleanup {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long, value_enum)]
        kind: domain::CleanupKind,
        #[arg(long)]
        identifier: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
    Storage {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long)]
        destination: String,
        #[arg(long, value_enum)]
        choice: domain::StorageChoice,
    },
    Settings,
    TestNotification,
    Tick {
        #[arg(long, value_enum)]
        operation: ScheduledOperation,
        #[arg(long, value_enum)]
        tool: Tool,
    },
    Event {
        event: String,
    },
    Start,
    Shutdown {
        #[arg(long, default_value_t = 120_000)]
        budget_milliseconds: u64,
    },
    Upgrade,
    Resume,
    Uninstall,
    PluginHook {
        kind: String,
        method: String,
        plugin: String,
        error: String,
    },
    #[cfg(feature = "test-support")]
    Probe {
        #[arg(long, value_enum)]
        tool: Tool,
        #[arg(long, default_value_t = 500)]
        milliseconds: u64,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ScheduledOperation {
    Backup,
    Update,
}

fn execute_operation(
    environment: &Environment,
    tool: Tool,
    operation: Operation,
    consent: bool,
    deadline: std::time::Instant,
) -> Result<OperationOutcome> {
    operations::execute(environment, tool, operation, consent, deadline)
}

fn run(arguments: Arguments) -> Result<Value> {
    let environment = Environment::from_process()?;
    match arguments.command {
        Action::Session => sessions::recovery::request(&environment),
        Action::Skillshare => skillshare::request(&environment),
        Action::Providers => providers::request(&environment),
        Action::Launch { tool } => providers::launch(&environment, tool),
        Action::Auth {
            tool,
            logout,
            provider,
        } => providers::authenticate(&environment, tool, logout, provider),
        Action::Preflight { tool, .. } => preflight::report(&environment, tool),
        Action::Recovery {
            tool,
            decision,
            session_id,
            cwd,
            confirm,
        } => sessions::recovery::decide(&environment, tool, &session_id, decision, cwd, confirm),
        Action::Sessions { tool, offset, .. } => sessions::list(&environment, tool, offset),
        Action::Status { tool, .. } => operations::status(&environment, tool),
        Action::Internal { action } => match action {
            InternalAction::Herdr {
                action,
                confirm: true,
            } => herdr::enqueue(&environment, action),
            InternalAction::Herdr { .. } => Err(ManagerError::Rejected(
                "confirmation_required",
                "confirm Core action",
            )),
            InternalAction::SkillshareWorker { background } => {
                let result = skillshare::worker(&environment, background);
                if background {
                    std::process::exit(if result.is_ok() { 0 } else { 1 })
                }
                result
            }
            InternalAction::HerdrWorker { action } => herdr::worker(&environment, action),
            InternalAction::Signal { tool } => monitor::signal(&environment, tool),
            InternalAction::Monitor => monitor::run(&environment),
            InternalAction::Watchdog => monitor::watchdog(&environment),
            InternalAction::RestoreVersion {
                tool,
                version,
                confirm,
            } => submit_version(&environment, tool, version, confirm, |version| {
                Operation::RestoreVersion { version }
            }),
            InternalAction::Rollback {
                tool,
                version,
                confirm,
            } => submit_version(&environment, tool, version, confirm, |version| {
                Operation::Rollback { version }
            }),
            InternalAction::AcceptVersion {
                tool,
                version,
                confirm,
            } => submit_version(&environment, tool, version, confirm, |version| {
                Operation::AcceptVersion { version }
            }),
            InternalAction::Tick { operation, tool } => match operation {
                ScheduledOperation::Backup => {
                    jobs::scheduled(&environment, tool, Operation::Backup)
                }
                ScheduledOperation::Update => operations::schedule_update(&environment, tool),
            },
            InternalAction::Event { event } => unraid::event(&environment, &event),
            InternalAction::Start => unraid::start(&environment),
            InternalAction::Shutdown {
                budget_milliseconds,
            } => unraid::shutdown(&environment, budget_milliseconds, unraid::StopReason::Array),
            InternalAction::Upgrade => {
                unraid::shutdown(&environment, 120_000, unraid::StopReason::Upgrade)
            }
            InternalAction::Resume => unraid::resume(&environment),
            InternalAction::Uninstall => {
                unraid::shutdown(&environment, 120_000, unraid::StopReason::Uninstall)
            }
            InternalAction::PluginHook {
                kind,
                method,
                plugin,
                error,
            } => unraid::plugin_hook(&environment, &kind, &method, &plugin, &error),
            InternalAction::Usage { tool } => {
                jobs::submit(&environment, tool, Operation::Usage, false, 600_000)
            }
            InternalAction::Cleanup {
                tool,
                kind,
                identifier,
                confirm,
            } => {
                if !confirm {
                    return Err(ManagerError::Rejected(
                        "confirmation_required",
                        "confirm the selected storage cleanup",
                    ));
                }
                jobs::submit(
                    &environment,
                    tool,
                    Operation::Cleanup { kind, identifier },
                    false,
                    600_000,
                )
            }
            InternalAction::Storage {
                tool,
                destination,
                choice,
            } => jobs::submit(
                &environment,
                tool,
                Operation::Storage {
                    destination,
                    choice,
                },
                false,
                600_000,
            ),
            InternalAction::TestNotification => {
                unraid::notify(
                    &environment,
                    "AI Agent Manager test",
                    "Notification delivery test",
                    "normal",
                )?;
                Ok(json!({"sent":true}))
            }
            InternalAction::Settings => {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::io::stdin()
                    .take(16_385)
                    .read_to_end(&mut bytes)
                    .map_err(|source| ManagerError::Io {
                        context: "cannot read settings request",
                        source,
                    })?;
                if bytes.len() > 16_384 {
                    return Err(ManagerError::Rejected(
                        "invalid_settings",
                        "settings request is too large",
                    ));
                }
                let change: configuration::SettingsChange = serde_json::from_slice(&bytes)?;
                let save = change.tool.filter(|_| change.encrypt_credentials.is_some());
                configuration::save_settings(&environment, change)?;
                if let Some(tool) = save
                    && environment.path(tool.marker()).is_file()
                {
                    return jobs::submit(&environment, tool, Operation::Backup, false, 600_000);
                }
                Ok(json!({"saved":true}))
            }
            InternalAction::Supervise { identifier } => jobs::supervise(&environment, &identifier),
            InternalAction::Worker { identifier } => Ok(serde_json::to_value(jobs::worker(
                &environment,
                &identifier,
            )?)?),
            InternalAction::Job { identifier } => Ok(serde_json::to_value(jobs::read_job(
                &environment,
                &identifier,
            )?)?),
            InternalAction::Initialize {
                tool,
                host_execution_opt_in,
            } => jobs::submit(
                &environment,
                tool,
                Operation::Initialize,
                host_execution_opt_in,
                600_000,
            ),
            #[cfg(feature = "test-support")]
            InternalAction::Probe { tool, milliseconds } => {
                jobs::submit(&environment, tool, Operation::Probe, false, milliseconds)
            }
        },
        action => {
            let (selection, operation) = match action {
                Action::Restore { tool, .. } => (tool, Operation::Restore),
                Action::Backup { tool, .. } => (tool, Operation::Backup),
                Action::Install { tool, .. } => (tool, Operation::Install),
                Action::Update { tool, .. } => (tool, Operation::Update),
                _ => unreachable!("status and private actions already matched"),
            };
            let tools = selection.tools();
            if tools.len() == 1 {
                let tool = tools[0];
                let receipt = jobs::submit(&environment, tool, operation, false, 600_000)?;
                return Ok(json!({"jobs":[{"tool":tool,"receipt":receipt}]}));
            }
            let reports: Vec<Value> = tools
                .into_iter()
                .map(|tool| {
                    match jobs::submit(&environment, tool, operation.clone(), false, 600_000) {
                        Ok(receipt) => json!({"tool":tool,"receipt":receipt}),
                        Err(error) => {
                            json!({"tool":tool,"code":error.code(),"error":error.to_string()})
                        }
                    }
                })
                .collect();
            let accepted = reports.iter().any(|report| report.get("receipt").is_some());
            Ok(json!({"jobs":reports,"accepted":accepted}))
        }
    }
}

fn main() {
    if std::env::args_os()
        .next()
        .is_some_and(|arg| std::path::Path::new(&arg).ends_with("herdr-core"))
    {
        if Environment::from_process()
            .and_then(|env| herdr::connect(&env))
            .is_err()
        {
            std::process::exit(1)
        }
        return;
    }
    let arguments = Arguments::parse();
    if !matches!(arguments.command, Action::Launch { .. }) {
        rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    }
    match run(arguments) {
        Ok(value) => {
            println!("{value}");
            if value["accepted"] == false || value["checks_passed"] == false {
                std::process::exit(1);
            }
        }
        Err(error) => {
            eprintln!(
                "{}",
                json!({"code": error.code(), "error": error.to_string()})
            );
            std::process::exit(1);
        }
    }
}

fn submit_version(
    environment: &Environment,
    tool: Tool,
    version: String,
    confirm: bool,
    action: fn(String) -> Operation,
) -> Result<serde_json::Value> {
    if !confirm || operations::version_numbers(&version).is_none() {
        return Err(ManagerError::Rejected(
            "invalid_version",
            "confirm a numeric release",
        ));
    }
    jobs::submit(environment, tool, action(version), false, 600_000)
}
