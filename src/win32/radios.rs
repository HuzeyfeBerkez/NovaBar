use crate::config::to_wide;
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED,
    ES_SYSTEM_REQUIRED, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Debug, Clone)]
pub struct RadioSnapshot {
    pub has_bluetooth: bool,
    pub bluetooth_on: bool,
    pub bluetooth_subtitle: String,
    pub has_wifi: bool,
    pub wifi_on: bool,
    pub wifi_subtitle: String,
}

impl Default for RadioSnapshot {
    fn default() -> Self {
        Self {
            has_bluetooth: false,
            bluetooth_on: false,
            bluetooth_subtitle: "Kontrol ediliyor...".into(),
            has_wifi: false,
            wifi_on: false,
            wifi_subtitle: "Ethernet / Ağ".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetworkInfo {
    pub is_online: bool,
    pub is_wifi: bool,
    pub is_ethernet: bool,
    pub adapter_name: String,
    pub ip_address: String,
    pub link_speed_mbps: u64,
    pub glyph: &'static str,
    pub summary: String,
}

impl Default for NetworkInfo {
    fn default() -> Self {
        Self {
            is_online: true,
            is_wifi: false,
            is_ethernet: false,
            adapter_name: "Ağ".into(),
            ip_address: String::new(),
            link_speed_mbps: 0,
            glyph: "\u{E839}",
            summary: "Bağlı".into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BatteryInfo {
    pub has_battery: bool,
    pub percent: i32,
    pub is_charging: bool,
    pub glyph: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct SystemMetrics {
    pub cpu_percent: i32,
    pub ram_percent: i32,
    pub ram_detail: String,
}

pub struct CpuSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    has_prev: bool,
}

impl CpuSampler {
    pub fn new() -> Self {
        Self { prev_idle: 0, prev_kernel: 0, prev_user: 0, has_prev: false }
    }

    pub fn sample(&mut self) -> SystemMetrics {
        let mut cpu = 0;
        unsafe {
            let mut idle = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
                let i = ft_u64(idle);
                let k = ft_u64(kernel);
                let u = ft_u64(user);
                if self.has_prev {
                    let id = i.saturating_sub(self.prev_idle);
                    let tot = k.saturating_sub(self.prev_kernel) + u.saturating_sub(self.prev_user);
                    if tot > 0 {
                        let busy = (1.0 - (id as f64 / tot as f64)) * 100.0;
                        cpu = busy.clamp(0.0, 100.0).round() as i32;
                    }
                }
                self.prev_idle = i;
                self.prev_kernel = k;
                self.prev_user = u;
                self.has_prev = true;
            }
        }

        let mut ram_pct = 0;
        let mut ram_detail = String::new();
        unsafe {
            let mut mem = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut mem).is_ok() {
                ram_pct = mem.dwMemoryLoad.min(100) as i32;
                let total_gb = mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0);
                let used_gb = (mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys)) as f64 / (1024.0 * 1024.0 * 1024.0);
                ram_detail = format!("{:.1} / {:.1} GB", used_gb, total_gb);
            }
        }

        SystemMetrics {
            cpu_percent: cpu,
            ram_percent: ram_pct,
            ram_detail,
        }
    }
}

fn ft_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn query_battery() -> BatteryInfo {
    unsafe {
        let mut st = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut st).is_err() {
            return BatteryInfo { glyph: "\u{E83F}", ..Default::default() };
        }
        let has_bat = (st.BatteryFlag & 128) == 0 && st.BatteryFlag != 255 && st.BatteryLifePercent <= 100;
        let pct = if has_bat { st.BatteryLifePercent as i32 } else { 100 };
        let charging = st.ACLineStatus == 1;
        let glyph = if charging {
            "\u{E83E}"
        } else if pct >= 90 {
            "\u{E83F}"
        } else if pct >= 60 {
            "\u{E858}"
        } else if pct >= 30 {
            "\u{E854}"
        } else {
            "\u{E851}"
        };
        BatteryInfo {
            has_battery: has_bat,
            percent: pct,
            is_charging: charging,
            glyph,
        }
    }
}

pub fn query_network_info() -> NetworkInfo {
    unsafe {
        let mut buf_len = 16384u32;
        let mut buf = vec![0u8; buf_len as usize];
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut ret = GetAdaptersAddresses(
            AF_INET.0 as u32,
            flags,
            None,
            Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut buf_len,
        );
        if ret == 111 {
            // ERROR_BUFFER_OVERFLOW
            buf.resize(buf_len as usize, 0);
            ret = GetAdaptersAddresses(
                AF_INET.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut buf_len,
            );
        }
        if ret != 0 {
            return NetworkInfo::default();
        }

        let mut best: Option<NetworkInfo> = None;
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let a = &*cur;
            // IfType: 6 = Ethernet, 71 = IEEE80211 (Wi-Fi), 24 = Loopback, 131 = Tunnel
            let if_type = a.IfType;
            let is_up = a.OperStatus == IfOperStatusUp;
            if is_up && if_type != 24 && if_type != 131 {
                let name = if !a.FriendlyName.is_null() {
                    a.FriendlyName.to_string().unwrap_or_else(|_| "Ağ".into())
                } else {
                    "Ağ".into()
                };
                let mut ip = String::new();
                let mut uni = a.FirstUnicastAddress;
                while !uni.is_null() {
                    let sa = (*uni).Address.lpSockaddr;
                    if !sa.is_null() && (*sa).sa_family == AF_INET {
                        let sin = &*(sa as *const SOCKADDR_IN);
                        let bytes = sin.sin_addr.S_un.S_addr.to_ne_bytes();
                        if bytes[0] != 169 && bytes[0] != 127 {
                            ip = format!("{}.{}.{}.{}", bytes[0], bytes[1], bytes[2], bytes[3]);
                            break;
                        }
                    }
                    uni = (*uni).Next;
                }

                let is_wifi = if_type == 71;
                let is_eth = if_type == 6;
                let speed_mbps = a.TransmitLinkSpeed / 1_000_000;
                let info = NetworkInfo {
                    is_online: true,
                    is_wifi,
                    is_ethernet: is_eth,
                    adapter_name: name.clone(),
                    ip_address: ip.clone(),
                    link_speed_mbps: speed_mbps,
                    glyph: if is_wifi { "\u{E701}" } else { "\u{E839}" },
                    summary: if is_wifi {
                        format!("Wi-Fi: {}", name)
                    } else {
                        format!("Ethernet: {}", name)
                    },
                };

                // Prefer adapter that has a real IPv4 address & is Ethernet/Wi-Fi
                if !ip.is_empty() && (is_eth || is_wifi) {
                    return info;
                }
                if best.is_none() {
                    best = Some(info);
                }
            }
            cur = a.Next;
        }

        best.unwrap_or(NetworkInfo {
            is_online: false,
            is_wifi: false,
            is_ethernet: false,
            adapter_name: "Bağlantı yok".into(),
            ip_address: String::new(),
            link_speed_mbps: 0,
            glyph: "\u{EB55}",
            summary: "İnternet bağlantısı yok".into(),
        })
    }
}

