//! Shared settings snapshots and compare-and-replace for the editor and MCP.
use crate::{
    model::{self, Config},
    render, settings,
};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
};

pub const CONFLICT: &str = "设置版本已变化";
pub const MISSING: &str = "missing";
pub(crate) const MAX_BYTES: usize = 16 * 1024 * 1024;
const INVALID: &str = "本地轮盘配置无效";
const READ: &str = "无法读取本地轮盘配置";
const WRITE: &str = "无法保存本地轮盘配置";
const DIRECTORY: &str = "无法使用本地轮盘配置目录";
const BUSY: &str = "设置保存忙，请重试";
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

pub struct State {
    pub config: Config,
    pub bytes: Option<Vec<u8>>,
    pub revision: String,
}

pub fn revision(bytes: Option<&[u8]>) -> String {
    match bytes {
        Some(bytes) => format!("{:x}", Sha256::digest(bytes)),
        None => MISSING.into(),
    }
}

fn directory() -> Result<PathBuf, String> {
    if !env::var_os("LOCALAPPDATA").is_some_and(|dir| Path::new(&dir).is_absolute()) {
        return Err(DIRECTORY.into());
    }
    Ok(model::data_dir())
}

// Open each component without following reparse points. Keep the handles
// without FILE_SHARE_DELETE until the whole operation has finished.
pub(crate) fn pin_directory(dir: &Path, create: bool) -> Result<Option<Vec<File>>, String> {
    let mut pins = Vec::new();
    for path in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let open = || {
            OpenOptions::new()
                .access_mode(0)
                .share_mode(1 | 2) // FILE_SHARE_READ | FILE_SHARE_WRITE
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(path)
        };
        let file = match open() {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                if let Err(e) = fs::create_dir(path) {
                    if e.kind() != ErrorKind::AlreadyExists {
                        return Err(DIRECTORY.into());
                    }
                }
                open().map_err(|_| DIRECTORY)?
            }
            Err(_) => return Err(DIRECTORY.into()),
        };
        let meta = file.metadata().map_err(|_| DIRECTORY)?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(DIRECTORY.into());
        }
        pins.push(file);
    }
    Ok(Some(pins))
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    read_limited(path, MAX_BYTES)
}

pub(crate) fn read_limited(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let file = match OpenOptions::new()
        .read(true)
        .share_mode(1 | 4) // FILE_SHARE_READ | FILE_SHARE_DELETE for atomic replacements
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(READ.into()),
    };
    let meta = file.metadata().map_err(|_| READ)?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || meta.len() > limit as u64
    {
        return Err(INVALID.into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| READ)?;
    if bytes.len() > limit {
        return Err(INVALID.into());
    }
    Ok(Some(bytes))
}

fn decode(bytes: &[u8]) -> Result<Config, String> {
    if bytes.len() > MAX_BYTES {
        return Err(INVALID.into());
    }
    let config: Config = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    config.validate().map_err(|_| INVALID)?;
    Ok(config)
}

fn snapshot(bytes: Option<Vec<u8>>) -> Result<State, String> {
    Ok(State {
        config: bytes
            .as_deref()
            .map(decode)
            .transpose()?
            .unwrap_or_default(),
        revision: revision(bytes.as_deref()),
        bytes,
    })
}

pub fn load() -> Result<State, String> {
    let dir = directory()?;
    let Some(_pins) = pin_directory(&dir, false)? else {
        return snapshot(None);
    };
    snapshot(read_bytes(&dir.join("settings.json"))?)
}

struct Writer(HANDLE);

