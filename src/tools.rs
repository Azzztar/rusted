//! Pages of System Settings for the Windows tools: system information, environment variables,
//! scheduled tasks, startup and recovery.
use crate::appkit;
use crate::ctx;
use crate::menu::Entry::*;
use crate::more::*;
use crate::reg::{self, Root};
use crate::sysart::work;
use crate::system::Item;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn at_pointer(e: &[crate::menu::Entry]) -> usize {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    crate::menu::show(e, p.x, p.y, false)
}

// ---------- system information ----------

pub fn load_info() {
    if got("info").map(|l| !l.is_empty()).unwrap_or(false) {
        return;
    }
    put("info", table("$e=[cultureinfo]'en-US'; function Row($s,$n,$v) { if (\"$v\".Trim()) { \"$s`t$n`t$(\"$v\" -replace \"[`t`r`n]+\",' ')\" } }; function Size($b) { ($b/1GB).ToString('0.#',$e)+' GB' }; \
$o=Get-CimInstance Win32_OperatingSystem; $c=Get-CimInstance Win32_ComputerSystem; $b=Get-CimInstance Win32_BIOS; $m=Get-CimInstance Win32_BaseBoard; \
Row 'Windows' 'Edition' ($o.Caption -replace 'Microsoft ',''); Row 'Windows' 'Build' $o.Version; Row 'Windows' 'Type' $o.OSArchitecture; Row 'Windows' 'Installed on' $o.InstallDate.ToString('d MMMM yyyy',$e); Row 'Windows' 'Last start' $o.LastBootUpTime.ToString('d MMMM yyyy, HH:mm',$e); Row 'Windows' 'Folder' $o.WindowsDirectory; \
Row 'Computer' 'Maker' $c.Manufacturer; Row 'Computer' 'Model' $c.Model; Row 'Computer' 'Board' \"$($m.Manufacturer) $($m.Product)\"; Row 'Computer' 'BIOS' \"$($b.SMBIOSBIOSVersion), $($b.ReleaseDate.ToString('d MMMM yyyy',$e))\"; Row 'Computer' 'Start mode' $(if (Test-Path HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State) { 'UEFI' } else { 'BIOS' }); \
foreach ($p in Get-CimInstance Win32_Processor) { Row 'Processor' 'Name' $p.Name; Row 'Processor' 'Cores' \"$($p.NumberOfCores) cores, $($p.NumberOfLogicalProcessors) threads\"; Row 'Processor' 'Top speed' (($p.MaxClockSpeed/1000).ToString('0.00',$e)+' GHz'); Row 'Processor' 'Virtualization' $(if ($c.HypervisorPresent -or $p.VirtualizationFirmwareEnabled) { 'On' } else { 'Off' }) }; \
Row 'Memory' 'Usable' (Size ($o.TotalVisibleMemorySize*1KB)); foreach ($r in Get-CimInstance Win32_PhysicalMemory) { Row 'Memory' \"$($r.DeviceLocator)\" \"$(Size $r.Capacity), $($r.ConfiguredClockSpeed) MHz, $($r.Manufacturer)\" }; \
foreach ($g in Get-CimInstance Win32_VideoController) { Row 'Graphics' $g.Name \"Driver $($g.DriverVersion)\" }; \
foreach ($d in Get-CimInstance Win32_DiskDrive | Sort-Object Index) { Row 'Drives' $d.Model (Size $d.Size) }; \
foreach ($s in Get-CimInstance Win32_SoundDevice) { Row 'Sound' $s.Name $s.Status }"));
}

pub fn info_page(_: HWND, _: &str) -> Vec<Item> {
    let Some(l) = got("info") else { return vec![note("Reading the system\u{2026}")] };
    if l.is_empty() {
        return vec![note("Windows did not answer. Open this page again later.")];
    }
    let mut v = Vec::new();
    let mut last = String::new();
    for r in &l {
        if r[0] != last {
            v.push(head(&r[0]));
            last = r[0].clone();
        }
        v.push(info(cell(r, 1), cell(r, 2)));
    }
    v.push(head("Report"));
    v.push(button("Copy everything", "As text, for example for a support request.", "Copy", move |h| {
        let t: String = l.iter().map(|r| format!("{}\t{}\t{}\r\n", r[0], cell(r, 1), cell(r, 2))).collect();
        crate::clip::set_text(h, &t);
    }));
    v
}

