use crate::config::{from_wide, pwstr_to_string, to_wide};
use crate::services::window_tracker::TaskbarItem;
use crate::win32::icons::{self, IconBitmap};
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::StructuredStorage::{
    IStorage, StgOpenStorageEx, STGFMT_STORAGE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistStream, IStream,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM, STGM_READ, STGM_SHARE_DENY_WRITE,
    STGM_SHARE_EXCLUSIVE, STREAM_SEEK_CUR,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyStore, SHGetPropertyStoreForWindow, PROPERTYKEY,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, IShellItem2, IShellLinkW, SHCreateItemFromIDList, SHCreateItemFromParsingName,
    SHCreateMemStream, SHLoadIndirectString, ShellExecuteExW, ShellExecuteW, ShellLink,
    SEE_MASK_IDLIST, SHELLEXECUTEINFOW, SIGDN_NORMALDISPLAY, SLGP_RAWPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, SW_SHOWNORMAL};

const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9),
    pid: 2,
};

const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};

const PKEY_IS_DESTLIST_SEPARATOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 6,
};

/// Exact CLSID_ShellLink bytes in little-endian wire layout.
const CLSID_SHELL_LINK_BYTES: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

#[derive(Debug, Clone)]
pub struct JumpListEntry {
    pub title: String,
    pub target_path: String,
    pub arguments: String,
    pub working_dir: String,
    pub pidl_bytes: Vec<u8>,
    pub icon: Option<Arc<IconBitmap>>,
    pub is_separator: bool,
}

#[derive(Debug, Clone)]
pub struct JumpListSection {
    pub title: String,
    pub items: Vec<JumpListEntry>,
}

/// Computes Windows Shell's exact 64-bit Jump List AppID hash (CRC-64/Jones reflected `0x92C64265D32139A4`)
/// over uppercase UTF-16LE bytes of the AppUserModelID.
pub fn windows_appid_hash(app_id: &str) -> String {
    const POLY: u64 = 0x92C6_4265_D321_39A4;
    let upper = app_id.to_uppercase();
    let mut h: u64 = 0xFFFF_FFFF_FFFF_FFFF;
    for u in upper.encode_utf16() {
        for b in u.to_le_bytes() {
            let mut c = (h ^ b as u64) & 0xFF;
            for _ in 0..8 {
                if (c & 1) != 0 {
                    c = (c >> 1) ^ POLY;
                } else {
                    c >>= 1;
                }
            }
            h = (h >> 8) ^ c;
        }
    }
    format!("{:016x}", h)
}