impl Writer {
    fn acquire(dir: &Path) -> Result<Self, String> {
        let path = fs::canonicalize(dir).map_err(|_| DIRECTORY)?;
        let key = Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes());
        let name = render::wide(&format!(r"Local\ResolveWheel.Settings.{key:x}"));
        unsafe {
            let handle = CreateMutexW(null(), 0, name.as_ptr());
            if handle.is_null() {
                return Err(BUSY.into());
            }
            // Even after an abandoned lock, read and validate the current
            // snapshot before considering the caller's proposed change.
            match WaitForSingleObject(handle, 5000) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
                _ => {
                    CloseHandle(handle);
                    Err(BUSY.into())
                }
            }
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub fn commit(
    expected: &str,
    next: Option<&[u8]>,
    before_replace: impl FnOnce(&State) -> Result<(), String>,
) -> Result<String, String> {
    commit_in(&directory()?, expected, next, before_replace)
}

fn commit_in(
    dir: &Path,
    expected: &str,
    next: Option<&[u8]>,
    before_replace: impl FnOnce(&State) -> Result<(), String>,
) -> Result<String, String> {
    if let Some(bytes) = next {
        decode(bytes)?;
    }
    let Some(_pins) = pin_directory(dir, expected == MISSING && next.is_some())? else {
        return if expected == MISSING {
            Ok(MISSING.into())
        } else {
            Err(CONFLICT.into())
        };
    };
    let _writer = Writer::acquire(dir)?;
    let path = dir.join("settings.json");
    let current = snapshot(read_bytes(&path)?)?;
    if current.revision != expected {
        return Err(CONFLICT.into());
    }
    if current.bytes.as_deref() == next {
        return Ok(current.revision);
    }
    let new_revision = revision(next);
    let prepare = || -> Result<(), String> {
        before_replace(&current)?;
        // Catch intervening edits by programs that don't use our mutex.
        if read_bytes(&path)? != current.bytes {
            return Err(CONFLICT.into());
        }
        Ok(())
    };
    if let Some(bytes) = next {
        let temp = dir.join(format!("settings.{}.tmp", settings::token()?));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&temp)
            .map_err(|_| WRITE)?;
        let result = (|| -> Result<(), String> {
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| WRITE)?;
            prepare()?;
            drop(file);
            fs::rename(&temp, &path).map_err(|_| WRITE.into())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result?;
    } else {
        // Only a rollback to a previously absent file should request deletion.
        prepare()?;
        fs::remove_file(path).map_err(|_| WRITE)?;
    }
    Ok(new_revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir() -> PathBuf {
        env::temp_dir().join(format!("轮盘 rw-{}", settings::token().unwrap()))
    }

    fn unexpected_backup(_: &State) -> Result<(), String> {
        panic!("A rejected or unchanged write must not run the backup")
    }

    #[test]
    fn first_save_no_op_and_restore_absence() {
        let dir = test_dir();
        let path = dir.join("settings.json");
        assert_ne!(revision(None), revision(Some(b"")));
        let data = br#"{"radius":211}"#;
        let saved = commit_in(&dir, MISSING, Some(data), |s| {
            assert!(s.bytes.is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(saved, revision(Some(data)));
        assert_eq!(fs::read(&path).unwrap(), data);
        assert_eq!(
            commit_in(&dir, &saved, Some(data), unexpected_backup).unwrap(),
            saved
        );
        assert_eq!(
            commit_in(&dir, MISSING, Some(data), unexpected_backup).unwrap_err(),
            CONFLICT
        );
        let restored = commit_in(&dir, &saved, None, |s| {
            assert_eq!(s.bytes.as_deref(), Some(data.as_slice()));
            assert_eq!(s.config.radius, 211);
            Ok(())
        })
        .unwrap();
        assert_eq!(restored, MISSING);
        assert!(!path.exists());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn failed_backup_and_intervening_edit_leave_no_staged_file() {
        let dir = test_dir();
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, b"{}").unwrap();
        let initial = revision(Some(b"{}"));
        let next = Some(br#"{"radius":203}"#.as_slice());
        assert_eq!(
            commit_in(&dir, &initial, next, |_| Err("failed".into())).unwrap_err(),
            "failed"
        );
        assert_eq!(fs::read(&path).unwrap(), b"{}");
        let lost = commit_in(&dir, &initial, next, |_| {
            // Even a formatting-only change has a distinct on-disk revision.
            fs::write(&path, b"{}\n").unwrap();
            Ok(())
        });
        assert_eq!(lost.unwrap_err(), CONFLICT);
        assert_eq!(fs::read(&path).unwrap(), b"{}\n");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn invalid_or_oversized_settings_are_never_replaced() {
        let dir = test_dir();
        let invalid = Some(br#"{"radius":0}"#.as_slice());
        assert!(commit_in(&dir, MISSING, invalid, unexpected_backup).is_err());
        assert!(!dir.exists());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, b"{").unwrap();
        assert!(commit_in(&dir, &revision(Some(b"{")), None, unexpected_backup).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{");
        File::create(&path)
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert!(read_bytes(&path).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn two_writers_with_one_base_revision_cannot_both_commit() {
        let dir = test_dir();
        let path = dir.join("settings.json");
        fs::create_dir(&dir).unwrap();
        fs::write(&path, b"{}").unwrap();
        let initial = revision(Some(b"{}"));
        let ready = std::sync::Barrier::new(2);
        let attempt = |bytes: &[u8]| {
            ready.wait();
            commit_in(&dir, &initial, Some(bytes), |_| Ok(()))
        };
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| attempt(br#"{"radius":210}"#));
            let b = attempt(br#"{"radius":240}"#);
            (a.join().unwrap(), b)
        });
        let (ok, stale) = if a.is_ok() { (a, b) } else { (b, a) };
        assert_eq!(ok.unwrap(), revision(Some(&fs::read(&path).unwrap())));
        assert_eq!(stale.unwrap_err(), CONFLICT);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