pub fn refresh_radios_async(target: Arc<Mutex<RadioSnapshot>>) {
    std::thread::spawn(move || {
        let snap = query_radios_blocking();
        if let Ok(mut g) = target.lock() {
            *g = snap;
        }
    });
}

fn query_radios_blocking() -> RadioSnapshot {
    let mut snap = RadioSnapshot::default();
    let Ok(access_op) = Radio::RequestAccessAsync() else {
        snap.bluetooth_subtitle = "Ayarları aç".into();
        return snap;
    };
    let Ok(access) = access_op.get() else {
        snap.bluetooth_subtitle = "Ayarları aç".into();
        return snap;
    };
    if access != RadioAccessStatus::Allowed {
        snap.bluetooth_subtitle = "İzin gerekli".into();
        return snap;
    }

    let Ok(radios_op) = Radio::GetRadiosAsync() else {
        return snap;
    };
    let Ok(radios) = radios_op.get() else {
        return snap;
    };

    let mut found_bt = false;
    let mut found_wifi = false;
    for r in radios {
        let Ok(kind) = r.Kind() else { continue };
        let is_on = r.State().map(|s| s == RadioState::On).unwrap_or(false);
        if kind == RadioKind::Bluetooth {
            found_bt = true;
            snap.has_bluetooth = true;
            snap.bluetooth_on = is_on;
            snap.bluetooth_subtitle = if is_on { "Açık".into() } else { "Kapalı".into() };
        } else if kind == RadioKind::WiFi {
            found_wifi = true;
            snap.has_wifi = true;
            snap.wifi_on = is_on;
            snap.wifi_subtitle = if is_on { "Açık".into() } else { "Kapalı".into() };
        }
    }
    if !found_bt {
        snap.bluetooth_subtitle = "Donanım yok".into();
    }
    if !found_wifi {
        snap.wifi_subtitle = "Ethernet".into();
    }
    snap
}