/// Loads the native Windows Jump List sections (Tasks, Pinned, Recent, Custom Categories)
/// directly from Windows' own `CustomDestinations` and `AutomaticDestinations` files for ANY app.
pub fn load_jumplist_for_item(item: &TaskbarItem, is_tr: bool) -> Vec<JumpListSection> {
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    if appdata.is_empty() {
        return Vec::new();
    }
    let recent_dir = PathBuf::from(&appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Recent");
    let custom_dir = recent_dir.join("CustomDestinations");
    let auto_dir = recent_dir.join("AutomaticDestinations");

    let candidate_ids = collect_candidate_app_ids(item);
    let mut custom_path: Option<PathBuf> = None;
    let mut auto_path: Option<PathBuf> = None;
    let mut seen_hashes = HashSet::new();

    for id in &candidate_ids {
        let hash = windows_appid_hash(id);
        if !seen_hashes.insert(hash.clone()) {
            continue;
        }
        if custom_path.is_none() {
            let cp = custom_dir.join(format!("{}.customDestinations-ms", hash));
            if cp.exists() {
                custom_path = Some(cp);
            }
        }
        if auto_path.is_none() {
            let ap = auto_dir.join(format!("{}.automaticDestinations-ms", hash));
            if ap.exists() {
                auto_path = Some(ap);
            }
        }
        if custom_path.is_some() && auto_path.is_some() {
            break;
        }
    }

    let mut sections: Vec<JumpListSection> = Vec::new();
    let mut want_auto_recent = false;
    let mut auto_label = if is_tr {
        "Son Kullanılanlar".to_string()
    } else {
        "Recent".to_string()
    };

    if let Some(cp) = custom_path {
        let (parsed_sections, known_kind) = parse_custom_destinations(&cp, is_tr);
        sections.extend(parsed_sections);
        if let Some(k) = known_kind {
            want_auto_recent = true;
            if k == 1 {
                auto_label = if is_tr {
                    "Sık Kullanılanlar".to_string()
                } else {
                    "Frequent".to_string()
                };
            }
        }
    }

    // Load AutomaticDestinations if app requested Frequent/Recent, OR if it has no CustomDestinations
    // (e.g. File Explorer Quick Access, Premiere Pro recent projects, Antigravity/VS Code recent folders)
    if let Some(ap) = auto_path {
        if want_auto_recent || sections.is_empty() {
            let (pinned, recent) = parse_automatic_destinations(&ap, 5, 5);
            if !pinned.is_empty() {
                sections.insert(
                    0,
                    JumpListSection {
                        title: if is_tr {
                            "Sabitlenmiş".to_string()
                        } else {
                            "Pinned".to_string()
                        },
                        items: pinned,
                    },
                );
            }
            if !recent.is_empty() {
                // Insert Recent/Frequent BEFORE Tasks so Tasks sit cleanly right above system actions
                let insert_pos = sections
                    .iter()
                    .position(|s| s.title == "Tasks" || s.title == "Görevler")
                    .unwrap_or(sections.len());
                sections.insert(
                    insert_pos,
                    JumpListSection {
                        title: auto_label,
                        items: recent,
                    },
                );
            }
        }
    }

    // Keep context menu compact & readable (cap total entries cleanly at 10)
    let mut budget = 10usize;
    let mut trimmed = Vec::new();
    for mut sec in sections {
        if budget == 0 {
            break;
        }
        if sec.items.len() > budget {
            sec.items.truncate(budget);
        }
        // Strip leading/trailing separators
        while sec.items.first().map(|e| e.is_separator).unwrap_or(false) {
            sec.items.remove(0);
        }
        while sec.items.last().map(|e| e.is_separator).unwrap_or(false) {
            sec.items.pop();
        }
        if !sec.items.is_empty() {
            budget = budget.saturating_sub(sec.items.len());
            trimmed.push(sec);
        }
    }
    trimmed
}

/// Launches a native Windows Jump List entry (either via executable + args or Shell PIDL).
pub fn launch_jumplist_entry(
    target_path: &str,
    arguments: &str,
    working_dir: &str,
    pidl_bytes: &[u8],
) {
    if !target_path.trim().is_empty() {
        unsafe {
            let verb = to_wide("open");
            let file = to_wide(target_path);
            let args = to_wide(arguments);
            let wd = to_wide(working_dir);
            let _ = ShellExecuteW(
                HWND::default(),
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                if arguments.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(args.as_ptr())
                },
                if working_dir.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(wd.as_ptr())
                },
                SW_SHOWNORMAL,
            );
        }
        return;
    }

    if !pidl_bytes.is_empty() {
        unsafe {
            let verb = to_wide("open");
            let mut sei = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_IDLIST,
                hwnd: HWND::default(),
                lpVerb: PCWSTR(verb.as_ptr()),
                lpIDList: pidl_bytes.as_ptr() as *mut c_void,
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let _ = ShellExecuteExW(&mut sei);
        }
    }
}

