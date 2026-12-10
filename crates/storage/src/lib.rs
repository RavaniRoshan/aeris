//! Profile storage (browser process only): per-origin `localStorage` areas persisted under a
//! profile directory. Renderers never see paths; the browser applies writes to the origin of
//! the document it loaded (never an origin named by the renderer).
//!
//! File format: one file per origin (name = hex of the origin serialization), lines of
//! `key<TAB>value` with `\\`, `\t`, `\n`, `\r` escaped. Writes are atomic (temp file + rename).
//! Quota: 5 MiB of key+value UTF-16 code units per origin (Web Storage "5 MB" convention),
//! counted in UTF-16 units like browsers.
#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const QUOTA_UNITS: usize = 5 * 1024 * 1024;

const HEADER: &str = "#aeris-local-storage 1\n";
// Three UTF-8 bytes per UTF-16 unit plus two delimiters per distinct (possibly empty) key.
const MAX_DISK_BYTES: usize = HEADER.len() + 5 * QUOTA_UNITS + 2;

pub struct Profile {
    _owner: File,
    writer: Mutex<()>,
    dir: PathBuf,
}

#[derive(Debug, PartialEq)]
pub enum StorageError {
    Quota,
    Io(io::ErrorKind),
    InvalidData,
    InUse,
}

impl From<io::Error> for StorageError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.kind())
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn regular_or_missing(path: &Path) -> Result<bool, StorageError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(StorageError::InvalidData),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn private_options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.write(true);
    #[cfg(unix)]
    opts.mode(0o600);
    opts
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

fn unesc(s: &str) -> Result<String, StorageError> {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some('\\') => o.push('\\'),
                _ => return Err(StorageError::InvalidData),
            }
        } else if matches!(c, '\t' | '\r') {
            return Err(StorageError::InvalidData);
        } else {
            o.push(c);
        }
    }
    Ok(o)
}

/// One origin's storage area (insertion-ordered, like browsers' key() order in practice).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Area {
    pub items: Vec<(String, String)>,
}

impl Area {
    pub fn used(&self) -> usize {
        self.items.iter().map(|(k, v)| units(k) + units(v)).sum()
    }
    /// setItem / removeItem (None).
    pub fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), StorageError> {
        let pos = self.items.iter().position(|(k, _)| k == key);
        match value {
            None => {
                if let Some(p) = pos {
                    self.items.remove(p);
                }
            }
            Some(v) => {
                let old = pos
                    .map(|p| units(&self.items[p].1) + units(key))
                    .unwrap_or(0);
                if self.used() - old + units(key) + units(v) > QUOTA_UNITS {
                    return Err(StorageError::Quota);
                }
                match pos {
                    Some(p) => self.items[p].1 = v.to_string(),
                    None => self.items.push((key.to_string(), v.to_string())),
                }
            }
        }
        Ok(())
    }
}