pub fn toggle_radio_async(kind: RadioKind, target: Arc<Mutex<RadioSnapshot>>) {
    std::thread::spawn(move || {
        let mut toggled = false;
        if let Ok(op) = Radio::GetRadiosAsync() {
            if let Ok(radios) = op.get() {
                for r in radios {
                    if r.Kind().ok() == Some(kind) {
                        let cur_on = r.State().map(|s| s == RadioState::On).unwrap_or(false);
                        let next = if cur_on { RadioState::Off } else { RadioState::On };
                        if let Ok(set_op) = r.SetStateAsync(next) {
                            if set_op.get().ok() == Some(RadioAccessStatus::Allowed) {
                                toggled = true;
                            }
                        }
                        break;
                    }
                }
            }
        }
        if !toggled {
            let uri = if kind == RadioKind::Bluetooth {
                "ms-settings:bluetooth"
            } else {
                "ms-settings:network-wifi"
            };
            crate::win32::shell_execute(uri, "", "");
        }
        let snap = query_radios_blocking();
        if let Ok(mut g) = target.lock() {
            *g = snap;
        }
    });
}

pub fn is_windows_dark_mode() -> bool {
    unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let val_name = to_wide("AppsUseLightTheme");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), 0, KEY_QUERY_VALUE, &mut hkey).is_ok() {
            let mut val: u32 = 0;
            let mut size = size_of::<u32>() as u32;
            let ok = RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                None,
                Some(&mut val as *mut _ as *mut u8),
                Some(&mut size),
            )
            .is_ok();
            let _ = RegCloseKey(hkey);
            if ok {
                return val == 0;
            }
        }
    }
    true
}

pub fn toggle_windows_dark_mode() -> bool {
    let next_light: u32 = if is_windows_dark_mode() { 1 } else { 0 };
    unsafe {
        let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), 0, KEY_SET_VALUE, &mut hkey).is_ok() {
            let bytes = next_light.to_le_bytes();
            let k1 = to_wide("AppsUseLightTheme");
            let k2 = to_wide("SystemUsesLightTheme");
            let _ = RegSetValueExW(hkey, PCWSTR(k1.as_ptr()), 0, REG_DWORD, Some(&bytes));
            let _ = RegSetValueExW(hkey, PCWSTR(k2.as_ptr()), 0, REG_DWORD, Some(&bytes));
            let _ = RegCloseKey(hkey);
        }
    }
    next_light == 0
}

pub fn set_keep_awake(enable: bool) {
    unsafe {
        if enable {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

pub fn lock_workstation() {
    unsafe {
        let _ = LockWorkStation();
    }
}
