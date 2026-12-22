//! Recycle Bin: read straight from the hidden $Recycle.Bin folder of each drive, where every deleted
//! item is a pair of $I (original path, size, time) and $R (the item itself).
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::*;

pub struct Trashed {
    pub name: String,
    pub from: PathBuf,
    pub item: PathBuf,
    pub size: u64,
    /// Windows file time of the deletion
    pub time: u64,
    pub dir: bool,
}

fn info(b: &[u8]) -> Option<(u64, u64, PathBuf)> {
    let n = |o: usize| b.get(o..o + 8).and_then(|x| x.try_into().ok()).map(u64::from_le_bytes);
    let start = if n(0)? >= 2 { 28 } else { 24 };
    let u: Vec<u16> = b.get(start..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some((n(8)?, n(16)?, PathBuf::from(String::from_utf16_lossy(&u))))
}

pub fn list() -> Vec<Trashed> {
    let mut out = Vec::new();
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    for d in (0..26).filter(|i| mask & (1 << i) != 0) {
        let root = PathBuf::from(format!("{}:\\$Recycle.Bin", (b'A' + d as u8) as char));
        // only this account's folder can be read
        for sid in std::fs::read_dir(root).into_iter().flatten().flatten() {
            for e in std::fs::read_dir(sid.path()).into_iter().flatten().flatten() {
                let f = e.file_name().to_string_lossy().to_string();
                let Some(rest) = f.strip_prefix("$I") else { continue };
                let item = sid.path().join(format!("$R{rest}"));
                let Some((size, time, from)) = std::fs::read(e.path()).ok().and_then(|b| info(&b)) else { continue };
                if !item.exists() {
                    continue;
                }
                out.push(Trashed { name: from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(f), dir: item.is_dir(), item, from, size, time });
            }
        }
    }
    out
}

fn partner(item: &Path) -> Option<PathBuf> {
    let n = item.file_name()?.to_string_lossy().to_string();
    Some(item.with_file_name(format!("$I{}", n.strip_prefix("$R")?)))
}

fn changed() {
    unsafe { SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_FLUSHNOWAIT, None, None) };
}

/// Put an item back where it was; the new path when that worked
pub fn restore(item: &Path) -> Result<PathBuf, String> {
    let i = partner(item).ok_or("This item is damaged.")?;
    let (_, _, from) = std::fs::read(&i).ok().and_then(|b| info(&b)).ok_or("The original location is unknown.")?;
    let mut to = from.clone();
    let (stem, ext) = (from.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), from.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
    let mut n = 2;
    while to.exists() {
        to = from.with_file_name(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    if let Some(p) = to.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    std::fs::rename(item, &to).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(i);
    changed();
    Ok(to)
}

/// Delete an item for good (the caller has asked)
pub fn erase(item: &Path) -> Result<(), String> {
    let i = partner(item).ok_or("This item is damaged.")?;
    if item.is_dir() { std::fs::remove_dir_all(item) } else { std::fs::remove_file(item) }.map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(i);
    changed();
    Ok(())
}

/// Ask, then empty the Recycle Bin
pub fn empty(owner: Option<HWND>) {
    let n = list().len();
    if n == 0 {
        crate::popup::dialog(owner, "The Recycle Bin is empty.", &["OK"], 0);
        return;
    }
    let q = format!("Are you sure you want to permanently delete the {n} item{} in the Recycle Bin? You cannot undo this action.", if n == 1 { "" } else { "s" });
    if crate::popup::dialog(owner, &q, &["Empty", "Cancel"], 1) == 0 {
        unsafe {
            let _ = SHEmptyRecycleBinW(owner, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND);
        }
        changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Only touches a file made here
    #[test]
    fn recycle_restore_erase() {
        let f = std::env::temp_dir().join(format!("rusted-bin-test-{}.txt", std::process::id()));
        std::fs::write(&f, "keep").unwrap();
        // the Bin stores long names, the temp folder may be given in the short form
        let me = f.file_name().unwrap().to_string_lossy().to_string();
        let find = || list().into_iter().find(|t| t.from.file_name().map(|n| n.to_string_lossy() == me.as_str()).unwrap_or(false));
        assert!(crate::fileops::recycle_quiet(&f.to_string_lossy()) && !f.exists());
        let back = restore(&find().expect("in the Bin").item).unwrap();
        assert_eq!(std::fs::read_to_string(&back).unwrap(), "keep");
        assert!(find().is_none());
        crate::fileops::recycle_quiet(&back.to_string_lossy());
        erase(&find().unwrap().item).unwrap();
        assert!(find().is_none() && !back.exists());
    }
}
