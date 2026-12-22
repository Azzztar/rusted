//! ZIP files: the list of contents is read from the central directory; packing and unpacking is done
//! by the tar program that comes with Windows.
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone)]
pub struct Entry {
    /// path inside the archive, with forward slashes and no slash at the end
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Windows file time
    pub time: u64,
}

/// Split a path that leads into a ZIP file: the archive, and the folder inside it ("" = top)
pub fn split(p: &Path) -> Option<(PathBuf, String)> {
    let low = p.to_string_lossy().to_lowercase();
    if !low.contains(".zip") {
        return None;
    }
    for a in p.ancestors() {
        if a.extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false) && a.is_file() {
            let inner = p.strip_prefix(a).ok()?.to_string_lossy().replace('\\', "/");
            return Some((a.to_path_buf(), inner));
        }
    }
    None
}

fn dos_time(date: u16, time: u16) -> u64 {
    use windows::Win32::Foundation::FILETIME;
    let mut l = FILETIME::default();
    let mut u = FILETIME::default();
    unsafe {
        let st = windows::Win32::Foundation::SYSTEMTIME { wYear: 1980 + (date >> 9), wMonth: date >> 5 & 15, wDay: date & 31, wHour: time >> 11, wMinute: time >> 5 & 63, wSecond: (time & 31) * 2, ..Default::default() };
        if windows::Win32::System::Time::SystemTimeToFileTime(&st, &mut l).is_err() || windows::Win32::Storage::FileSystem::LocalFileTimeToFileTime(&l, &mut u).is_err() {
            return 0;
        }
    }
    (u.dwHighDateTime as u64) << 32 | u.dwLowDateTime as u64
}

/// Everything in the archive
pub fn list(zip: &Path) -> Result<Vec<Entry>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let bad = || "This ZIP file is damaged or uses a format that cannot be shown.".to_string();
    let mut f = std::fs::File::open(zip).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let tail = len.min(66_000);
    f.seek(SeekFrom::Start(len - tail)).map_err(|e| e.to_string())?;
    let mut b = Vec::new();
    f.read_to_end(&mut b).map_err(|e| e.to_string())?;
    let end = b.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(bad)?;
    let n16 = |b: &[u8], o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as u64).unwrap_or(0);
    let n32 = |b: &[u8], o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as u64).unwrap_or(0);
    let n64 = |b: &[u8], o: usize| n32(b, o) | n32(b, o + 4) << 32;
    let (mut size, mut start) = (n32(&b, end + 12), n32(&b, end + 16));
    if start == 0xffff_ffff || size == 0xffff_ffff {
        // ZIP64: the real numbers are in a second record
        let loc = end.checked_sub(20).filter(|o| b[*o..].starts_with(b"PK\x06\x07")).ok_or_else(bad)?;
        let mut r = [0u8; 56];
        f.seek(SeekFrom::Start(n64(&b, loc + 8))).and_then(|_| f.read_exact(&mut r)).map_err(|_| bad())?;
        size = n64(&r, 40);
        start = n64(&r, 48);
    }
    if size > 200_000_000 || start.checked_add(size).map(|e| e > len).unwrap_or(true) {
        return Err(bad());
    }
    let mut c = vec![0u8; size as usize];
    f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut c)).map_err(|_| bad())?;
    let mut out = Vec::new();
    let mut o = 0;
    while c.get(o..o + 4) == Some(b"PK\x01\x02") {
        let (nl, xl, cl) = (n16(&c, o + 28) as usize, n16(&c, o + 30) as usize, n16(&c, o + 32) as usize);
        let Some(name) = c.get(o + 46..o + 46 + nl) else { break };
        let name = String::from_utf8_lossy(name).replace('\\', "/");
        let mut real = n32(&c, o + 24);
        if real == 0xffff_ffff {
            if let Some(x) = c.get(o + 46 + nl..o + 46 + nl + xl) {
                if n16(x, 0) == 1 {
                    real = n64(x, 4);
                }
            }
        }
        let mut path = name.trim_end_matches('/').trim_start_matches('/');
        // some programs write "./name"; tar finds these without the start as well
        while let Some(p) = path.strip_prefix("./") {
            path = p.trim_start_matches('/');
        }
        let path = if path == "." { String::new() } else { path.to_string() };
        if !path.is_empty() {
            out.push(Entry { dir: name.ends_with('/'), path, size: real, time: dos_time(n16(&c, o + 14) as u16, n16(&c, o + 12) as u16) });
        }
        o += 46 + nl + xl + cl;
    }
    Ok(out)
}

