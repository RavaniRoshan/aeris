//! Profile storage (browser process only): per-origin `localStorage` areas persisted under a
//! profile directory. Renderers never see paths; the browser applies writes to the origin of
//! the document it loaded (never an origin named by the renderer).
//!
//! File format: one file per origin (name = hex of the origin serialization), lines of
//! `key<TAB>value` with `\\`, `\t`, `\n`, `\r` escaped. Writes are atomic (temp file + rename).
//! Quota: 5 MiB of key+value UTF-16 code units per origin (Web Storage "5 MB" convention),
//! counted in UTF-16 units like browsers.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

pub const QUOTA_UNITS: usize = 5 * 1024 * 1024;

pub struct Profile {
    dir: PathBuf,
}

#[derive(Debug, PartialEq)]
pub enum StorageError {
    Quota,
    Io(String),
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

fn unesc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(x) => o.push(x),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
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
        std::fs::create_dir_all(&ls).map_err(|e| StorageError::Io(e.to_string()))?;
        Ok(Profile {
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

    pub fn load(&self, origin: &str) -> Area {
        let Ok(text) = std::fs::read_to_string(self.path(origin)) else {
            return Area::default();
        };
        let mut a = Area::default();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('\t') {
                a.items.push((unesc(k), unesc(v)));
            }
        }
        a
    }

    pub fn save(&self, origin: &str, a: &Area) -> Result<(), StorageError> {
        let p = self.path(origin);
        if a.items.is_empty() {
            let _ = std::fs::remove_file(&p);
            return Ok(());
        }
        let mut out = String::new();
        for (k, v) in &a.items {
            out.push_str(&esc(k));
            out.push('\t');
            out.push_str(&esc(v));
            out.push('\n');
        }
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, out).map_err(|e| StorageError::Io(e.to_string()))?;
        std::fs::rename(&tmp, &p).map_err(|e| StorageError::Io(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persist_escape_and_quota() {
        let dir = std::env::temp_dir().join(format!("aeris-storage-{}", std::process::id()));
        let p = Profile::open(&dir).unwrap();
        let mut a = p.load("http://127.0.0.1:8000");
        assert!(a.items.is_empty());
        a.set("k\t1", Some("line\nnext \\ end")).unwrap();
        a.set("b", Some("2")).unwrap();
        a.set("b", Some("3")).unwrap();
        p.save("http://127.0.0.1:8000", &a).unwrap();
        let b = p.load("http://127.0.0.1:8000");
        assert_eq!(
            b.items,
            vec![
                ("k\t1".into(), "line\nnext \\ end".into()),
                ("b".into(), "3".into())
            ]
        );
        assert!(
            p.load("http://127.0.0.1:9000").items.is_empty(),
            "origins are separate"
        );
        let big = "x".repeat(QUOTA_UNITS);
        assert_eq!(a.clone().set("z", Some(&big)), Err(StorageError::Quota));
        a.set("k\t1", None).unwrap();
        assert_eq!(a.items.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