fn collect_candidate_app_ids(item: &TaskbarItem) -> Vec<String> {
    let mut ids = Vec::new();
    let mut push_unique = |s: String| {
        let t = s.trim().to_string();
        if !t.is_empty() && !ids.iter().any(|x: &String| x.eq_ignore_ascii_case(&t)) {
            ids.push(t);
        }
    };

    // 1. Live window's explicit PKEY_AppUserModel_ID (most accurate for running apps!)
    for w in &item.windows {
        if let Some(aumid) = read_window_aumid(w.hwnd) {
            push_unique(aumid);
        }
        if !w.aumid.is_empty() {
            push_unique(w.aumid.clone());
        }
    }

    // 2. Packaged UWP shell:AppsFolder\<AUMID>
    if let Some(rest) = item
        .executable_path
        .strip_prefix("shell:AppsFolder\\")
        .or_else(|| item.executable_path.strip_prefix("shell:appsfolder\\"))
    {
        push_unique(rest.to_string());
    }

    // 3. Matching pinned shortcut in User Pinned\TaskBar\*.lnk (carries AUMID even when app is NOT running!)
    if let Some(aumid) = find_pinned_shortcut_aumid(item) {
        push_unique(aumid);
    }

    // 4. Built-in Windows File Explorer AppID
    let exe_low = item.executable_path.to_ascii_lowercase();
    if exe_low.ends_with("\\explorer.exe") || item.key == "explorer" {
        push_unique("Microsoft.Windows.Explorer".to_string());
    }

    // 5. Windows KnownFolder-substituted executable path (standard auto-AppID for all Win32 apps)
    if !item.executable_path.is_empty() && !exe_low.starts_with("shell:") {
        if let Some(kf_path) = substitute_known_folder_prefix(&item.executable_path) {
            push_unique(kf_path);
        }
        push_unique(item.executable_path.clone());
    }
    for w in &item.windows {
        if !w.executable_path.is_empty() {
            if let Some(kf_path) = substitute_known_folder_prefix(&w.executable_path) {
                push_unique(kf_path);
            }
            push_unique(w.executable_path.clone());
        }
    }

    ids
}

fn read_window_aumid(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() {
        return None;
    }
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        read_prop_string(&store, &PKEY_APPUSERMODEL_ID)
    }
}

fn find_pinned_shortcut_aumid(item: &TaskbarItem) -> Option<String> {
    let dir = crate::config::windows_pinned_folder();
    let entries = fs::read_dir(&dir).ok()?;
    let target_key = crate::config::canonical_pin_key(
        &item.executable_path,
        &item.arguments,
        &item.app_name,
    );
    let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let explorer_exe = PathBuf::from(&win_dir)
        .join("explorer.exe")
        .to_string_lossy()
        .to_string();

    for e in entries.flatten() {
        let p = e.path();
        if !p
            .extension()
            .and_then(|x| x.to_str())
            .map(|x| x.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            continue;
        }
        if let Some(resolved) = crate::config::resolve_dropped_path(&p) {
            let rk = crate::config::canonical_pin_key(
                &resolved.executable_path,
                &resolved.arguments,
                &resolved.name,
            );
            let is_exp = target_key == "explorer"
                && resolved.executable_path.eq_ignore_ascii_case(&explorer_exe);
            if rk == target_key || is_exp {
                if let Some(aumid) = read_file_aumid(&p) {
                    return Some(aumid);
                }
            }
        }
    }
    None
}

