//! "Очистить": the Recycle Bin of the system drive, the user's temporary
//! files and Windows Update's downloaded packages - the places Windows' own
//! Disk Cleanup empties too. Careful by design:
//!
//! - only these folders, checked by their known paths (never a path from
//!   the user or a file), and never the folder itself, only what is in it;
//! - only files untouched for KEEP (a running program's temporary files
//!   are recent or in use; a file in use is skipped);
//! - links and junctions are neither followed nor removed;
//! - Windows Update's folder only with admin rights (Windows refuses
//!   otherwise); emptied folders inside go too.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Files changed more recently than this stay.
pub const KEEP: Duration = Duration::from_secs(24 * 3600);

/// What a cleanup freed and what it left (in use, too new, refused).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Freed {
    pub bytes: u64,
    pub files: u32,
    pub kept: u32,
}

/// Empty the Recycle Bin of `drive` ("C:"); its size before, or None if
/// Windows refused.
pub fn empty_recycle_bin(drive: &str) -> Option<u64> {
    use windows_sys::Win32::UI::Shell::{
        SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO,
        SHQueryRecycleBinW,
    };
    let root = crate::wide(&format!("{}\\", drive.trim_end_matches('\\')));
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
    unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    let hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), root.as_ptr(), flags) };
    // an empty bin answers E_UNEXPECTED: nothing to do is no failure
    (hr >= 0 || info.i64NumItems == 0).then_some(info.i64Size.max(0) as u64)
}

/// The user's temporary folder (%TEMP%), if it looks like one.
pub fn temp_folder() -> Option<PathBuf> {
    let t = std::env::temp_dir();
    let name = t.file_name()?.to_string_lossy().to_lowercase();
    (name == "temp" || name == "tmp").then_some(t).filter(|t| t.components().count() >= 3)
}

/// Windows Update's downloaded packages.
pub fn updates_folder() -> Option<PathBuf> {
    let windir = std::env::var("WINDIR").ok()?;
    let p = Path::new(&windir).join("SoftwareDistribution").join("Download");
    p.is_dir().then_some(p)
}

/// Remove what is inside `dir` (one of the folders above), files older
/// than `keep`; then the folders inside it left empty.
pub fn clean(dir: &Path, keep: Duration) -> Freed {
    let allowed = [temp_folder(), updates_folder()];
    let mut freed = Freed::default();
    if !allowed.iter().flatten().any(|a| a == dir) {
        return freed;
    }
    let now = SystemTime::now();
    walk(dir, now, keep, &mut freed);
    freed
}

/// Clean inside `dir`; true when it is empty afterwards.
fn walk(dir: &Path, now: SystemTime, keep: Duration, freed: &mut Freed) -> bool {
    let Ok(list) = std::fs::read_dir(dir) else { return false };
    let mut empty = true;
    for entry in list.flatten() {
        let path = entry.path();
        // symlink_metadata: a link or junction is looked at, not through
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            empty = false;
            continue;
        };
        if is_link(&meta) {
            empty = false;
            continue;
        }
        if meta.is_dir() {
            if walk(&path, now, keep, freed) && old(&meta, now, keep) {
                let _ = std::fs::remove_dir(&path);
            }
            if path.exists() {
                empty = false;
            }
            continue;
        }
        if !old(&meta, now, keep) {
            freed.kept += 1;
            empty = false;
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                freed.bytes += meta.len();
                freed.files += 1;
            }
            Err(_) => {
                freed.kept += 1; // in use, read-only, or not ours
                empty = false;
            }
        }
    }
    empty
}

fn old(meta: &std::fs::Metadata, now: SystemTime, keep: Duration) -> bool {
    meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age >= keep)
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_folders() {
        // a folder of the test's own: not one of the allowed ones, nothing goes
        let dir = std::env::temp_dir().join(format!("pcm-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"keep me").unwrap();
        assert_eq!(clean(&dir, Duration::ZERO), Freed::default());
        assert!(dir.join("a.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(temp_folder().is_some());
    }

    #[test]
    fn old_files_go_new_ones_stay() {
        // the walk itself, on a folder of the test's own
        let dir = std::env::temp_dir().join(format!("pcm-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub").join("deeper")).unwrap();
        std::fs::write(dir.join("old.tmp"), vec![0u8; 100]).unwrap();
        std::fs::write(dir.join("sub").join("deeper").join("old2.tmp"), vec![0u8; 50]).unwrap();
        let now = SystemTime::now() + Duration::from_secs(3 * 24 * 3600); // as if three days later
        let mut freed = Freed::default();
        walk(&dir, now, KEEP, &mut freed);
        assert_eq!((freed.files, freed.bytes), (2, 150));
        assert!(!dir.join("sub").exists(), "emptied folders go too");
        assert!(dir.exists(), "never the folder itself");
        // now a fresh file stays
        std::fs::write(dir.join("new.tmp"), b"x").unwrap();
        let mut freed = Freed::default();
        walk(&dir, SystemTime::now(), KEEP, &mut freed);
        assert_eq!((freed.files, freed.kept), (0, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
