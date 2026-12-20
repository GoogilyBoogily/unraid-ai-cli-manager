use super::{Environment, Tool, Value, tools};
use crate::tools::AgentPersistence;
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::{
    fs::File,
    io::Read,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Evidence {
    Unsupported,
    MissingOrExternal,
    Invalid,
    Unknown,
    Unverified,
    RefreshRequired,
    Expired,
}

impl Evidence {
    pub(super) fn allows_attempt(self) -> bool {
        matches!(self, Self::Unverified | Self::RefreshRequired)
    }
}

// Keep schema 1's file-presence indicator separate from local expiry evidence.
// Status never runs login commands, refreshes tokens or returns credential fields.
pub(super) fn inspect(environment: &Environment, tool: Tool) -> (&'static str, Evidence) {
    let Some(relative) = tool.persistence().credential else {
        return ("unsupported", Evidence::Unsupported);
    };
    let home = environment.path("/root");
    let path = home.join(relative);
    let missing = ("missing_or_external", Evidence::MissingOrExternal);
    let unknown = ("unknown", Evidence::Unknown);
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return missing,
        Err(_) => return unknown,
    };
    if metadata.is_symlink() {
        return missing;
    }
    if !metadata.is_file() || metadata.len() == 0 {
        return ("invalid", Evidence::Invalid);
    }
    if tool == Tool::Opencode {
        let Ok(db) = tools::opencode_database(&home.join(tool.persistence().state), false) else {
            return unknown;
        };
        return match db.query_row(
            "SELECT EXISTS(SELECT 1 FROM credential WHERE active=1)",
            [],
            |row| row.get::<_, bool>(0),
        ) {
            Ok(true) => ("file_present", Evidence::Unverified),
            Ok(false) => missing,
            Err(_) => unknown,
        };
    }
    let evidence = json_evidence(&path, tool);
    if tool == Tool::Pi {
        match evidence {
            Evidence::MissingOrExternal => return missing,
            Evidence::Unknown | Evidence::Invalid => return ("unknown", evidence),
            _ => {}
        }
    }
    ("file_present", evidence)
}

fn json_evidence(path: &std::path::Path, tool: Tool) -> Evidence {
    const LIMIT: usize = 1024 * 1024;
    let Ok(fd) = openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    ) else {
        return Evidence::Unknown;
    };
    let file = File::from(fd);
    let Ok(metadata) = file.metadata() else {
        return Evidence::Unknown;
    };
    if !metadata.is_file() || metadata.len() > LIMIT as u64 {
        return Evidence::Unknown;
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(metadata.len() as usize));
    if file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).is_err() || bytes.len() > LIMIT {
        return Evidence::Unknown;
    }
    let Ok(Value::Object(object)) = serde_json::from_slice(&bytes) else {
        return Evidence::Invalid;
    };
    if object.values().all(Value::is_null) {
        return Evidence::MissingOrExternal;
    }
    if tool == Tool::Claude
        && let Some(oauth) = object.get("claudeAiOauth")
    {
        return claude_oauth(oauth);
    }
    if tool == Tool::Codex {
        let has_key = ["OPENAI_API_KEY", "personal_access_token", "token"]
            .iter()
            .any(|key| object.get(*key).is_some_and(nonempty));
        let has_identity = ["agent_identity", "bedrock_api_key", "bedrock_access_keys"]
            .iter()
            .any(|key| object.get(*key).is_some_and(|v| !v.is_null()));
        if !has_key && !has_identity {
            return match object.get("tokens") {
                None | Some(Value::Null) => Evidence::MissingOrExternal,
                Some(tokens) if nonempty(&tokens["access_token"]) => Evidence::Unverified,
                Some(tokens) if nonempty(&tokens["refresh_token"]) => Evidence::RefreshRequired,
                Some(_) => Evidence::Invalid,
            };
        }
    }
    // Other agents may have multiple accounts or opaque tokens. File timestamps
    // and last-refresh dates don't establish the current account's expiry.
    Evidence::Unverified
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|v| !v.trim().is_empty())
}

fn claude_oauth(oauth: &Value) -> Evidence {
    let present = |field: &str| nonempty(&oauth[field]);
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return Evidence::Unknown;
    };
    let now = now.as_millis();
    let expired = |v: u64| u128::from(v) <= now;
    let access = present("accessToken");
    if access {
        match oauth.get("expiresAt") {
            None | Some(Value::Null) => return Evidence::Unverified,
            Some(value) => match value.as_u64() {
                None => return Evidence::Unknown,
                Some(ms) if !expired(ms) => return Evidence::Unverified,
                _ => {}
            },
        }
    }
    if present("refreshToken") {
        return match oauth.get("refreshTokenExpiresAt") {
            None | Some(Value::Null) => Evidence::RefreshRequired,
            Some(value) => match value.as_u64() {
                None => Evidence::Unknown,
                Some(ms) if expired(ms) => Evidence::Expired,
                _ => Evidence::RefreshRequired,
            },
        };
    }
    if access {
        Evidence::Expired
    } else {
        Evidence::Invalid
    }
}
