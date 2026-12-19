use crate::config::to_wide;
use crate::win32;
use crate::win32::icons::{self, IconBitmap};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Mutex};
use windows::core::{Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateExpired,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows_core::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

#[derive(Debug, Clone)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_input: bool,
}

#[derive(Debug, Clone)]
pub struct AppAudioSession {
    pub key: String,
    pub pid: u32,
    pub is_system_sounds: bool,
    pub name: String,
    pub volume_percent: i32,
    pub is_muted: bool,
    pub icon: Option<Arc<IconBitmap>>,
}

const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_mix_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> HRESULT,
    get_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut c_void) -> HRESULT,
    reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
    set_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void, *mut c_void) -> HRESULT,
    get_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64, *mut i64) -> HRESULT,
    set_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut i64) -> HRESULT,
    get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
    set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
    get_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const PROPERTYKEY, *mut PROPVARIANT) -> HRESULT,
    set_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const PROPERTYKEY, *const PROPVARIANT) -> HRESULT,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
}

#[repr(C)]
struct IPolicyConfigRaw {
    vtbl: *const IPolicyConfigVtbl,
}

static AUDIO_LOCK: Mutex<()> = Mutex::new(());

fn ensure_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn get_endpoint_volume() -> Option<IAudioEndpointVolume> {
    ensure_com();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device: IMMDevice = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?;
        device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

        // 1. Reuse cached COM endpoint on background audio thread (zero CoCreateInstance churn!)
        static CACHED_EP: Mutex<Option<SendEndpoint>> = Mutex::new(None);
        struct SendEndpoint(IAudioEndpointVolume);
        unsafe impl Send for SendEndpoint {}

        fn get_cached_endpoint() -> Option<IAudioEndpointVolume> {
            if let Ok(mut guard) = CACHED_EP.lock() {
                if let Some(ref s) = *guard {
                    return Some(s.0.clone());
                }
                if let Some(fresh) = get_endpoint_volume() {
                    *guard = Some(SendEndpoint(fresh.clone()));
                    return Some(fresh);
                }
            }
            None
        }

        fn invalidate_cached_endpoint() {
            if let Ok(mut guard) = CACHED_EP.lock() {
                *guard = None;
            }
        }

        pub fn get_master_volume() -> (i32, bool) {
            let _g = AUDIO_LOCK.lock().ok();
            for _ in 0..2 {
                if let Some(ep) = get_cached_endpoint() {
                    unsafe {
                        if let (Ok(scalar), Ok(muted)) = (ep.GetMasterVolumeLevelScalar(), ep.GetMute()) {
                            return ((scalar.clamp(0.0, 1.0) * 100.0).round() as i32, muted.as_bool());
                        }
                    }
                    invalidate_cached_endpoint();
                }
            }
            (50, false)
        }

        pub fn set_master_volume(percent: i32) {
            let _g = AUDIO_LOCK.lock().ok();
            if let Some(ep) = get_cached_endpoint() {
                unsafe {
                    let clamped = (percent.clamp(0, 100) as f32) / 100.0;
                    if ep.SetMasterVolumeLevelScalar(clamped, std::ptr::null()).is_err() {
                        invalidate_cached_endpoint();
                    } else if percent > 0 {
                        let _ = ep.SetMute(false, std::ptr::null());
                    }
                }
            }
        }

        pub fn toggle_mute() {
            let _g = AUDIO_LOCK.lock().ok();
            if let Some(ep) = get_cached_endpoint() {
                unsafe {
                    let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    if ep.SetMute(!muted, std::ptr::null()).is_err() {
                        invalidate_cached_endpoint();
                    }
                }
            }
        }

pub fn get_audio_devices(input_devices: bool) -> Vec<AudioDeviceInfo> {
    let _g = AUDIO_LOCK.lock().ok();
    ensure_com();
    let mut out = Vec::new();
    let flow = if input_devices { eCapture } else { eRender };
    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return out;
        };

        let default_id = enumerator
            .GetDefaultAudioEndpoint(flow, eMultimedia)
            .ok()
            .and_then(|d| read_device_id(&d))
            .unwrap_or_default();

        let Ok(coll) = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else {
            return out;
        };
        let count = coll.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(dev) = coll.Item(i) else { continue };
            let id = read_device_id(&dev).unwrap_or_default();
            if id.is_empty() {
                continue;
            }
            let mut name = read_friendly_name(&dev);
            if name.trim().is_empty() {
                name = if input_devices {
                    format!("Mikrofon {}", i + 1)
                } else {
                    format!("Ses Aygıtı {}", i + 1)
                };
            }
            let is_default = !default_id.is_empty() && id.eq_ignore_ascii_case(&default_id);
            out.push(AudioDeviceInfo {
                id,
                name,
                is_default,
                is_input: input_devices,
            });
        }
    }
    out
}