fn read_file_aumid(path: &Path) -> Option<String> {
    unsafe {
        let wide = to_wide(&path.to_string_lossy());
        let item: IShellItem2 =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let s = item.GetString(&PKEY_APPUSERMODEL_ID).ok()?;
        let text = pwstr_to_string(s);
        CoTaskMemFree(Some(s.0 as *const _));
        if text.trim().is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

fn substitute_known_folder_prefix(path: &str) -> Option<String> {
    let p_low = path.to_ascii_lowercase();
    let mut pairs: Vec<(String, &'static str)> = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        pairs.push((pf, "{6D809377-6AF0-444B-8957-A3773F02200E}"));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        pairs.push((pf86, "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"));
    }
    if let Ok(win) = std::env::var("WINDIR") {
        pairs.push((
            format!("{}\\System32", win),
            "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}",
        ));
        pairs.push((
            format!("{}\\SysWOW64", win),
            "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}",
        ));
        pairs.push((win, "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"));
    }
    // Longest prefix first so ProgramFiles(x86) beats ProgramFiles and System32 beats Windows
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    for (prefix, guid) in pairs {
        let pref_low = prefix.to_ascii_lowercase();
        if p_low.starts_with(&pref_low) {
            let rest = &path[prefix.len()..];
            if rest.starts_with('\\') {
                return Some(format!("{}{}", guid, rest));
            }
        }
    }
    None
}

fn parse_custom_destinations(path: &Path, is_tr: bool) -> (Vec<JumpListSection>, Option<u32>) {
    let Ok(bytes) = fs::read(path) else {
        return (Vec::new(), None);
    };
    if bytes.len() < 16 {
        return (Vec::new(), None);
    }

    let mut pos = 0usize;
    let _version = read_u32(&bytes, &mut pos).unwrap_or(0);
    let cat_count = read_u32(&bytes, &mut pos).unwrap_or(0).min(16);
    let _reserved = read_u32(&bytes, &mut pos).unwrap_or(0);

    let mut sections = Vec::new();
    let mut known_kind: Option<u32> = None;

    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        for _ in 0..cat_count {
            if pos + 4 > bytes.len() {
                break;
            }
            let cat_type = match read_u32(&bytes, &mut pos) {
                Some(v) => v,
                None => break,
            };

            match cat_type {
                0 => {
                    // Custom Category: u16 char count + UTF-16LE title + u32 item_count + ShellLinks
                    let Some(title_chars) = read_u16(&bytes, &mut pos) else {
                        break;
                    };
                    let title_byte_len = title_chars as usize * 2;
                    if pos + title_byte_len > bytes.len() {
                        break;
                    }
                    let raw_title = utf16le_to_string(&bytes[pos..pos + title_byte_len]);
                    pos += title_byte_len;
                    let title = resolve_indirect_string(&raw_title);

                    let Some(item_count) = read_u32(&bytes, &mut pos) else {
                        break;
                    };
                    let mut items = Vec::new();
                    for _ in 0..item_count.min(24) {
                        match load_serialized_shell_link(&bytes, &mut pos) {
                            Some(entry) => items.push(entry),
                            None => break,
                        }
                    }
                    if !items.is_empty() {
                        sections.push(JumpListSection { title, items });
                    }
                }
                1 => {
                    // Known Category (1 = Frequent, 2 = Recent)
                    if let Some(k) = read_u32(&bytes, &mut pos) {
                        known_kind = Some(k);
                    }
                }
                2 => {
                    // Tasks Category: u32 item_count + ShellLinks
                    let Some(item_count) = read_u32(&bytes, &mut pos) else {
                        break;
                    };
                    let mut items = Vec::new();
                    for _ in 0..item_count.min(24) {
                        match load_serialized_shell_link(&bytes, &mut pos) {
                            Some(entry) => items.push(entry),
                            None => break,
                        }
                    }
                    if !items.is_empty() {
                        sections.push(JumpListSection {
                            title: if is_tr {
                                "Görevler".to_string()
                            } else {
                                "Tasks".to_string()
                            },
                            items,
                        });
                    }
                }
                _ => break,
            }

            // Consume category footer marker (0xBABAF001) if present
            if pos + 4 <= bytes.len() {
                let marker = u32::from_le_bytes([
                    bytes[pos],
                    bytes[pos + 1],
                    bytes[pos + 2],
                    bytes[pos + 3],
                ]);
                if marker == 0xBABA_F001 {
                    pos += 4;
                }
            }
        }

        if hr_init.is_ok() {
            CoUninitialize();
        }
    }

    (sections, known_kind)
}

unsafe fn load_serialized_shell_link(bytes: &[u8], pos: &mut usize) -> Option<JumpListEntry> {
    if *pos + 16 > bytes.len() {
        return None;
    }
    if bytes[*pos..*pos + 16] != CLSID_SHELL_LINK_BYTES {
        return None;
    }
    *pos += 16;

    let remaining = &bytes[*pos..];
    if remaining.len() < 76 {
        return None;
    }

    let stream: IStream = SHCreateMemStream(Some(remaining))?;
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    let persist: IPersistStream = link.cast().ok()?;
    persist.Load(&stream).ok()?;

    let mut consumed_u64 = 0u64;
    stream.Seek(0, STREAM_SEEK_CUR, Some(&mut consumed_u64)).ok()?;
    let consumed = consumed_u64 as usize;
    if consumed == 0 || *pos + consumed > bytes.len() {
        return None;
    }
    *pos += consumed;

    extract_shell_link_entry(&link)
}

fn parse_automatic_destinations(
    path: &Path,
    max_pinned: usize,
    max_recent: usize,
) -> (Vec<JumpListEntry>, Vec<JumpListEntry>) {
    let mut pinned = Vec::new();
    let mut recent = Vec::new();

    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wide = to_wide(&path.to_string_lossy());
        let mut stg_ptr: *mut c_void = std::ptr::null_mut();
        let stgm = STGM(STGM_READ.0 | STGM_SHARE_DENY_WRITE.0);
        let hr = StgOpenStorageEx(
            PCWSTR(wide.as_ptr()),
            stgm,
            STGFMT_STORAGE,
            0,
            None,
            None,
            &IStorage::IID,
            &mut stg_ptr,
        );

        if hr.is_ok() && !stg_ptr.is_null() {
            let storage = IStorage::from_raw(stg_ptr);
            if let Some(dest_bytes) = read_storage_stream(&storage, "DestList") {
                let (pinned_ids, recent_ids) = parse_dest_list(&dest_bytes);

                for id in pinned_ids.into_iter().take(max_pinned) {
                    if let Some(entry) = load_storage_shell_link(&storage, id) {
                        if !entry.is_separator {
                            pinned.push(entry);
                        }
                    }
                }
                for id in recent_ids.into_iter().take(max_recent) {
                    if let Some(entry) = load_storage_shell_link(&storage, id) {
                        if !entry.is_separator {
                            recent.push(entry);
                        }
                    }
                }
            }
        }

        if hr_init.is_ok() {
            CoUninitialize();
        }
    }

    (pinned, recent)
}

