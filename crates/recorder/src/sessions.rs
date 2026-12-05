//! Session folders: naming new ones and finding existing ones.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::RecorderError;
use crate::manifest::{SessionManifest, SessionState};

/// One session folder found under the sessions root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionInfo {
    pub dir: PathBuf,
    pub title: String,
    pub state: SessionState,
    pub frames_written: u64,
    pub started_at_unix_ms: u64,
}

/// Local date and time as (year, month, day, hour, minute).
pub type LocalMinute = (i32, u32, u32, u32, u32);

/// The current local time, to the minute.
pub fn local_now() -> LocalMinute {
    // SAFETY: time() and localtime_r() only write into values we own.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        (
            tm.tm_year + 1900,
            (tm.tm_mon + 1) as u32,
            tm.tm_mday as u32,
            tm.tm_hour as u32,
            tm.tm_min as u32,
        )
    }
}

const MAX_TITLE_CHARS: usize = 80;

/// `"2026-12-05 18.30 <title>"`. `/` and `:` (not allowed in macOS folder names) become
/// `-`, whitespace collapses, leading dots are dropped so the folder is never hidden,
/// and an empty title becomes `Kayıt`.
pub fn folder_name(title: &str, (y, mo, d, h, mi): LocalMinute) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | ':' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let mut title = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    title = title.trim_start_matches('.').trim().to_string();
    if title.is_empty() {
        title = "Kayıt".to_string();
    }
    let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
    format!("{y:04}-{mo:02}-{d:02} {h:02}.{mi:02} {}", title.trim_end())
}

/// `root/name`, or `root/name 2`, `root/name 3`… if that already exists.
pub fn unique_dir(root: &Path, name: &str) -> PathBuf {
    let first = root.join(name);
    if !first.exists() {
        return first;
    }
    (2u32..)
        .map(|n| root.join(format!("{name} {n}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Every immediate subfolder of `root` with a readable `session.json`, newest first.
/// A missing root is an empty list; unreadable folders are skipped.
pub fn scan(root: &Path) -> Result<Vec<SessionInfo>, RecorderError> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut sessions: Vec<SessionInfo> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|dir| {
            let manifest = SessionManifest::read(&dir).ok()?;
            let title = manifest.title.clone().unwrap_or_else(|| {
                dir.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            Some(SessionInfo {
                title,
                state: manifest.state,
                frames_written: manifest.frames_written,
                started_at_unix_ms: manifest.started_at_unix_ms,
                dir,
            })
        })
        .collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.started_at_unix_ms));
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::tests_support::manifest_with;

    const AT: LocalMinute = (2026, 12, 5, 18, 30);

    #[test]
    fn folder_name_sanitizes() {
        assert_eq!(
            folder_name("Bölüm 1/2: Giriş", AT),
            "2026-12-05 18.30 Bölüm 1-2- Giriş"
        );
        assert_eq!(folder_name("   ", AT), "2026-12-05 18.30 Kayıt");
        assert_eq!(folder_name("..gizli", AT), "2026-12-05 18.30 gizli");
        assert_eq!(folder_name("a\tb\n c", AT), "2026-12-05 18.30 a b c");
        assert_eq!(folder_name(&"x".repeat(200), AT).len(), 17 + 80);
    }

    #[test]
    fn unique_dir_appends_counter() {
        let root = tempfile::tempdir().unwrap();
        let first = unique_dir(root.path(), "s");
        assert_eq!(first, root.path().join("s"));
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(root.path().join("s 2")).unwrap();
        assert_eq!(unique_dir(root.path(), "s"), root.path().join("s 3"));
    }

    #[test]
    fn scan_lists_sessions_newest_first_and_skips_junk() {
        let root = tempfile::tempdir().unwrap();
        for (name, started, title) in [("old", 1_000, None), ("new", 2_000, Some("Bölüm 2"))] {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            let mut m = manifest_with(SessionState::Recording);
            m.started_at_unix_ms = started;
            m.title = title.map(str::to_string);
            m.write_atomic(&dir).unwrap();
        }
        std::fs::create_dir(root.path().join("empty")).unwrap();
        std::fs::write(root.path().join("file.txt"), b"x").unwrap();
        let bad = root.path().join("bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("session.json"), b"{").unwrap();

        let found = scan(root.path()).unwrap();
        let titles: Vec<&str> = found.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Bölüm 2", "old"]);
        assert_eq!(found[0].state, SessionState::Recording);
    }

    #[test]
    fn scan_missing_root_is_empty() {
        let root = tempfile::tempdir().unwrap();
        assert!(scan(&root.path().join("nope")).unwrap().is_empty());
    }
}