pub fn set_default_audio_device(device_id: &str) -> bool {
    if device_id.trim().is_empty() {
        return false;
    }
    let _g = AUDIO_LOCK.lock().ok();
    ensure_com();
    unsafe {
        let mut raw_ptr: *mut c_void = std::ptr::null_mut();
        // Direct raw CoCreateInstance via ole32 to query undocumented IPolicyConfig
        #[link(name = "ole32")]
        extern "system" {
            fn CoCreateInstance(
                rclsid: *const GUID,
                punk_outer: *mut c_void,
                dw_cls_context: u32,
                riid: *const GUID,
                ppv: *mut *mut c_void,
            ) -> HRESULT;
        }
        let res = CoCreateInstance(
            &CLSID_POLICY_CONFIG_CLIENT,
            std::ptr::null_mut(),
            CLSCTX_ALL.0,
            &IID_IPOLICY_CONFIG,
            &mut raw_ptr,
        );
        if res.is_err() || raw_ptr.is_null() {
            return false;
        }
        let policy = raw_ptr as *mut IPolicyConfigRaw;
        let vtbl = (*policy).vtbl;
        let wide_id = to_wide(device_id);
        let _ = ((*vtbl).set_default_endpoint)(raw_ptr, PCWSTR(wide_id.as_ptr()), eConsole.0);
        let _ = ((*vtbl).set_default_endpoint)(raw_ptr, PCWSTR(wide_id.as_ptr()), eMultimedia.0);
        let _ = ((*vtbl).set_default_endpoint)(raw_ptr, PCWSTR(wide_id.as_ptr()), eCommunications.0);
        ((*vtbl).release)(raw_ptr);
        invalidate_cached_endpoint();
        true
    }
}

unsafe fn read_device_id(dev: &IMMDevice) -> Option<String> {
    let pwstr = dev.GetId().ok()?;
    let s = pwstr.to_string().ok();
    CoTaskMemFree(Some(pwstr.0 as *const c_void));
    s
}

unsafe fn read_friendly_name(dev: &IMMDevice) -> String {
    let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
        return String::new();
    };
    let Ok(mut pv) = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) else {
        return String::new();
    };
    let s = pv.to_string();
    let _ = PropVariantClear(&mut pv);
    s
}

fn friendly_app_name(exe_path: &str, raw_display: &str) -> String {
    let clean_raw = raw_display.trim();
    if !clean_raw.is_empty() && !clean_raw.starts_with('@') {
        return clean_raw.to_string();
    }
    let stem = Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Uygulama");
    let lower = stem.to_lowercase();
    match lower.as_str() {
        "spotify" => "Spotify".to_string(),
        "discord" | "discordptb" | "discordcanary" => "Discord".to_string(),
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "brave" => "Brave".to_string(),
        "opera" => "Opera".to_string(),
        "steam" | "steamwebhelper" => "Steam".to_string(),
        "vlc" => "VLC".to_string(),
        "explorer" => "Dosya Gezgini".to_string(),
        _ => {
            let mut chars = stem.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Uygulama".to_string(),
            }
        }
    }
}