unsafe fn read_storage_stream(storage: &IStorage, name: &str) -> Option<Vec<u8>> {
    let wname = to_wide(name);
    let stream = storage
        .OpenStream(
            PCWSTR(wname.as_ptr()),
            None,
            STGM(STGM_READ.0 | STGM_SHARE_EXCLUSIVE.0),
            0,
        )
        .ok()?;
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let mut read_n: u32 = 0;
        let hr = stream.Read(
            chunk.as_mut_ptr() as *mut c_void,
            chunk.len() as u32,
            Some(&mut read_n),
        );
        if hr.is_err() || read_n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read_n as usize]);
        if out.len() > 2 * 1024 * 1024 {
            break;
        }
    }
    Some(out)
}

unsafe fn load_storage_shell_link(storage: &IStorage, entry_id: u64) -> Option<JumpListEntry> {
    let stream_name = format!("{:x}", entry_id);
    let wname = to_wide(&stream_name);
    let stream = storage
        .OpenStream(
            PCWSTR(wname.as_ptr()),
            None,
            STGM(STGM_READ.0 | STGM_SHARE_EXCLUSIVE.0),
            0,
        )
        .ok()?;
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    let persist: IPersistStream = link.cast().ok()?;
    persist.Load(&stream).ok()?;
    extract_shell_link_entry(&link)
}