impl Profile {
    /// Open (creating) a profile directory.
    pub fn open(dir: &Path) -> Result<Profile, StorageError> {
        let ls = dir.join("local-storage");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(dir)?;
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir() {
            return Err(StorageError::InvalidData);
        }
        #[cfg(unix)]
        if meta.permissions().mode() & 0o022 != 0 {
            return Err(StorageError::InvalidData);
        }
        builder.create(&ls)?;
        if !fs::symlink_metadata(&ls)?.is_dir() {
            return Err(StorageError::InvalidData);
        }
        #[cfg(unix)]
        fs::set_permissions(&ls, fs::Permissions::from_mode(0o700))?;
        let lock = ls.join(".lock");
        regular_or_missing(&lock)?;
        let owner = private_options().read(true).create(true).open(lock)?;
        match owner.try_lock() {
            Ok(()) => (),
            Err(fs::TryLockError::WouldBlock) => return Err(StorageError::InUse),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        remove_if_present(&ls.join(".pending"))?;
        Ok(Profile {
            _owner: owner,
            writer: Mutex::new(()),
            dir: dir.to_path_buf(),
        })
    }

    /// Default profile location: `$AERIS_PROFILE`, else `$XDG_DATA_HOME/aeris/profile`, else
    /// `~/.local/share/aeris/profile`.
    pub fn default_dir() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("AERIS_PROFILE") {
            return Some(PathBuf::from(p));
        }
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
        Some(base.join("aeris/profile"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, origin: &str) -> PathBuf {
        let hex: String = origin.bytes().map(|b| format!("{b:02x}")).collect();
        self.dir.join("local-storage").join(hex)
    }

    pub fn load(&self, origin: &str) -> Result<Area, StorageError> {
        let path = self.path(origin);
        if !regular_or_missing(&path)? {
            return Ok(Area::default());
        }
        let mut text = String::new();
        File::open(path)?
            .take((MAX_DISK_BYTES + 1) as u64)
            .read_to_string(&mut text)?;
        if text.len() > MAX_DISK_BYTES {
            return Err(StorageError::Quota);
        }
        let records = text.strip_prefix(HEADER).unwrap_or(&text);
        let mut area = Area::default();
        let mut keys = HashSet::new();
        let mut used = 0;
        for row in records.split_inclusive('\n') {
            let (k, v) = row
                .strip_suffix('\n')
                .and_then(|line| line.split_once('\t'))
                .ok_or(StorageError::InvalidData)?;
            let key = unesc(k)?;
            let value = unesc(v)?;
            if !keys.insert(k) {
                return Err(StorageError::InvalidData);
            }
            used += units(&key) + units(&value);
            if used > QUOTA_UNITS {
                return Err(StorageError::Quota);
            }
            area.items.push((key, value));
        }
        Ok(area)
    }

    pub fn set(&self, origin: &str, key: &str, value: Option<&str>) -> Result<(), StorageError> {
        self.update(origin, |a| a.set(key, value))
    }

    pub fn clear(&self, origin: &str) -> Result<(), StorageError> {
        self.update(origin, |a| {
            a.items.clear();
            Ok(())
        })
    }

    fn update(
        &self,
        origin: &str,
        change: impl FnOnce(&mut Area) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let _guard = self.writer.lock().map_err(|_| StorageError::InvalidData)?;
        let mut area = self.load(origin)?;
        change(&mut area)?;
        self.save(origin, &area)
    }

    fn save(&self, origin: &str, area: &Area) -> Result<(), StorageError> {
        let path = self.path(origin);
        let directory = self.dir.join("local-storage");
        if area.items.is_empty() {
            remove_if_present(&path)?;
        } else {
            let pending = directory.join(".pending");
            let file = private_options().create_new(true).open(&pending)?;
            let write = || -> io::Result<()> {
                let mut out = io::BufWriter::new(file);
                out.write_all(HEADER.as_bytes())?;
                for (k, v) in &area.items {
                    writeln!(out, "{}\t{}", esc(k), esc(v))?;
                }
                out.flush()?;
                out.get_ref().sync_all()?;
                drop(out);
                fs::rename(&pending, path)
            };
            if let Err(e) = write() {
                remove_if_present(&pending)?;
                return Err(e.into());
            }
        }
        #[cfg(unix)]
        File::open(directory)?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persist_escape_and_quota() {
        let dir = std::env::temp_dir().join(format!("aeris-storage-{}", std::process::id()));
        let p = Profile::open(&dir).unwrap();
        let mut a = p.load("http://127.0.0.1:8000").unwrap();
        assert!(a.items.is_empty());
        a.set("k\t1", Some("line\nnext \\ end")).unwrap();
        a.set("b", Some("2")).unwrap();
        a.set("b", Some("3")).unwrap();
        p.save("http://127.0.0.1:8000", &a).unwrap();
        let b = p.load("http://127.0.0.1:8000").unwrap();
        assert_eq!(
            b.items,
            vec![
                ("k\t1".into(), "line\nnext \\ end".into()),
                ("b".into(), "3".into())
            ]
        );
        assert!(
            p.load("http://127.0.0.1:9000").unwrap().items.is_empty(),
            "origins are separate"
        );
        let big = "x".repeat(QUOTA_UNITS);
        assert_eq!(a.clone().set("z", Some(&big)), Err(StorageError::Quota));
        a.set("k\t1", None).unwrap();
        assert_eq!(a.items.len(), 1);
        drop(p);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exclusive_profile_releases_lock_on_close() {
        let dir = std::env::temp_dir().join(format!("aeris-store-lock-{}", std::process::id()));
        let first = Profile::open(&dir).unwrap();
        assert!(Profile::open(&dir).is_err());
        drop(first);
        drop(Profile::open(&dir).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_storage_files_and_directory() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("aeris-store-mode-{}", std::process::id()));
        let p = Profile::open(&dir).unwrap();
        let mut a = Area::default();
        a.set("k", Some("v")).unwrap();
        p.save("origin", &a).unwrap();
        for path in [&dir, &dir.join("local-storage"), &p.path("origin")] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        drop(p);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