// ---------- environment variables ----------

const USER: &str = "Environment";
const SYSTEM: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";

fn place(user: bool) -> (Root, &'static str) {
    if user { (Root::Cu, USER) } else { (Root::Lm, SYSTEM) }
}

fn good_var(n: &str) -> bool {
    !n.is_empty() && n.len() < 200 && !n.contains('=') && !n.chars().any(|c| c.is_control())
}

/// Save or (with None) delete a variable
fn set_var(h: HWND, user: bool, name: &str, value: Option<String>) {
    let (root, path) = place(user);
    // a variable that refers to others keeps doing so
    let was = reg::raw(root, path, name).map(|r| r.0 == 2).unwrap_or(false);
    let expand = was || value.as_ref().map(|v| v.matches('%').count() > 1).unwrap_or(false);
    if user {
        let ok = match &value {
            Some(v) => reg::set_text(root, path, name, v, expand),
            None => reg::delete_value(root, path, name),
        };
        if !ok {
            appkit::warn(h, "The variable could not be saved.");
        }
        work(h, || changed(windows::core::w!("Environment")));
        return;
    }
    let n = quoted(name);
    let c = match value {
        Some(v) => format!("Set-ItemProperty 'HKLM:\\{SYSTEM}' -Name {n} -Value {} -Type {}", quoted(&v), if expand { "ExpandString" } else { "String" }),
        None => format!("Remove-ItemProperty 'HKLM:\\{SYSTEM}' -Name {n}"),
    };
    later(h, move || {
        admin(&c)?;
        changed(windows::core::w!("Environment"));
        Ok(())
    }, None);
}

pub fn env_page(_: HWND, q: &str) -> Vec<Item> {
    let mut v = Vec::new();
    for user in [true, false] {
        v.push(head(if user { "For your account" } else { "For everyone (needs administrator rights)" }));
        let (root, path) = place(user);
        let mut l = reg::values(root, path);
        l.sort_by_key(|x| x.0.to_lowercase());
        for (name, _, b) in l {
            let val = reg::text(&b);
            if !(name.to_lowercase().contains(q) || val.to_lowercase().contains(q)) {
                continue;
            }
            if name.eq_ignore_ascii_case("path") {
                let n = val.split(';').filter(|s| !s.trim().is_empty()).count();
                v.push(sub(&name, &format!("{n} folders where Windows looks for programs"), PATHS));
                continue;
            }
            v.push(choice('\u{E943}', &name.clone(), &val.clone(), false, move |h| match at_pointer(&[Item(1, "Edit\u{2026}"), Item(2, "Copy Value"), Sep, Item(3, "Delete\u{2026}")]) {
                1 => {
                    if let Some(n) = crate::popup::prompt(Some(h), &name, &val, "Save").filter(|n| *n != val) {
                        set_var(h, user, &name, Some(n));
                    }
                }
                2 => crate::clip::set_text(h, &val),
                3 if appkit::ask(h, &format!("Delete the variable {name}? Programs that need it may stop working.")) => set_var(h, user, &name, None),
                _ => {}
            }));
        }
        v.push(button("New variable", "", "Add\u{2026}", move |h| {
            let Some(n) = crate::popup::prompt(Some(h), "Name of the variable", "", "Next").map(|n| n.trim().to_string()) else { return };
            let (root, path) = place(user);
            if !good_var(&n) || reg::raw(root, path, &n).is_some() {
                appkit::warn(h, "This name is empty, already used, or contains an equals sign.");
                return;
            }
            if let Some(t) = crate::popup::prompt(Some(h), &format!("Value of {n}"), "", "Add") {
                set_var(h, user, &n, Some(t));
            }
        }));
    }
    v.push(note("Programs see a change the next time they start."));
    v
}