/// Parses Windows 7/8 (v1) and Windows 10/11 (v3/v4) `DestList` stream into `(pinned_ids, recent_ids)`.
fn parse_dest_list(bytes: &[u8]) -> (Vec<u64>, Vec<u64>) {
    if bytes.len() < 32 {
        return (Vec::new(), Vec::new());
    }
    let version = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let total_entries = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]).min(200);
    let fixed_entry_size: usize = if version >= 3 { 128 } else { 112 };

    let mut pos = 32usize;
    let mut pinned: Vec<(i32, u64)> = Vec::new();
    let mut recent: Vec<(u64, u64)> = Vec::new();

    for _ in 0..total_entries {
        if pos + fixed_entry_size + 2 > bytes.len() {
            break;
        }
        let e = &bytes[pos..pos + fixed_entry_size];
        let entry_id = u64::from_le_bytes([e[88], e[89], e[90], e[91], e[92], e[93], e[94], e[95]]);
        let timestamp = u64::from_le_bytes([
            e[100], e[101], e[102], e[103], e[104], e[105], e[106], e[107],
        ]);
        let pin_pos = i32::from_le_bytes([e[108], e[109], e[110], e[111]]);
        pos += fixed_entry_size;

        // Followed by u16 path_chars + UTF-16LE string (+ 4-byte trailing field in v3/v4)
        let path_chars = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        let path_bytes = path_chars * 2;
        if pos + path_bytes > bytes.len() {
            break;
        }
        pos += path_bytes;
        if version >= 3 {
            if pos + 4 > bytes.len() {
                break;
            }
            pos += 4;
        }

        if entry_id != 0 {
            if pin_pos >= 0 {
                pinned.push((pin_pos, entry_id));
            } else {
                recent.push((timestamp, entry_id));
            }
        }
    }

    pinned.sort_by_key(|(p, _)| *p);
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    (
        pinned.into_iter().map(|(_, id)| id).collect(),
        recent.into_iter().map(|(_, id)| id).collect(),
    )
}

