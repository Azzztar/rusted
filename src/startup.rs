//! Tugas yang biasanya dikerjakan Explorer sebagai shell: menjalankan app startup saat masuk akun,
//! dan mendaftarkan Rusted sebagai shell akun ini (HKCU, tanpa menyentuh pengaturan seluruh komputer).
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;

const WINLOGON: PCWSTR = w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon");

fn reg_values(root: HKEY, path: &str) -> Vec<(String, Vec<u8>, u32)> {
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut nlen = name.len() as u32;
            let mut data = vec![0u8; 8192];
            let mut dlen = data.len() as u32;
            let mut ty = 0u32;
            let r = RegEnumValueW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut nlen, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut dlen));
            if r.is_err() {
                break;
            }
            data.truncate(dlen as usize);
            out.push((String::from_utf16_lossy(&name[..nlen as usize]), data, ty));
            i += 1;
        }
        let _ = RegCloseKey(key);
    }
    out
}

fn wide_str(data: &[u8]) -> String {
    let u: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
}

pub fn expand(s: &str) -> String {
    unsafe {
        let src = HSTRING::from(s);
        let mut buf = vec![0u16; 4096];
        let n = ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), Some(&mut buf));
        if n == 0 || n as usize > buf.len() {
            return s.to_string();
        }
        String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)])
    }
}

fn run_command(cmd: &str) {
    unsafe {
        let mut line: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        if CreateProcessW(None, Some(PWSTR(line.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi).is_ok() {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
    }
}

/// Jalankan app startup seperti Explorer: Run di HKCU/HKLM dan folder Startup, kecuali yang dimatikan di Task Manager
pub fn run_startup_apps() {
    let approved = |root: HKEY, sub: &str, name: &str| -> bool {
        let list = reg_values(root, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\{sub}"));
        match list.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)) {
            Some((_, d, _)) => d.first().map(|b| b & 1 == 0).unwrap_or(true),
            None => true,
        }
    };
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for (name, data, ty) in reg_values(root, "Software\\Microsoft\\Windows\\CurrentVersion\\Run") {
            if (ty == REG_SZ.0 || ty == REG_EXPAND_SZ.0) && approved(root, "Run", &name) {
                let cmd = expand(&wide_str(&data));
                if !cmd.trim().is_empty() {
                    run_command(&cmd);
                }
            }
        }
    }
    for (folder, root) in [("APPDATA", HKEY_CURRENT_USER), ("PROGRAMDATA", HKEY_LOCAL_MACHINE)] {
        let Ok(base) = std::env::var(folder) else { continue };
        let dir = std::path::Path::new(&base).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("desktop.ini") || !approved(root, "StartupFolder", &name) {
                continue;
            }
            crate::ctx::open(&e.path().to_string_lossy());
        }
    }
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/// Add or remove the sign-in entry of this program
pub fn autostart(on: bool) {
    use crate::reg::{self, Root};
    if on {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        reg::set_sz(Root::Cu, RUN, "Rusted", &format!("\"{exe}\""));
    } else {
        reg::delete_value(Root::Cu, RUN, "Rusted");
    }
}

/// Called each time the installed Rusted starts: puts the sign-in entry back when it went missing
/// or points to an older location
pub fn ensure_autostart() {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let installed_copy = std::path::Path::new(&exe).parent().map(|d| d.join("uninstall.exe").is_file()).unwrap_or(false);
    if !installed_copy || installed() || !crate::cfg::b("autostart") {
        return;
    }
    if crate::reg::sz(crate::reg::Root::Cu, RUN, "Rusted").map(|v| v.to_lowercase()) != Some(format!("\"{exe}\"")) {
        autostart(true);
    }
}

/// Nilai Shell akun ini (kosong = pakai Explorer)
pub fn shell_value() -> String {
    unsafe {
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let r = RegGetValueW(HKEY_CURRENT_USER, WINLOGON, w!("Shell"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len));
        if r.is_err() {
            return String::new();
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        String::from_utf16_lossy(&buf[..n])
    }
}

pub fn installed() -> bool {
    shell_value().to_lowercase().contains("rusted.exe")
}

/// Pasang/lepas Rusted sebagai shell akun ini. Berlaku setelah keluar akun lalu masuk lagi.
pub fn install(on: bool) -> bool {
    unsafe {
        if on {
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let v = format!("\"{exe}\" --login");
            let wide: Vec<u16> = v.encode_utf16().chain(std::iter::once(0)).collect();
            RegSetKeyValueW(HKEY_CURRENT_USER, WINLOGON, w!("Shell"), REG_SZ.0, Some(wide.as_ptr() as _), (wide.len() * 2) as u32).is_ok()
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, WINLOGON, w!("Shell"));
            r.is_ok() || r == ERROR_FILE_NOT_FOUND
        }
    }
}