fn folders(user: bool) -> Vec<String> {
    let (root, path) = place(user);
    reg::sz(root, path, "Path").unwrap_or_default().split(';').filter(|s| !s.trim().is_empty()).map(|s| s.to_string()).collect()
}

/// Change the list of folders, unless it was changed elsewhere in the meantime
fn edit_path(h: HWND, user: bool, seen: &[String], f: impl FnOnce(&mut Vec<String>)) {
    let mut l = folders(user);
    if l != seen {
        appkit::warn(h, "The list was changed by another program. Look at it again first.");
        return;
    }
    f(&mut l);
    set_var(h, user, "Path", Some(l.join(";")));
}

pub fn paths_page(_: HWND, _: &str) -> Vec<Item> {
    let mut v = Vec::new();
    for user in [true, false] {
        v.push(head(if user { "For your account" } else { "For everyone (needs administrator rights)" }));
        let l = folders(user);
        for (i, f) in l.iter().enumerate() {
            let here = std::path::Path::new(&crate::startup::expand(f.trim_matches('"'))).is_dir();
            let (all, f) = (l.clone(), f.clone());
            v.push(choice(if here { '\u{E8B7}' } else { '\u{E7BA}' }, &f.clone(), if here { "" } else { "This folder does not exist" }, false, move |h| {
                let up = if i > 0 { Item(1, "Move Up") } else { Off("Move Up") };
                let down = if i + 1 < all.len() { Item(2, "Move Down") } else { Off("Move Down") };
                match at_pointer(&[up, down, Item(3, "Edit\u{2026}"), Item(4, "Open Folder"), Sep, Item(5, "Remove\u{2026}")]) {
                    1 => edit_path(h, user, &all, |l| l.swap(i, i - 1)),
                    2 => edit_path(h, user, &all, |l| l.swap(i, i + 1)),
                    3 => {
                        if let Some(n) = crate::popup::prompt(Some(h), "Folder", &f, "Save").map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && !n.contains(';') && *n != f) {
                            edit_path(h, user, &all, |l| l[i] = n);
                        }
                    }
                    4 => ctx::open_args("rusted:files", &crate::startup::expand(&f)),
                    5 if appkit::ask(h, &format!("Remove {f} from the list? The folder itself is kept.")) => edit_path(h, user, &all, |l| {
                        l.remove(i);
                    }),
                    _ => {}
                }
            }));
        }
        v.push(button("Another folder", "", "Add\u{2026}", move |h| {
            if let Some(d) = appkit::pick_folder(h) {
                if !l.iter().any(|x| x.eq_ignore_ascii_case(&d)) {
                    edit_path(h, user, &l, |l| l.push(d));
                }
            }
        }));
    }
    v
}

// ---------- scheduled tasks ----------

pub fn load_tasks() {
    put("tasks", table("$e=[cultureinfo]'en-US'; function D($d) { if ($d -and $d.Year -gt 2000) { $d.ToString('d MMM yyyy, HH:mm',$e) } }; Get-ScheduledTask | ForEach-Object { $i=$_ | Get-ScheduledTaskInfo -ErrorAction SilentlyContinue; \"$($_.TaskName)`t$($_.TaskPath)`t$($_.State)`t$(D $i.LastRunTime)`t$(D $i.NextRunTime)`t$(@($_.Actions)[0].Execute -replace \"[`t`r`n]\",' ')\" }"));
}

/// Try as this user first; many tasks belong to Windows and need an administrator
fn task(h: HWND, name: &str, path: &str, verb: &'static str) {
    let (n, p) = (name.to_string(), path.to_string());
    later(h, move || {
        let e = shell(&format!("$ErrorActionPreference='Stop'; {verb} -TaskName $env:RN -TaskPath $env:RP{} | Out-Null", if verb.starts_with("Unregister") { " -Confirm:$false" } else { "" }), &[("RN", &n), ("RP", &p)]).1;
        if e.is_empty() {
            return Ok(());
        }
        Ok(admin(&format!("{verb} -TaskName {} -TaskPath {}{} | Out-Null", quoted(&n), quoted(&p), if verb.starts_with("Unregister") { " -Confirm:$false" } else { "" }))?)
    }, Some(load_tasks));
}