/// Files and folders directly inside `inner`
pub fn children(all: &[Entry], inner: &str) -> Vec<Entry> {
    let pre = if inner.is_empty() { String::new() } else { format!("{inner}/") };
    let mut out: Vec<Entry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for e in all {
        let Some(rest) = e.path.strip_prefix(&pre).filter(|r| !r.is_empty()) else { continue };
        let (name, deeper) = match rest.split_once('/') {
            Some((n, _)) => (n, true),
            None => (rest, false),
        };
        if seen.insert(name.to_string()) {
            // folders are often not listed on their own
            out.push(if deeper { Entry { path: format!("{pre}{name}"), dir: true, size: 0, time: e.time } } else { e.clone() });
        }
    }
    out
}

fn tar(args: &[&std::ffi::OsStr]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = format!("{}\\System32\\tar.exe", std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()));
    let o = Command::new(exe).args(args).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("The operation did not finish.").trim().to_string())
    }
}

/// Unpack everything, or only the named entries, into a folder
pub fn extract(zip: &Path, names: &[String], to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    // names are patterns for tar: protect the special characters
    let esc: Vec<String> = names
        .iter()
        .map(|n| {
            let mut o = String::new();
            for c in n.chars() {
                if matches!(c, '*' | '?' | '[' | ']' | '\\') {
                    o.push('\\');
                }
                o.push(c);
            }
            o
        })
        .collect();
    let mut a: Vec<&std::ffi::OsStr> = vec!["-xf".as_ref(), zip.as_os_str(), "-C".as_ref(), to.as_os_str()];
    if !esc.is_empty() {
        a.push("--".as_ref());
    }
    a.extend(esc.iter().map(|s| std::ffi::OsStr::new(s.as_str())));
    tar(&a)
}

/// Pack items of one folder into a new ZIP file
pub fn pack(zip: &Path, dir: &Path, names: &[String]) -> Result<(), String> {
    let n: Vec<String> = names.iter().map(|n| if n.starts_with('-') || n.starts_with('@') { format!("./{n}") } else { n.clone() }).collect();
    let mut a: Vec<&std::ffi::OsStr> = vec!["-a".as_ref(), "-cf".as_ref(), zip.as_os_str(), "-C".as_ref(), dir.as_os_str()];
    a.extend(n.iter().map(|s| std::ffi::OsStr::new(s.as_str())));
    let r = tar(&a);
    if r.is_err() {
        let _ = std::fs::remove_file(zip);
    }
    r
}

/// A name that is still free in a folder
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    p
}

/// Temporary folder for things opened from inside an archive
pub fn temp() -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    std::env::temp_dir().join("Rusted").join(format!("zip-{t}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let base = temp().with_extension("test");
        let src = base.join("src");
        std::fs::create_dir_all(src.join("a [1]/deep dir")).unwrap();
        std::fs::write(src.join("a [1]/deep dir/x y.txt"), "hello").unwrap();
        std::fs::write(src.join("top.txt"), "top").unwrap();
        std::fs::write(src.join("-x.txt"), "dash").unwrap();
        let zip = base.join("t.zip");
        pack(&zip, &src, &["a [1]".into(), "top.txt".into(), "-x.txt".into()]).unwrap();
        let l = list(&zip).unwrap();
        let mut names: Vec<String> = children(&l, "").iter().map(|e| e.path.clone()).collect();
        names.sort();
        assert_eq!(names, ["-x.txt", "a [1]", "top.txt"]);
        assert_eq!(children(&l, "a [1]").len(), 1);
        // one folder only, then everything
        let one = base.join("one");
        extract(&zip, &["a [1]".into()], &one).unwrap();
        assert_eq!(std::fs::read_to_string(one.join("a [1]/deep dir/x y.txt")).unwrap(), "hello");
        assert!(!one.join("top.txt").exists());
        extract(&zip, &["-x.txt".into()], &one).unwrap();
        assert!(one.join("-x.txt").exists());
        let all = base.join("all");
        extract(&zip, &[], &all).unwrap();
        assert_eq!(std::fs::read_to_string(all.join("top.txt")).unwrap(), "top");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
