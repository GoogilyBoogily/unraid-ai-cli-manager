use crate::{
    domain::{Context, ManagerError, Result, Tool},
    environment::{self, Environment},
    tools::{self, AgentPersistence},
};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

const KEY: ManagerError = ManagerError::Rejected(
    "credential_key_unavailable",
    "provide a private 32-byte key at /run/ai-cli-manager/credentials.key",
);
const INVALID: ManagerError = ManagerError::Rejected(
    "credential_unavailable",
    "credential verification failed; check the original key and saved state",
);
pub(crate) const SEALED: &str = "credential.aes";
pub(crate) fn cipher(env: &Environment) -> Result<Aes256Gcm> {
    let path = env.path("/run/ai-cli-manager/credentials.key");
    if path.parent().is_some_and(Path::is_symlink) {
        return Err(KEY);
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(|_| KEY)?;
    let meta = file.metadata().map_err(|_| KEY)?;
    if !meta.is_file()
        || meta.len() != 32
        || meta.nlink() != 1
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(KEY);
    }
    let mut key = Zeroizing::new([0u8; 32]);
    file.read_exact(&mut *key).map_err(|_| KEY)?;
    Ok(Aes256Gcm::new((&*key).into()))
}

pub(crate) fn seal(env: &Environment, context: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 12];
    fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut nonce))
        .context("cannot obtain a fresh credential nonce")?;
    let data = cipher(env)?
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: bytes,
                aad: context.as_bytes(),
            },
        )
        .map_err(|_| INVALID)?;
    let mut output = nonce.to_vec();
    output.extend(data);
    Ok(output)
}
pub(crate) fn open(env: &Environment, context: &str, data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let (nonce, msg) = data.split_at_checked(12).ok_or(INVALID)?;
    cipher(env)?
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg,
                aad: context.as_bytes(),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| INVALID)
}

fn context(tool: Tool, id: &str) -> String {
    format!(
        "native-v1/{}/{id}/{}",
        tool.name(),
        tool.persistence().credential.expect("native credentials")
    )
}
pub(crate) fn capture(
    env: &Environment,
    tool: Tool,
    generation: &Path,
    id: &str,
    deadline: std::time::Instant,
) -> Result<bool> {
    let Some(relative) = tool.persistence().credential else {
        return Ok(false);
    };
    let source = env.path("/root").join(relative);
    if !tools::entry_exists(&source)? {
        return Ok(false);
    }
    if !source.is_file()
        || source
            .canonicalize()
            .context("cannot resolve native credentials")?
            != source
    {
        return Err(INVALID);
    }
    let temp =
        tempfile::tempdir_in(env.path("/root")).context("cannot stage credentials in RAM")?;
    let input = if tool == Tool::Opencode {
        let copy = temp.path().join("opencode.db");
        crate::sqlite::backup_database(&source, &copy, deadline)?;
        copy
    } else {
        source
    };
    let bytes = Zeroizing::new(fs::read(input).context("cannot read native credential")?);
    if tool != Tool::Opencode {
        serde_json::from_slice::<serde_json::Value>(&bytes)?;
    }
    environment::write_bytes(
        &generation.join(SEALED),
        &seal(env, &context(tool, id), &bytes)?,
    )?;
    Ok(true)
}
pub(crate) fn read(
    env: &Environment,
    tool: Tool,
    generation: &Path,
    id: &str,
) -> Result<Zeroizing<Vec<u8>>> {
    let path = generation.join(SEALED);
    if !path
        .symlink_metadata()
        .context("missing encrypted credential")?
        .is_file()
    {
        return Err(INVALID);
    }
    open(
        env,
        &context(tool, id),
        &fs::read(path).context("cannot read sealed credential")?,
    )
}
pub(crate) fn materialize(
    env: &Environment,
    tool: Tool,
    generation: &Path,
    id: &str,
    home: &Path,
) -> Result<()> {
    let bytes = read(env, tool, generation, id)?;
    let path = home.join(tool.persistence().credential.ok_or(INVALID)?);
    if path
        .ancestors()
        .take_while(|dir| *dir != home)
        .any(Path::is_symlink)
    {
        return Err(INVALID);
    }
    environment::write_bytes(&path, &bytes)?;
    if tool == Tool::Opencode {
        crate::sqlite::validate_database(&path)?
    }
    Ok(())
}
pub(crate) fn sanitize_opencode(home: &Path) -> Result<()> {
    let path = home.join(Tool::Opencode.persistence().credential.ok_or(INVALID)?);
    if !tools::entry_exists(&path)? {
        return Ok(());
    }
    if path
        .canonicalize()
        .context("cannot verify staged database")?
        != path
    {
        return Err(INVALID);
    }
    let db = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON; BEGIN IMMEDIATE;")?;
    for (table, update) in AUTH_TABLES {
        if has_table(&db, table)? {
            db.execute_batch(update)?;
        }
    }
    db.execute_batch("COMMIT; PRAGMA wal_checkpoint(FULL);")?;
    drop(db);
    crate::sqlite::validate_database(&path)
}

pub(crate) fn revoke(root: &Path) -> Result<()> {
    environment::replace_json(
        &root.join("authentication.json"),
        &serde_json::json!({"valid_for":[]}),
    )
}

const AUTH_TABLES: [(&str, &str); 5] = [
    (
        "account_state",
        "UPDATE account_state SET active_account_id=NULL,active_org_id=NULL",
    ),
    (
        "account",
        "UPDATE account SET access_token='',refresh_token='',token_expiry=0",
    ),
    (
        "control_account",
        "UPDATE control_account SET active=0,access_token='',refresh_token='',token_expiry=0",
    ),
    ("credential", "UPDATE credential SET active=0,value='{}'"),
    ("env_secret", "UPDATE env_secret SET value=''"),
];

fn has_table(db: &rusqlite::Connection, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
        [name],
        |row| row.get(0),
    )?)
}

// Conversation writes share the same WAL as account changes.
pub(crate) fn opencode_identity(path: &Path, saved: bool) -> Result<Zeroizing<Vec<u8>>> {
    use rusqlite::types::ValueRef;
    let db = crate::sqlite::readonly(path, saved)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; BEGIN")?;
    let mut bytes = Zeroizing::new(Vec::new());
    for (table, _) in AUTH_TABLES {
        if !has_table(&db, table)? {
            continue;
        }
        bytes.extend_from_slice(table.as_bytes());
        let mut statement = db.prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))?;
        let columns = statement.column_count();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            bytes.push(0);
            for i in 0..columns {
                let value = row.get_ref(i)?;
                bytes.push(value.data_type() as u8 + 1);
                match value {
                    ValueRef::Null => (),
                    ValueRef::Integer(n) => bytes.extend_from_slice(&n.to_le_bytes()),
                    ValueRef::Real(n) => bytes.extend_from_slice(&n.to_le_bytes()),
                    ValueRef::Blob(b) | ValueRef::Text(b) => {
                        bytes.extend_from_slice(&b.len().to_le_bytes());
                        bytes.extend_from_slice(b);
                    }
                }
                if bytes.len() > 8 * 1024 * 1024 {
                    return Err(INVALID);
                }
            }
        }
    }
    Ok(bytes)
}