fn clock_time(t: &str) -> Option<String> {
    let (h, m) = t.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then(|| format!("{h:02}:{m:02}"))
}

fn new_task(h: HWND) {
    let Some(p) = appkit::open_file(h, &[("Programs and scripts", "*.exe;*.bat;*.cmd"), ("All Files", "*.*")]) else { return };
    let stem = std::path::Path::new(&p).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let Some(n) = crate::popup::prompt(Some(h), "Name of the task", &stem, "Next").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) else { return };
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c)) {
        appkit::warn(h, "A name cannot contain \\ / : * ? \" < > |");
        return;
    }
    let trigger = match crate::popup::dialog(Some(h), "When should it run?", &["Every day", "When I sign in", "Cancel"], 2) {
        0 => {
            let Some(t) = crate::popup::prompt(Some(h), "Time, such as 18:30", "09:00", "Create") else { return };
            let Some(t) = clock_time(&t) else {
                appkit::warn(h, "Enter a time such as 18:30.");
                return;
            };
            format!("-Daily -At '{t}'")
        }
        1 => "-AtLogOn -User $u".to_string(),
        _ => return,
    };
    let me = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    later(h, move || {
        let make = |name: &str, prog: &str, user: &str| format!("$u={user}; Register-ScheduledTask -TaskName {name} -Action (New-ScheduledTaskAction -Execute {prog}) -Trigger (New-ScheduledTaskTrigger {trigger}) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive) | Out-Null");
        let e = shell(&format!("$ErrorActionPreference='Stop'; {}", make("$env:RN", "$env:RX", "$env:RU")), &[("RN", &n), ("RX", &p), ("RU", &me)]).1;
        if e.is_empty() {
            return Ok(());
        }
        Ok(admin(&make(&quoted(&n), &quoted(&p), &quoted(&me)))?)
    }, Some(load_tasks));
}

pub fn tasks_page(_: HWND, q: &str) -> Vec<Item> {
    let Some(mut l) = got("tasks") else { return vec![note("Reading the tasks\u{2026}")] };
    l.retain(|r| r[0].to_lowercase().contains(q) || cell(r, 5).to_lowercase().contains(q));
    l.sort_by_key(|r| r[0].to_lowercase());
    let mut v = Vec::new();
    if q.is_empty() {
        v.push(button("New task", "Start a program every day or when you sign in.", "Create\u{2026}", new_task));
    }
    for own in [true, false] {
        let part: Vec<_> = l.iter().filter(|r| cell(r, 1).starts_with("\\Microsoft\\") != own).collect();
        if part.is_empty() {
            continue;
        }
        v.push(head(if own { "Apps" } else { "Windows" }));
        for r in part {
            let (name, path, state) = (r[0].clone(), cell(r, 1).to_string(), cell(r, 2).to_string());
            let off = state == "Disabled";
            let about = [
                if off { "Turned off" } else if state == "Running" { "Running now" } else { "" }.to_string(),
                if cell(r, 4).is_empty() || off { String::new() } else { format!("Next {}", cell(r, 4)) },
                if cell(r, 3).is_empty() { "Has not run yet".into() } else { format!("Last {}", cell(r, 3)) },
            ].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  \u{00B7}  ");
            v.push(choice(if off { '\u{E711}' } else { '\u{E823}' }, &name.clone(), &about, state == "Running", move |h| {
                let run = if state == "Running" { Item(2, "Stop") } else if off { Off("Run Now") } else { Item(1, "Run Now") };
                match at_pointer(&[run, Item(3, if off { "Turn On" } else { "Turn Off" }), Sep, Item(4, "Delete\u{2026}")]) {
                    1 => task(h, &name, &path, "Start-ScheduledTask"),
                    2 => task(h, &name, &path, "Stop-ScheduledTask"),
                    3 if off => task(h, &name, &path, "Enable-ScheduledTask"),
                    3 => {
                        if own || appkit::ask(h, &format!("Turn off {name}? It belongs to Windows, and a part of Windows may stop working.")) {
                            task(h, &name, &path, "Disable-ScheduledTask");
                        }
                    }
                    4 if appkit::ask(h, &format!("Delete the task {name}? This cannot be undone.")) => task(h, &name, &path, "Unregister-ScheduledTask"),
                    _ => {}
                }
            }));
        }
    }
    if l.is_empty() {
        v.push(note("No task has that name."));
    }
    v
}

