//! MCP checkpoints are separate from installer backups. An ID identifies
//! the exact manifest and the two file revisions, never a client-supplied path.
use crate::{
    config_store::{pin_directory, read_limited, revision, State, MAX_BYTES, MISSING},
    model, settings,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const ERROR: &str = "MCP 备份无效或无法读取";
const PREFIX: &str = "mcp-";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    before: String,
    after: String,
    created_ms: u64,
    nonce: String,
}

pub(super) fn valid_id(id: &str, length: usize) -> bool {
    id.len() == length
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

fn root() -> PathBuf {
    model::data_dir().join("backups")
}

fn read(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    read_limited(path, limit)
        .map_err(io::Error::other)?
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

struct Backup {
    entry: Record,
    dir: PathBuf,
    _pins: Vec<File>,
}

fn record(id: &str) -> Option<Backup> {
    if !valid_id(id, 64) {
        return None;
    }
    let dir = root().join(format!("{PREFIX}{id}"));
    let pins = pin_directory(&dir, false).ok()??;
    let raw = read(&dir.join("record.json"), 2048).ok()?;
    if revision(Some(&raw)) != id {
        return None;
    }
    let entry: Record = serde_json::from_slice(&raw).ok()?;
    if [&entry.before, &entry.after]
        .iter()
        .any(|v| v.as_str() != MISSING && !valid_id(v, 64))
    {
        return None;
    }
    Some(Backup {
        entry,
        dir,
        _pins: pins,
    })
}

pub(super) fn list() -> Result<Value, &'static str> {
    let empty = json!({"backups":[]});
    if !super::catalog::has_local_root() {
        return Ok(empty);
    }
    let state = crate::config_store::load().map_err(|_| "无法校验当前配置")?;
    let Some(_pins) = pin_directory(&root(), false).map_err(|_| ERROR)? else {
        return Ok(empty);
    };
    let mut items = Vec::new();
    for item in fs::read_dir(root()).map_err(|_| ERROR)? {
        let name = item.map_err(|_| ERROR)?.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix(PREFIX)) else {
            continue;
        };
        if let Some(Backup { entry, .. }) = record(id) {
            items.push((
                entry.created_ms,
                id.to_string(),
                entry.after == state.revision,
            ));
        }
    }
    items.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    let backups:Vec<_>=items.into_iter().take(50).map(|(time,id,matching)| {
        json!({"backupId":id,"createdAtMs":time,"canRestore":matching && restore(&id,&state.revision).is_ok()})
    }).collect();
    Ok(json!({"backups":backups}))
}

pub(super) fn restore(id: &str, expected: &str) -> Result<Option<Vec<u8>>, &'static str> {
    let Backup { entry, dir, _pins } = record(id).ok_or(ERROR)?;
    if entry.after != expected {
        return Err("配置已发生变化，只能撤销与当前版本对应的操作");
    }
    let bytes = if entry.before == MISSING {
        None
    } else {
        Some(read(&dir.join("settings.json"), MAX_BYTES).map_err(|_| ERROR)?)
    };
    if revision(bytes.as_deref()) != entry.before {
        return Err(ERROR);
    }
    Ok(bytes)
}

fn write(path: PathBuf, data: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    if read(&path, data.len())? != data {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(super) fn save(state: &State, after: &str) -> io::Result<String> {
    let entry = Record {
        before: state.revision.clone(),
        after: after.into(),
        created_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis() as u64,
        nonce: settings::token().map_err(io::Error::other)?,
    };
    let raw = serde_json::to_vec(&entry)?;
    let id = revision(Some(&raw));
    let dir = root().join(format!("{PREFIX}{id}"));
    let _root = pin_directory(&root(), true)
        .map_err(io::Error::other)?
        .ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir(&dir)?;
    let _dir = pin_directory(&dir, false)
        .map_err(io::Error::other)?
        .ok_or(io::ErrorKind::NotFound)?;
    if let Some(bytes) = &state.bytes {
        write(dir.join("settings.json"), bytes)?;
    }
    // Publish metadata only after the complete original has been verified.
    write(dir.join("record.json"), &raw)?;
    Ok(id)
}
