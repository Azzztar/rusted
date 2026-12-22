//! Wi-Fi through the Windows WLAN service: networks in range, joining, turning the radio on and off.
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::WiFi::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: String,
    pub signal: u32,
    pub secure: bool,
    pub connected: bool,
    /// profile saved in Windows (no password needed)
    pub profile: Option<String>,
    auth: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    /// this PC has a Wi-Fi adapter
    pub present: bool,
    pub on: bool,
    pub list: Vec<Network>,
    /// Windows refused the list (location access is off)
    pub blocked: bool,
}

struct Client(HANDLE, GUID);

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

fn text(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}

fn open() -> Option<Client> {
    unsafe {
        let (mut v, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
            return None;
        }
        let mut c = Client(h, GUID::zeroed());
        let mut l: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut l) != 0 || l.is_null() {
            return None;
        }
        let n = (*l).dwNumberOfItems;
        if n > 0 {
            c.1 = (*l).InterfaceInfo[0].InterfaceGuid;
        }
        WlanFreeMemory(l as _);
        (n > 0).then_some(c)
    }
}

fn radio(c: &Client) -> Option<WLAN_RADIO_STATE> {
    unsafe {
        let (mut n, mut p) = (0u32, std::ptr::null_mut());
        if WlanQueryInterface(c.0, &c.1, wlan_intf_opcode_radio_state, None, &mut n, &mut p, None) != 0 || p.is_null() {
            return None;
        }
        let r = std::ptr::read_unaligned(p as *const WLAN_RADIO_STATE);
        WlanFreeMemory(p);
        Some(r)
    }
}

pub fn read() -> Wifi {
    let Some(c) = open() else { return Wifi::default() };
    let on = radio(&c).map(|r| (0..r.dwNumberOfPhys.min(64) as usize).any(|i| r.PhyRadioState[i].dot11SoftwareRadioState == dot11_radio_state_on && r.PhyRadioState[i].dot11HardwareRadioState != dot11_radio_state_off)).unwrap_or(true);
    let mut out = Wifi { present: true, on, ..Default::default() };
    if !on {
        return out;
    }
    unsafe {
        let mut l: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        let r = WlanGetAvailableNetworkList(c.0, &c.1, 0, None, &mut l);
        if r != 0 || l.is_null() {
            out.blocked = r == ERROR_ACCESS_DENIED.0;
            return out;
        }
        let items = std::slice::from_raw_parts((*l).Network.as_ptr(), (*l).dwNumberOfItems as usize);
        for n in items {
            let len = (n.dot11Ssid.uSSIDLength as usize).min(32);
            let name = String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..len]).to_string();
            if name.trim().is_empty() {
                continue;
            }
            let p = text(&n.strProfileName);
            let net = Network {
                name,
                signal: n.wlanSignalQuality,
                secure: n.bSecurityEnabled.as_bool(),
                connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                profile: (!p.is_empty()).then_some(p),
                auth: n.dot11DefaultAuthAlgorithm.0,
            };
            // the same network can be listed once per saved profile
            match out.list.iter_mut().find(|o| o.name == net.name) {
                Some(o) => {
                    if net.connected || (o.profile.is_none() && net.profile.is_some()) {
                        *o = net;
                    }
                }
                None => out.list.push(net),
            }
        }
        WlanFreeMemory(l as _);
    }
    out.list.sort_by_key(|n| (!n.connected, n.profile.is_none(), 100 - n.signal.min(100)));
    out
}

/// Ask the adapter to look for networks again (results arrive a few seconds later)
pub fn scan() {
    if let Some(c) = open() {
        unsafe {
            WlanScan(c.0, &c.1, None, None, None);
        }
    }
}

pub fn set_radio(on: bool) -> bool {
    let Some(c) = open() else { return false };
    let Some(r) = radio(&c) else { return false };
    let mut ok = false;
    for i in 0..r.dwNumberOfPhys.min(64) as usize {
        let s = WLAN_PHY_RADIO_STATE { dwPhyIndex: r.PhyRadioState[i].dwPhyIndex, dot11SoftwareRadioState: if on { dot11_radio_state_on } else { dot11_radio_state_off }, dot11HardwareRadioState: r.PhyRadioState[i].dot11HardwareRadioState };
        ok |= unsafe { WlanSetInterface(c.0, &c.1, wlan_intf_opcode_radio_state, std::mem::size_of::<WLAN_PHY_RADIO_STATE>() as u32, &s as *const _ as _, None) } == 0;
    }
    ok
}

pub fn disconnect() {
    if let Some(c) = open() {
        unsafe {
            WlanDisconnect(c.0, &c.1, None);
        }
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Networks that need a user name (enterprise) cannot be joined from the panel
pub fn enterprise(n: &Network) -> bool {
    n.secure && n.profile.is_none() && ![DOT11_AUTH_ALGO_RSNA_PSK.0, DOT11_AUTH_ALGO_WPA_PSK.0, DOT11_AUTH_ALGO_WPA3_SAE.0].contains(&n.auth)
}

/// Join a network and wait until it is connected. A password is needed only without a saved profile.
pub fn join(n: &Network, password: &str) -> Result<(), String> {
    let c = open().ok_or("Wi-Fi is not available.")?;
    unsafe {
        let created = n.profile.is_none();
        let profile = match &n.profile {
            Some(p) => p.clone(),
            None => {
                let sec = if n.secure {
                    let (auth, enc) = match n.auth {
                        a if a == DOT11_AUTH_ALGO_WPA3_SAE.0 => ("WPA3SAE", "AES"),
                        a if a == DOT11_AUTH_ALGO_WPA_PSK.0 => ("WPAPSK", "TKIP"),
                        _ => ("WPA2PSK", "AES"),
                    };
                    format!("<authEncryption><authentication>{auth}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", xml(password))
                } else {
                    "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".into()
                };
                let name = xml(&n.name);
                let doc = format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security>{sec}</security></MSM></WLANProfile>");
                let mut reason = 0u32;
                // flag 2 = for this user only; falls back to a profile for the PC when that is not supported
                let d = HSTRING::from(doc);
                let mut r = WlanSetProfile(c.0, &c.1, 2, &d, PCWSTR::null(), true, None, &mut reason);
                if r != 0 {
                    r = WlanSetProfile(c.0, &c.1, 0, &d, PCWSTR::null(), true, None, &mut reason);
                }
                if r != 0 {
                    return Err("The password is not valid for this network.".into());
                }
                n.name.clone()
            }
        };
        let hp = HSTRING::from(profile.as_str());
        let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(hp.as_ptr()), pDot11Ssid: std::ptr::null_mut(), pDesiredBssidList: std::ptr::null_mut(), dot11BssType: dot11_BSS_type_infrastructure, dwFlags: 0 };
        let mut ok = WlanConnect(c.0, &c.1, &p, None) == 0;
        if ok {
            ok = false;
            for _ in 0..30 {
                std::thread::sleep(std::time::Duration::from_millis(400));
                if read().list.iter().any(|x| x.connected && x.name == n.name) {
                    ok = true;
                    break;
                }
            }
        }
        if !ok {
            if created {
                // do not keep a profile with a wrong password
                WlanDeleteProfile(c.0, &c.1, &hp, None);
            }
            return Err(format!("Could not join \u{201C}{}\u{201D}.", n.name));
        }
        Ok(())
    }
}