// ---------- startup and recovery ----------

/// Restart in a special way; never in tests
fn restart(h: HWND, text: &str, args: &'static str, rights: bool) {
    if !appkit::ask(h, text) || std::env::var_os("RUSTED_DRY").is_some() {
        return;
    }
    later(h, move || {
        if rights {
            return Ok(admin(&format!("shutdown.exe {args}; if ($LASTEXITCODE) {{ throw 'x' }}"))?);
        }
        let ok = std::process::Command::new("shutdown.exe").args(args.split(' ')).status().map(|s| s.success()).unwrap_or(false);
        if ok { Ok(()) } else { Err("Windows did not accept this.".into()) }
    }, None);
}

pub fn recovery_page(_: HWND, _: &str) -> Vec<Item> {
    const POWER: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power";
    const CRASH: &str = "SYSTEM\\CurrentControlSet\\Control\\CrashControl";
    let switch = |t: &str, d: &str, path: &'static str, name: &'static str| {
        flip(t, d, reg::dword(Root::Lm, path, name) == Some(1), move |h, on| {
            later(h, move || Ok(admin(&format!("Set-ItemProperty 'HKLM:\\{path}' {name} {}", on as u32))?), None);
        })
    };
    let open = |t: &str, d: &str, target: &'static str, arg: &'static str| button(t, d, "Open", move |_| ctx::open_args(target, arg));
    vec![
        head("Startup"),
        open("Startup apps", "Apps that start when you sign in.", "rusted:tweaks", "startup"),
        open("Services", "Programs that run in the background.", "rusted:services", ""),
        switch("Fast startup", "Starts faster after shutting down. Needs administrator rights.", POWER, "HiberbootEnabled"),
        switch("Restart after a system error", "Needs administrator rights.", CRASH, "AutoReboot"),
        head("Recovery"),
        button("Create a restore point", "Saves the state of Windows. Needs administrator rights.", "Create", |h| {
            later(h, || admin("Checkpoint-Computer -Description 'Created with Rusted' -RestorePointType MODIFY_SETTINGS -WarningAction Stop").map_err(|_| "No restore point was created. System protection may be off, or one was made in the last 24 hours.".to_string()), None);
        }),
        button("System Restore", "Go back to a restore point. Windows does this in its own window.", "Open", |_| crate::ui::open_native("rstrui.exe")),
        button("Advanced startup", "Restarts into the menu with Safe Mode, repair and System Restore.", "Restart\u{2026}", |h| restart(h, "Restart into the advanced startup menu now? Programs that are open will close.", "/r /o /t 0", false)),
        button("Firmware settings", "Restarts into the UEFI settings of this PC. Needs administrator rights.", "Restart\u{2026}", |h| restart(h, "Restart into the firmware settings now? Programs that are open will close.", "/r /fw /t 0", true)),
        head("Windows"),
        button("System Configuration", "The full window of Windows with boot options.", "Open", |_| crate::ui::open_native("msconfig.exe")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_names() {
        assert_eq!(clock_time(" 7:05 "), Some("07:05".into()));
        assert!(clock_time("24:00").is_none() && clock_time("7").is_none() && clock_time("9:00'; x").is_none());
        assert!(good_var("JAVA_HOME") && !good_var("") && !good_var("a=b"));
    }
}
