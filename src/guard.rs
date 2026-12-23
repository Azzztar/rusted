//! Windows Security inside System Settings: Defender scans, threats, firewall, and installing updates.
//! Microsoft Defender and Windows Update do the work; these pages only show and start it.
use crate::appkit;
use crate::gfx::rgb;
use crate::more::*;
use crate::reg::{self, Root};
use crate::services::elevated_for;
use crate::sysart::{tell, work};
use crate::system::Item;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::*;

const GREEN: u32 = 0x30d158;
const ORANGE: u32 = 0xff9f0a;
const RED: u32 = 0xff453a;

pub fn hero(g: char, title: &str, sub: &str, c: u32) -> Item {
    Item::Hero(g, title.into(), sub.into(), rgb(c))
}

// ---------- virus protection ----------

pub fn load_security() {
    put("mp", table("$s=Get-MpComputerStatus -ErrorAction SilentlyContinue; if ($s) { $e=[cultureinfo]'en-US'; function D($d) { if ($d -and $d.Year -gt 2000) { $d.ToString('d MMMM yyyy, HH:mm',$e) } }; \"$($s.AntivirusEnabled)`t$($s.RealTimeProtectionEnabled)`t$($s.AntivirusSignatureVersion)`t$(D $s.AntivirusSignatureLastUpdated)`t$(D $s.QuickScanEndTime)`t$(D $s.FullScanEndTime)`t$($s.DefenderSignaturesOutOfDate)`t$($s.AMRunningMode)\" }; $o=@(Get-CimInstance -Namespace root/SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction SilentlyContinue | Where-Object { ($_.productState -band 0x1000) -and $_.displayName -notmatch 'Defender' }); \"other`t$($o.displayName -join ', ')\""));
    load_threats();
}

pub fn load_threats() {
    // 1 = the threat is still there
    put("threats", table("$n=@{}; Get-MpThreat -ErrorAction SilentlyContinue | ForEach-Object { $n[$_.ThreatID]=$_ }; Get-MpThreatDetection -ErrorAction SilentlyContinue | Sort-Object InitialDetectionTime -Descending | Select-Object -First 60 | ForEach-Object { $t=$n[$_.ThreatID]; $f=@($_.Resources | Where-Object { $_ -like 'file:*' })[0] -replace '^file:_',''; \"$($t.ThreatName)`t$($_.InitialDetectionTime.ToString('d MMMM yyyy, HH:mm',[cultureinfo]'en-US'))`t$($_.ThreatStatusID)`t$f`t$($t.IsActive)\" }"));
}

fn mpcmd() -> std::path::PathBuf {
    std::path::Path::new(&std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into())).join("Windows Defender\\MpCmdRun.exe")
}

fn defender(args: &[&str]) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(mpcmd()).args(args).creation_flags(0x08000000).output().ok()?.status.code()
}

fn scan(h: HWND, kind: &'static str, folder: Option<String>) {
    if !word("scan").is_empty() {
        return;
    }
    say("scan", kind);
    drop_("scan_end");
    work(h, move || {
        let r = match (&folder, kind) {
            (Some(f), _) => defender(&["-Scan", "-ScanType", "3", "-File", f]),
            (None, "Full scan") => defender(&["-Scan", "-ScanType", "2"]),
            _ => defender(&["-Scan", "-ScanType", "1"]),
        };
        let stopped = word("scan") == "stop";
        load_security();
        say("scan_end", match r {
            _ if stopped => "The scan was stopped.",
            Some(0) => "The scan is finished. No threats were found.",
            Some(2) => "The scan is finished. Look at the threat history.",
            _ => "The scan could not be completed.",
        });
        drop_("scan");
    });
}

pub fn active_threats() -> usize {
    got("threats").unwrap_or_default().iter().filter(|r| cell(r, 4) == "True").count()
}