/// Enumerates all active per-application audio sessions on the default playback device (Windows Volume Mixer).
pub fn get_app_audio_sessions() -> Vec<AppAudioSession> {
    let _g = AUDIO_LOCK.lock().ok();
    ensure_com();
    let mut out: Vec<AppAudioSession> = Vec::new();
    let mut seen_idx: HashMap<String, usize> = HashMap::new();
    let own_pid = std::process::id();

    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return out;
        };
        let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return out;
        };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return out;
        };
        let Ok(sess_enum) = mgr.GetSessionEnumerator() else {
            return out;
        };
        let count = sess_enum.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = sess_enum.GetSession(i) else { continue };
            if let Ok(st) = ctrl.GetState() {
                if st == AudioSessionStateExpired {
                    continue;
                }
            }
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue };
            let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else { continue };

            let is_sys = ctrl2.IsSystemSoundsSession() == S_OK;
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if !is_sys && (pid == 0 || pid == own_pid) {
                continue;
            }

            let raw_disp = ctrl
                .GetDisplayName()
                .ok()
                .and_then(|p| {
                    let s = p.to_string().ok();
                    CoTaskMemFree(Some(p.0 as *const c_void));
                    s
                })
                .unwrap_or_default();

            let (key, name, icon) = if is_sys {
                ("system_sounds".to_string(), "Sistem Sesleri".to_string(), None)
            } else {
                let exe = win32::get_process_exe_path(pid);
                let app_name = friendly_app_name(&exe, &raw_disp);
                let k = if !exe.is_empty() {
                    Path::new(&exe)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&app_name)
                        .to_lowercase()
                } else {
                    format!("pid:{}", pid)
                };
                let ic = if !exe.is_empty() {
                    icons::get_icon_for_file(&exe)
                } else {
                    None
                };
                (k, app_name, ic)
            };

            let scalar = vol.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0);
            let percent = (scalar * 100.0).round() as i32;
            let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);

            if let Some(&existing_i) = seen_idx.get(&key) {
                // Keep highest volume if an app opened multiple audio streams (e.g. Chromium tabs)
                if percent > out[existing_i].volume_percent {
                    out[existing_i].volume_percent = percent;
                    out[existing_i].is_muted = muted;
                }
            } else {
                seen_idx.insert(key.clone(), out.len());
                out.push(AppAudioSession {
                    key,
                    pid,
                    is_system_sounds: is_sys,
                    name,
                    volume_percent: percent,
                    is_muted: muted,
                    icon,
                });
            }
        }
    }

    // Sort: normal apps alphabetically, System Sounds last
    out.sort_by(|a, b| {
        a.is_system_sounds
            .cmp(&b.is_system_sounds)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

fn session_matches_key(ctrl2: &IAudioSessionControl2, target_key: &str, is_sys_target: bool) -> bool {
    unsafe {
        let is_sys = ctrl2.IsSystemSoundsSession() == S_OK;
        if is_sys_target {
            return is_sys;
        }
        if is_sys {
            return false;
        }
        let pid = ctrl2.GetProcessId().unwrap_or(0);
        if pid == 0 {
            return false;
        }
        if target_key == format!("pid:{}", pid) {
            return true;
        }
        let exe = win32::get_process_exe_path(pid);
        if !exe.is_empty() {
            if let Some(fname) = Path::new(&exe).file_name().and_then(|s| s.to_str()) {
                return fname.eq_ignore_ascii_case(target_key);
            }
        }
        false
    }
}

pub fn set_app_session_volume(session_key: &str, is_system_sounds: bool, percent: i32) {
    let _g = AUDIO_LOCK.lock().ok();
    ensure_com();
    let clamped = (percent.clamp(0, 100) as f32) / 100.0;
    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return };
        let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return };
        let Ok(sess_enum) = mgr.GetSessionEnumerator() else { return };
        let count = sess_enum.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = sess_enum.GetSession(i) else { continue };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue };
            if session_matches_key(&ctrl2, session_key, is_system_sounds) {
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    let _ = vol.SetMasterVolume(clamped, std::ptr::null());
                    if percent > 0 {
                        let _ = vol.SetMute(false, std::ptr::null());
                    }
                }
            }
        }
    }
}

pub fn toggle_app_session_mute(session_key: &str, is_system_sounds: bool) {
    let _g = AUDIO_LOCK.lock().ok();
    ensure_com();
    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return };
        let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return };
        let Ok(sess_enum) = mgr.GetSessionEnumerator() else { return };
        let count = sess_enum.GetCount().unwrap_or(0);
        let mut target_mute: Option<bool> = None;
        for i in 0..count {
            let Ok(ctrl) = sess_enum.GetSession(i) else { continue };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue };
            if session_matches_key(&ctrl2, session_key, is_system_sounds) {
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    let next = *target_mute.get_or_insert_with(|| !vol.GetMute().map(|b| b.as_bool()).unwrap_or(false));
                    let _ = vol.SetMute(next, std::ptr::null());
                }
            }
        }
    }
}