unsafe fn extract_shell_link_entry(link: &IShellLinkW) -> Option<JumpListEntry> {
    let store_opt: Option<IPropertyStore> = link.cast().ok();
    if let Some(ref store) = store_opt {
        if let Ok(pv) = store.GetValue(&PKEY_IS_DESTLIST_SEPARATOR) {
            if bool::try_from(&pv).unwrap_or(false) {
                return Some(JumpListEntry {
                    title: String::new(),
                    target_path: String::new(),
                    arguments: String::new(),
                    working_dir: String::new(),
                    pidl_bytes: Vec::new(),
                    icon: None,
                    is_separator: true,
                });
            }
        }
    }

    let mut path_buf = [0u16; 1024];
    let mut fd = WIN32_FIND_DATAW::default();
    let _ = link.GetPath(&mut path_buf, &mut fd, SLGP_RAWPATH.0 as u32);
    let target_path = expand_env(&from_wide(&path_buf));

    let mut args_buf = [0u16; 1024];
    let _ = link.GetArguments(&mut args_buf);
    let arguments = from_wide(&args_buf);

    let mut wd_buf = [0u16; 1024];
    let _ = link.GetWorkingDirectory(&mut wd_buf);
    let working_dir = expand_env(&from_wide(&wd_buf));

    let mut icon_buf = [0u16; 1024];
    let mut icon_idx: i32 = 0;
    let _ = link.GetIconLocation(&mut icon_buf, &mut icon_idx);
    let icon_path = expand_env(&from_wide(&icon_buf));

    // Copy raw PIDL if present (essential for Explorer Quick Access / virtual shell folders!)
    let mut pidl_bytes = Vec::new();
    let mut pidl_display = String::new();
    if let Ok(pidl) = link.GetIDList() {
        if !pidl.is_null() {
            let sz = pidl_byte_len(pidl);
            if sz >= 2 && sz < 65536 {
                pidl_bytes = std::slice::from_raw_parts(pidl as *const u8, sz).to_vec();
            }
            if let Ok(sh_item) = SHCreateItemFromIDList::<IShellItem2>(pidl) {
                if let Ok(p) = sh_item.GetDisplayName(SIGDN_NORMALDISPLAY) {
                    pidl_display = pwstr_to_string(p);
                    CoTaskMemFree(Some(p.0 as *const _));
                }
            }
            CoTaskMemFree(Some(pidl as *const _));
        }
    }

    // Resolve exact localized display title: PKEY_Title -> Description -> PIDL display -> target filename
    let mut title = store_opt
        .as_ref()
        .and_then(|s| read_prop_string(s, &PKEY_TITLE))
        .map(|raw| resolve_indirect_string(&raw))
        .unwrap_or_default();

    if title.trim().is_empty() {
        let mut desc_buf = [0u16; 512];
        let _ = link.GetDescription(&mut desc_buf);
        let desc = resolve_indirect_string(&from_wide(&desc_buf));
        if !desc.trim().is_empty() {
            title = desc;
        }
    }
    if title.trim().is_empty() && !pidl_display.trim().is_empty() {
        title = pidl_display;
    }
    if title.trim().is_empty() && !target_path.trim().is_empty() {
        title = Path::new(&target_path)
            .file_stem()
            .or_else(|| Path::new(&target_path).file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
    }

    if title.trim().is_empty() || (target_path.trim().is_empty() && pidl_bytes.is_empty()) {
        return None;
    }

    // Extract native Jump List icon (e.g. Chrome's real Incognito icon, Steam game icons, folder icons!)
    let icon = extract_indexed_icon(&icon_path, icon_idx)
        .or_else(|| {
            if !target_path.is_empty() {
                icons::get_icon_for_file(&target_path)
            } else {
                None
            }
        });

    Some(JumpListEntry {
        title: title.trim().to_string(),
        target_path,
        arguments,
        working_dir,
        pidl_bytes,
        icon,
        is_separator: false,
    })
}

unsafe fn extract_indexed_icon(icon_path: &str, icon_index: i32) -> Option<Arc<IconBitmap>> {
    if icon_path.trim().is_empty() {
        return None;
    }
    if icon_index == 0 {
        return icons::get_icon_for_file(icon_path);
    }
    let wide = to_wide(icon_path);
    let mut large = HICON::default();
    let mut small = HICON::default();
    let got = ExtractIconExW(
        PCWSTR(wide.as_ptr()),
        icon_index,
        Some(&mut large),
        Some(&mut small),
        1,
    );
    let mut out = None;
    if got > 0 && !large.is_invalid() {
        out = icons::hicon_to_bitmap(large).map(Arc::new);
    } else if got > 0 && !small.is_invalid() {
        out = icons::hicon_to_bitmap(small).map(Arc::new);
    }
    if !large.is_invalid() {
        let _ = DestroyIcon(large);
    }
    if !small.is_invalid() {
        let _ = DestroyIcon(small);
    }
    out
}

unsafe fn read_prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let pv = store.GetValue(key).ok()?;
    let text = pv.to_string();
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn resolve_indirect_string(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.starts_with('@') {
        return trimmed.to_string();
    }
    unsafe {
        let src = to_wide(trimmed);
        let mut out = [0u16; 512];
        if SHLoadIndirectString(PCWSTR(src.as_ptr()), &mut out, None).is_ok() {
            let resolved = from_wide(&out);
            if !resolved.trim().is_empty() {
                return resolved;
            }
        }
    }
    trimmed.to_string()
}

fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    unsafe {
        let wide = to_wide(s);
        let mut buf = [0u16; 1024];
        let n = ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), Some(&mut buf));
        if n > 0 && (n as usize) <= buf.len() {
            from_wide(&buf)
        } else {
            s.to_string()
        }
    }
}

unsafe fn pidl_byte_len(pidl: *const ITEMIDLIST) -> usize {
    let mut p = pidl as *const u8;
    let mut total = 0usize;
    loop {
        let cb = u16::from_le_bytes([*p, *p.add(1)]) as usize;
        if cb == 0 {
            total += 2;
            break;
        }
        if total + cb > 65530 {
            return 0;
        }
        total += cb;
        p = p.add(cb);
    }
    total
}

fn read_u32(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos + 4 > bytes.len() {
        return None;
    }
    let v = u32::from_le_bytes([
        bytes[*pos],
        bytes[*pos + 1],
        bytes[*pos + 2],
        bytes[*pos + 3],
    ]);
    *pos += 4;
    Some(v)
}

fn read_u16(bytes: &[u8], pos: &mut usize) -> Option<u16> {
    if *pos + 2 > bytes.len() {
        return None;
    }
    let v = u16::from_le_bytes([bytes[*pos], bytes[*pos + 1]]);
    *pos += 2;
    Some(v)
}

fn utf16le_to_string(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}