const FW: &str = "SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy";
/// Name in the registry, name for commands, title, explanation
const ZONES: [(&str, &str, &str, &str); 3] = [
    ("StandardProfile", "Private", "Private networks", "At home or at work, where you trust the other devices."),
    ("PublicProfile", "Public", "Public networks", "In places such as cafes and airports."),
    ("DomainProfile", "Domain", "Company networks", "Networks managed by a company."),
];

fn wall(z: &str) -> bool {
    reg::dword(Root::Lm, &format!("{FW}\\{z}"), "EnableFirewall") != Some(0)
}

pub fn security(_: HWND, _: &str) -> Vec<Item> {
    let mut v = Vec::new();
    let mp = got("mp");
    let row = mp.as_ref().and_then(|t| t.iter().find(|r| r[0] != "other").cloned()).unwrap_or_default();
    let other = mp.as_ref().and_then(|t| t.iter().find(|r| r[0] == "other")).map(|r| cell(r, 1).to_string()).unwrap_or_default();
    let on = cell(&row, 0) == "True" && cell(&row, 1) == "True";
    let busy = word("scan");
    let walls = ZONES.iter().all(|z| wall(z.0));
    v.push(if mp.is_none() {
        hero('\u{EA18}', "Checking\u{2026}", "Reading the state of this PC.", 0x8e8e93)
    } else if !busy.is_empty() {
        hero('\u{E721}', if busy == "stop" { "Stopping the scan\u{2026}" } else { "Scanning\u{2026}" }, "You can keep working. The scan goes on when this window is closed.", 0x0a84ff)
    } else if active_threats() > 0 {
        hero('\u{EA39}', "A threat needs your attention", "Look at the threat history below.", RED)
    } else if !on && other.is_empty() {
        hero('\u{E7BA}', "Virus protection is off", "Turn it on in Windows Security.", RED)
    } else if !walls {
        hero('\u{E7BA}', "A firewall is off", "Turn it on below.", ORANGE)
    } else if cell(&row, 6) == "True" {
        hero('\u{E7BA}', "Definitions are out of date", "Update them below.", ORANGE)
    } else {
        hero('\u{EA18}', "This PC is protected", if other.is_empty() { "No action needed." } else { &other }, GREEN)
    });
    v.push(head("Virus protection"));
    if !row.is_empty() {
        v.push(info("Real-time protection", if on { "On" } else { "Off" }));
        let last = |i: usize| if cell(&row, i).is_empty() { "Not run yet".to_string() } else { format!("Last finished on {}", cell(&row, i)) };
        if busy.is_empty() {
            v.push(button("Quick scan", &last(4), "Scan Now", |h| scan(h, "Quick scan", None)));
            v.push(button("Full scan", &format!("Every file on this PC. This can take hours. {}", last(5)), "Scan Now", |h| scan(h, "Full scan", None)));
            v.push(button("Scan a folder", "", "Choose\u{2026}", |h| {
                if let Some(f) = appkit::pick_folder(h) {
                    scan(h, "Folder scan", Some(f));
                }
            }));
        } else {
            v.push(button(if busy == "stop" { "Scan" } else { &busy }, "Running", "Stop", |h| {
                say("scan", "stop");
                work(h, || {
                    defender(&["-Scan", "-Cancel"]);
                });
            }));
        }
        let e = word("scan_end");
        if !e.is_empty() {
            v.push(info("Last result", e));
        }
        let up = !word("defs").is_empty();
        v.push(button("Definitions", &format!("Version {}, from {}", cell(&row, 2), cell(&row, 3)), if up { "Updating\u{2026}" } else { "Update" }, |h| {
            if !word("defs").is_empty() {
                return;
            }
            say("defs", "1");
            later(h, || {
                let r = defender(&["-SignatureUpdate"]);
                load_security();
                drop_("defs");
                if r == Some(0) { Ok(()) } else { Err("The definitions could not be updated now. Check your connection.".into()) }
            }, None);
        }));
        let n = got("threats").map(|t| t.len()).unwrap_or(0);
        v.push(sub("Threat history", &if n == 0 { "Nothing found".to_string() } else { format!("{n} found, {} active", active_threats()) }, THREATS));
    } else if mp.is_some() {
        v.push(info("Virus protection", if other.is_empty() { "Not reported by Windows" } else { &other }));
    }
    v.push(head("Firewall"));
    for (key, name, title, about) in ZONES {
        v.push(flip(title, about, wall(key), move |h, on| {
            if !on && !appkit::ask(h, &format!("Turn off the firewall for {}? Other devices in such a network can then reach this PC.", title.to_lowercase())) {
                return;
            }
            later(h, move || Ok(admin(&format!("Set-NetFirewallProfile -Profile {name} -Enabled {}", if on { "True" } else { "False" }))?), None);
        }));
    }
    v.push(sub("Apps allowed through the firewall", "", FIREWALL));
    v.push(head("This device"));
    let state = |b: Option<u32>| match b { Some(1) => "On", Some(_) => "Off", None => "Not reported" };
    v.push(info("Memory integrity", state(reg::dword(Root::Lm, "SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity", "Enabled"))));
    v.push(info("Secure Boot", state(reg::dword(Root::Lm, "SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State", "UEFISecureBootEnabled"))));
    v.push(info("Ask before apps make changes", state(reg::dword(Root::Lm, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System", "EnableLUA"))));
    v.push(head("More"));
    v.push(Item::Link("Protection settings".into(), "Real-time protection, exclusions and ransomware protection can be changed only in Windows Security.".into(), crate::system::A_NATIVE, "Windows Security", "windowsdefender://threatsettings".into()));
    v
}

pub fn threats(_: HWND, _: &str) -> Vec<Item> {
    let Some(l) = got("threats") else { return vec![note("Reading the history\u{2026}")] };
    if l.is_empty() {
        return vec![hero('\u{EA18}', "No threats found", "Microsoft Defender has not found anything on this PC.", GREEN)];
    }
    let mut v = vec![head("Found by Microsoft Defender")];
    for r in &l {
        let active = cell(r, 4) == "True";
        // numbers used by Windows for the state of a threat
        let state = match cell(r, 2) {
            "2" | "102" => "Cleaned",
            "3" | "103" => "Quarantined",
            "4" | "104" => "Removed",
            "5" | "105" => "Allowed",
            "6" | "106" => "Blocked",
            _ if active => "Needs your attention",
            _ => "No longer active",
        };
        let name = if r[0].is_empty() { "Unknown threat" } else { &r[0] };
        v.push(still(if active { '\u{EA39}' } else { '\u{E73E}' }, name, &format!("{state}  \u{00B7}  {}  \u{00B7}  {}", cell(r, 1), cell(r, 3))));
    }
    v.push(Item::Link("Restore or remove".into(), "Quarantined items can be managed only in Windows Security.".into(), crate::system::A_NATIVE, "Windows Security", "windowsdefender://history".into()));
    v
}

// ---------- firewall apps ----------

/// Value of a field in a stored rule: "v2.32|Action=Allow|Dir=In|App=C:\\x.exe|"
fn part<'a>(rule: &'a str, key: &str) -> Option<&'a str> {
    rule.split('|').find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
}

/// Programs with rules for incoming connections: name, program, allowed now, rule ids
fn allowed(rules: Vec<(String, String)>) -> Vec<(String, String, bool, Vec<String>)> {
    let mut out: Vec<(String, String, bool, Vec<String>)> = Vec::new();
    for (id, r) in rules {
        if part(&r, "Dir") != Some("In") || part(&r, "Action") != Some("Allow") {
            continue;
        }
        let Some(app) = part(&r, "App").filter(|a| a.contains('\\')) else { continue };
        let l = app.to_lowercase();
        if l.starts_with("%systemroot%") || l.starts_with("c:\\windows\\") {
            continue;
        }
        let on = part(&r, "Active") == Some("TRUE");
        if let Some(x) = out.iter_mut().find(|x| x.1.to_lowercase() == l) {
            x.2 |= on;
            x.3.push(id);
            continue;
        }
        let stem = app.rsplit('\\').next().unwrap_or(app).trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
        let name = part(&r, "Name").filter(|n| !n.starts_with('@') && !n.is_empty() && !n.contains('\\')).map(|n| n.to_string()).unwrap_or(stem);
        out.push((name, app.to_string(), on, vec![id]));
    }
    out.sort_by_key(|x| x.0.to_lowercase());
    out
}

pub fn firewall(_: HWND, q: &str) -> Vec<Item> {
    let mut v = Vec::new();
    if q.is_empty() {
        v.push(button("Allow another app", "Needs administrator rights.", "Choose\u{2026}", |h| {
            let Some(p) = appkit::open_file(h, &[("Programs", "*.exe")]) else { return };
            let name = std::path::Path::new(&p).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if appkit::ask(h, &format!("Allow other devices to connect to {name}?\nOnly allow programs you trust.")) {
                later(h, move || Ok(admin(&format!("New-NetFirewallRule -DisplayName {} -Direction Inbound -Action Allow -Program {} | Out-Null", quoted(&name), quoted(&p)))?), None);
            }
        }));
    }
    let rules = reg::values(Root::Lm, &format!("{FW}\\FirewallRules")).into_iter().map(|(n, _, b)| (n, reg::text(&b))).collect();
    let l: Vec<_> = allowed(rules).into_iter().filter(|x| x.0.to_lowercase().contains(q) || x.1.to_lowercase().contains(q)).collect();
    v.push(head("Apps other devices may connect to"));
    if l.is_empty() {
        v.push(still('\u{E73E}', "None", ""));
    }
    for (name, app, on, ids) in l {
        v.push(flip(&name, &app, on, move |h, on| {
            let ids = ids.iter().map(|i| quoted(i)).collect::<Vec<_>>().join(",");
            later(h, move || Ok(admin(&format!("Set-NetFirewallRule -Name {ids} -Enabled {}", if on { "True" } else { "False" }))?), None);
        }));
    }
    v.push(note("Each change needs administrator rights."));
    v
}

// ---------- updates ----------

pub fn load_updates() {
    let (o, e) = shell("$ErrorActionPreference='Stop'; $r=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher().Search('IsInstalled=0 and IsHidden=0'); foreach ($u in $r.Updates) { \"$($u.Title -replace \"`t\",' ')`t$($u.Identity.UpdateID)`t$($u.IsDownloaded)`t$($u.BrowseOnly -or $u.Type -eq 2 -or $u.DeploymentAction -eq 4)`t$(@($u.Categories | ForEach-Object { $_.Name }) -contains 'Upgrades')\" }; \"restart`t$((New-Object -ComObject Microsoft.Update.SystemInfo).RebootRequired)\"; 'END'", &[]);
    if o.lines().last().map(|l| l.trim()) == Some("END") {
        let mut t: Table = o.lines().filter(|l| l.contains('\t')).map(|l| l.split('\t').map(|c| c.trim().to_string()).collect()).collect();
        t.sort_by_key(|r| cell(r, 3) == "True");
        if t.iter().any(|r| r[0] == "restart" && cell(r, 1) == "True") {
            say("restart", "1");
        }
        t.retain(|r| r[0] != "restart");
        // the needed ones are chosen at first
        put("chosen", t.iter().filter(|r| cell(r, 3) != "True" && cell(r, 4) != "True").map(|r| vec![cell(r, 1).to_string()]).collect());
        put("updates", t);
        drop_("updates_error");
    } else {
        put("updates", Vec::new());
        say("updates_error", if e.contains("8024402") || e.contains("80072") { "The update server cannot be reached. Check your connection." } else { "Windows could not look for updates now." });
    }
}

/// Written by the installing command, which runs as administrator, and read here
const PROGRESS: &str = "SOFTWARE\\RustedUpdate";

fn is_id(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn install_command(ids: &[String]) -> String {
    let ids = ids.iter().filter(|i| is_id(i)).map(|i| format!("'{i}'")).collect::<Vec<_>>().join(",");
    format!("$k='HKLM:\\{PROGRESS}'; New-Item $k -Force | Out-Null; $ids=@({ids}); $s=New-Object -ComObject Microsoft.Update.Session; Set-ItemProperty $k State 'Preparing'; $l=@($s.CreateUpdateSearcher().Search('IsInstalled=0 and IsHidden=0').Updates | Where-Object {{ $ids -contains $_.Identity.UpdateID }}); $n=0; $bad=0; $re=0; if (-not $l.Count) {{ $bad=1 }}; foreach ($u in $l) {{ $n++; try {{ if (-not $u.EulaAccepted) {{ $u.AcceptEula() }}; $c=New-Object -ComObject Microsoft.Update.UpdateColl; [void]$c.Add($u); if (-not $u.IsDownloaded) {{ Set-ItemProperty $k State \"Downloading $n of $($l.Count)\"; $d=$s.CreateUpdateDownloader(); $d.Updates=$c; [void]$d.Download() }}; Set-ItemProperty $k State \"Installing $n of $($l.Count)\"; $i=$s.CreateUpdateInstaller(); $i.Updates=$c; $x=$i.Install(); if (2,3 -notcontains $x.ResultCode) {{ $bad++ }}; if ($x.RebootRequired) {{ $re=1 }} }} catch {{ $bad++ }} }}; Remove-Item $k -Force; if ($bad) {{ exit 4 }}; if ($re) {{ exit 3 }}")
}

fn install(h: HWND, ids: Vec<String>) {
    static RUN: AtomicU32 = AtomicU32::new(0);
    if !word("install").is_empty() {
        return;
    }
    say("install", "Waiting for administrator rights");
    let me = RUN.fetch_add(1, Ordering::SeqCst) + 1;
    let to = h.0 as isize;
    std::thread::spawn(move || {
        while RUN.load(Ordering::SeqCst) == me && !word("install").is_empty() {
            if let Some(s) = reg::sz(Root::Lm, PROGRESS, "State") {
                if s != word("install") && !word("install").is_empty() {
                    say("install", &s);
                    tell(to);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    });
    later(h, move || {
        // three hours at most
        let r = elevated_for("powershell.exe", &encoded(&install_command(&ids)), 3 * 3600 * 1000);
        RUN.fetch_add(1, Ordering::SeqCst);
        drop_("install");
        if r == Some(3) {
            say("restart", "1");
        }
        if r.is_some() {
            drop_("history");
            drop_("updates");
            tell(to);
            load_updates();
        }
        match r {
            Some(0) | Some(3) => Ok(()),
            Some(259) => Err("Windows is still installing. Look again later.".into()),
            Some(_) => Err("Some updates could not be installed. The update history shows more.".into()),
            None => Err("Administrator rights are needed to install updates.".into()),
        }
    }, None);
}

pub fn updates(_: HWND, _: &str) -> Vec<Item> {
    let mut v = Vec::new();
    let err = word("updates_error");
    let run = word("install");
    let list = got("updates");
    let restart = !word("restart").is_empty();
    let n = list.as_ref().map(|l| l.len()).unwrap_or(0);
    v.push(if !run.is_empty() {
        hero('\u{E896}', &format!("{run}\u{2026}"), "Keep this PC on and this window open.", 0x0a84ff)
    } else if restart {
        hero('\u{E777}', "Restart to finish", "Updates are installed and need a restart.", ORANGE)
    } else if list.is_none() {
        hero('\u{E895}', "Looking for updates\u{2026}", "This can take a minute.", 0x0a84ff)
    } else if !err.is_empty() {
        hero('\u{E7BA}', "No answer", &err, ORANGE)
    } else if n == 0 {
        hero('\u{E73E}', "Windows is up to date", "", GREEN)
    } else {
        hero('\u{E896}', &format!("{n} update{} available", if n == 1 { "" } else { "s" }), "Choose what to install.", 0x0a84ff)
    });
    if restart && run.is_empty() {
        v.push(button("Restart now", "Save your work first.", "Restart\u{2026}", |h| {
            if appkit::ask(h, "Restart this PC now? Programs that are open will close.") {
                crate::sys::power(crate::sys::Power::Restart);
            }
        }));
    }
    let chosen: Vec<String> = got("chosen").unwrap_or_default().into_iter().map(|r| r[0].clone()).collect();
    if n > 0 {
        v.push(head("Available"));
    }
    for r in list.iter().flatten() {
        let title = r[0].replace(" - ", ", ");
        let id = cell(r, 1).to_string();
        if cell(r, 4) == "True" {
            v.push(Item::Link(title, "A new version of Windows is installed by Windows itself.".into(), crate::system::A_NATIVE, "Windows Settings", "ms-settings:windowsupdate-action".into()));
            continue;
        }
        let about = [if cell(r, 3) == "True" { "Optional" } else { "" }, if cell(r, 2) == "True" { "Downloaded" } else { "Not downloaded yet" }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  \u{00B7}  ");
        let on = chosen.contains(&id);
        v.push(flip(&title, &about, on, move |_, on| {
            let mut c = got("chosen").unwrap_or_default();
            c.retain(|r| r[0] != id);
            if on {
                c.push(vec![id.clone()]);
            }
            put("chosen", c);
        }));
    }
    if list.is_some() && run.is_empty() {
        if !chosen.is_empty() {
            v.push(button("Install the chosen updates", "Needs administrator rights.", "Install\u{2026}", move |h| {
                if appkit::ask(h, "Install the chosen updates? This also accepts their license terms from Microsoft and the makers of your devices.") {
                    install(h, chosen.clone());
                }
            }));
        }
        v.push(button("Look again", "", "Check Now", |h| {
            drop_("updates");
            work(h, load_updates);
        }));
    }
    v.push(sub("Update history", "", HISTORY));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firewall_rules_are_grouped() {
        let r = |id: &str, t: &str| (id.to_string(), t.to_string());
        let l = allowed(vec![
            r("a", "v2.32|Action=Allow|Active=TRUE|Dir=In|Protocol=6|App=C:\\Games\\Play.exe|Name=Play|"),
            r("b", "v2.32|Action=Allow|Active=FALSE|Dir=In|Protocol=17|App=c:\\games\\play.exe|Name=Play|"),
            r("c", "v2.32|Action=Block|Active=TRUE|Dir=In|App=C:\\x\\y.exe|Name=No|"),
            r("d", "v2.32|Action=Allow|Active=TRUE|Dir=Out|App=C:\\x\\y.exe|Name=No|"),
            r("e", "v2.32|Action=Allow|Active=TRUE|Dir=In|App=%SystemRoot%\\system32\\svchost.exe|Name=No|"),
            r("f", "v2.32|Action=Allow|Active=FALSE|Dir=In|App=C:\\x\\Tool.exe|Name=@{abc?ms-resource}|"),
        ]);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].0.as_str(), l[0].2, l[0].3.len()), ("Play", true, 2));
        assert_eq!((l[1].0.as_str(), l[1].2), ("Tool", false));
    }

    #[test]
    fn only_ids_reach_the_command() {
        let c = install_command(&["851d8f47-d9c9-43de-8522-98e18e5a8d64".into(), "x'; Remove-Item C:\\".into()]);
        assert!(c.contains("$ids=@('851d8f47-d9c9-43de-8522-98e18e5a8d64')") && !c.contains("Remove-Item C:"));
    }
}
