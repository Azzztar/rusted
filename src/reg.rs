//! Registry dan layanan Windows: baca/tulis nilai, hapus kunci, ubah tipe start layanan.
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Services::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Root {
    Cu,
    Lm,
}

impl Root {
    pub fn key(self) -> HKEY {
        match self {
            Root::Cu => HKEY_CURRENT_USER,
            Root::Lm => HKEY_LOCAL_MACHINE,
        }
    }
    pub fn tag(self) -> &'static str {
        match self {
            Root::Cu => "cu",
            Root::Lm => "lm",
        }
    }
}

fn open(root: Root, path: &str, write: bool) -> Option<HKEY> {
    unsafe {
        let mut k = HKEY::default();
        let r = if write {
            RegCreateKeyExW(root.key(), &HSTRING::from(path), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE, None, &mut k, None)
        } else {
            RegOpenKeyExW(root.key(), &HSTRING::from(path), None, KEY_READ, &mut k)
        };
        r.is_ok().then_some(k)
    }
}

pub fn raw(root: Root, path: &str, name: &str) -> Option<(u32, Vec<u8>)> {
    let k = open(root, path, false)?;
    unsafe {
        let mut ty = REG_VALUE_TYPE(0);
        let mut len = 0u32;
        let n = HSTRING::from(name);
        let r = RegQueryValueExW(k, &n, None, Some(&mut ty), None, Some(&mut len));
        if r.is_err() {
            let _ = RegCloseKey(k);
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        let r = RegQueryValueExW(k, &n, None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut len));
        let _ = RegCloseKey(k);
        r.is_ok().then(|| {
            buf.truncate(len as usize);
            (ty.0, buf)
        })
    }
}

pub fn dword(root: Root, path: &str, name: &str) -> Option<u32> {
    let (ty, b) = raw(root, path, name)?;
    (ty == REG_DWORD.0 && b.len() >= 4).then(|| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn sz(root: Root, path: &str, name: &str) -> Option<String> {
    let (ty, b) = raw(root, path, name)?;
    if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
        return None;
    }
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&u).trim_end_matches('\0').to_string())
}

/// Text of a stored value
pub fn text(b: &[u8]) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
}

/// Every value of a key: name, type, data
pub fn values(root: Root, path: &str) -> Vec<(String, u32, Vec<u8>)> {
    let mut v = Vec::new();
    let Some(k) = open(root, path, false) else { return v };
    unsafe {
        let (mut nl, mut dl) = (0u32, 0u32);
        let _ = RegQueryInfoKeyW(k, None, None, None, None, None, None, None, Some(&mut nl), Some(&mut dl), None, None);
        let mut nb = vec![0u16; nl as usize + 2];
        let mut db = vec![0u8; dl as usize + 16];
        for i in 0.. {
            let (mut n, mut d, mut ty) = (nb.len() as u32, db.len() as u32, 0u32);
            let e = RegEnumValueW(k, i, Some(windows::core::PWSTR(nb.as_mut_ptr())), &mut n, None, Some(&mut ty), Some(db.as_mut_ptr()), Some(&mut d));
            if e == ERROR_MORE_DATA {
                continue;
            }
            if e != ERROR_SUCCESS {
                break;
            }
            v.push((String::from_utf16_lossy(&nb[..n as usize]), ty, db[..d as usize].to_vec()));
        }
        let _ = RegCloseKey(k);
    }
    v
}

/// Names of the subkeys of a key
pub fn subkeys(root: Root, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(k) = open(root, path, false) else { return out };
    unsafe {
        let mut i = 0;
        loop {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(k, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..n as usize]));
            i += 1;
        }
        let _ = RegCloseKey(k);
    }
    out
}

pub fn exists(root: Root, path: &str) -> bool {
    match open(root, path, false) {
        Some(k) => {
            unsafe {
                let _ = RegCloseKey(k);
            }
            true
        }
        None => false,
    }
}

fn set(root: Root, path: &str, name: &str, ty: REG_VALUE_TYPE, data: &[u8]) -> bool {
    let Some(k) = open(root, path, true) else { return false };
    unsafe {
        let r = RegSetValueExW(k, &HSTRING::from(name), None, ty, Some(data));
        let _ = RegCloseKey(k);
        r.is_ok()
    }
}

pub fn set_dword(root: Root, path: &str, name: &str, v: u32) -> bool {
    set(root, path, name, REG_DWORD, &v.to_le_bytes())
}

pub fn set_sz(root: Root, path: &str, name: &str, v: &str) -> bool {
    let b: Vec<u8> = v.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
    set(root, path, name, REG_SZ, &b)
}

/// Text that may refer to variables such as %USERPROFILE%
pub fn set_text(root: Root, path: &str, name: &str, v: &str, expand: bool) -> bool {
    let b: Vec<u8> = v.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
    set(root, path, name, if expand { REG_EXPAND_SZ } else { REG_SZ }, &b)
}

pub fn set_binary(root: Root, path: &str, name: &str, v: &[u8]) -> bool {
    set(root, path, name, REG_BINARY, v)
}

#[allow(dead_code)]
pub fn set_none(root: Root, path: &str, name: &str) -> bool {
    set(root, path, name, REG_NONE, &[])
}

pub fn delete_value(root: Root, path: &str, name: &str) -> bool {
    let Some(k) = open(root, path, true) else { return true };
    unsafe {
        let r = RegDeleteValueW(k, &HSTRING::from(name));
        let _ = RegCloseKey(k);
        r.is_ok() || r == ERROR_FILE_NOT_FOUND
    }
}

pub fn delete_tree(root: Root, path: &str) -> bool {
    unsafe {
        let r = RegDeleteTreeW(root.key(), &HSTRING::from(path));
        let _ = RegDeleteKeyW(root.key(), &HSTRING::from(path));
        r.is_ok() || r == ERROR_FILE_NOT_FOUND
    }
}

/// Tipe start layanan (2 otomatis, 3 manual, 4 mati); None kalau layanan tidak ada
pub fn service_start(name: &str) -> Option<u32> {
    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?;
        let out = (|| {
            let s = OpenServiceW(scm, &HSTRING::from(name), SERVICE_QUERY_CONFIG).ok()?;
            let mut need = 0u32;
            let _ = QueryServiceConfigW(s, None, 0, &mut need);
            let mut buf = vec![0u8; need.max(64) as usize];
            let ok = QueryServiceConfigW(s, Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), buf.len() as u32, &mut need).is_ok();
            let _ = CloseServiceHandle(s);
            ok.then(|| (*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW)).dwStartType.0)
        })();
        let _ = CloseServiceHandle(scm);
        out
    }
}

/// Ubah tipe start layanan; berhenti kalau dimatikan, jalan kalau otomatis. Butuh admin.
pub fn set_service(name: &str, start: u32) -> bool {
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else { return false };
        let ok = (|| {
            let s = OpenServiceW(scm, &HSTRING::from(name), SERVICE_CHANGE_CONFIG | SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS).ok()?;
            let r = ChangeServiceConfigW(s, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), SERVICE_START_TYPE(start), SERVICE_ERROR(SERVICE_NO_CHANGE), PCWSTR::null(), PCWSTR::null(), None, PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), PCWSTR::null()).is_ok();
            let mut st = SERVICE_STATUS::default();
            if start == 4 {
                let _ = ControlService(s, SERVICE_CONTROL_STOP, &mut st);
            } else if start == 2 {
                let _ = StartServiceW(s, None);
            }
            let _ = CloseServiceHandle(s);
            Some(r)
        })()
        .unwrap_or(false);
        let _ = CloseServiceHandle(scm);
        ok
    }
}
