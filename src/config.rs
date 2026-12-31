use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY,
    KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET, REG_OPTION_NON_VOLATILE,
    REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::CreateEventW;

const APP_SUBKEY: &str = "Software\\BarVitals";
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const THEME_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const EXPLORER_ADV_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum BarPosition {
    Auto = 0,
    Left = 1,
    Right = 2,
}

impl BarPosition {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Left,
            2 => Self::Right,
            _ => Self::Auto,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum MonitorMode {
    Primary = 0,
    FollowActive = 1,
    Specific = 2,
}

impl MonitorMode {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::FollowActive,
            2 => Self::Specific,
            _ => Self::Primary,
        }
    }
}

#[derive(Clone)]
pub struct AppConfig {
    pub show_temp: bool,
    pub show_gpu: bool,
    /// Runtime only (not persisted): a discrete GPU was detected, so the GPU option is meaningful.
    pub dgpu_present: bool,
    pub show_disk: bool,
    pub compact: bool,
    pub glass_pill: bool,
    pub auto_start: bool,
    pub light_theme: bool,
    pub arabic_ui: bool,
    pub position: BarPosition,
    pub monitor_mode: MonitorMode,
    pub monitor_device: String,
    pub sys_drive_root: [u16; 4],  // e.g. "C:\\\0"
    pub sys_drive_label: [u16; 3], // e.g. "C:\0"
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

impl AppConfig {
    pub fn load() -> Self {
        let (sys_drive_root, sys_drive_label) = detect_system_drive();
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        let arabic_ui = (lang_id & 0x03FF) == 0x0001; // LANG_ARABIC

        Self {
            show_temp: read_reg_dword(APP_SUBKEY, "ShowTemp", 1) != 0,
            show_gpu: read_reg_dword(APP_SUBKEY, "ShowGpu", 1) != 0,
            dgpu_present: false,
            show_disk: read_reg_dword(APP_SUBKEY, "ShowDisk", 1) != 0,
            compact: read_reg_dword(APP_SUBKEY, "Compact", 0) != 0,
            glass_pill: read_reg_dword(APP_SUBKEY, "GlassPill", 0) != 0,
            auto_start: is_auto_start_enabled(),
            light_theme: read_light_theme(),
            arabic_ui,
            position: BarPosition::from_u32(read_reg_dword(APP_SUBKEY, "Position", 0)),
            monitor_mode: MonitorMode::from_u32(read_reg_dword(APP_SUBKEY, "MonitorMode", 0)),
            monitor_device: read_reg_string(APP_SUBKEY, "MonitorDevice"),
            sys_drive_root,
            sys_drive_label,
        }
    }

    pub fn sys_drive_letter(&self) -> u8 {
        self.sys_drive_root[0] as u8
    }

    pub fn sys_drive_label_str(&self) -> [u8; 2] {
        [self.sys_drive_label[0] as u8, b':']
    }

    pub fn clone_for_menu(&self) -> Self {
        self.clone()
    }
}

fn detect_system_drive() -> ([u16; 4], [u16; 3]) {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) };
    let letter = if len >= 2 && buf[1] == b':' as u16 {
        buf[0].to_ascii_uppercase_u16()
    } else {
        b'C' as u16
    };
    ([letter, b':' as u16, b'\\' as u16, 0], [letter, b':' as u16, 0])
}

trait AsciiUpperU16 {
    fn to_ascii_uppercase_u16(self) -> u16;
}
impl AsciiUpperU16 for u16 {
    fn to_ascii_uppercase_u16(self) -> u16 {
        if self >= b'a' as u16 && self <= b'z' as u16 {
            self - 32
        } else {
            self
        }
    }
}

pub fn read_light_theme() -> bool {
    read_reg_dword(THEME_SUBKEY, "SystemUsesLightTheme", 1) != 0
}

/// Returns true when the user configured the Windows 11 taskbar alignment to Left (`TaskbarAl == 0`).
pub fn read_taskbar_left_aligned() -> bool {
    read_reg_dword(EXPLORER_ADV_SUBKEY, "TaskbarAl", 1) == 0
}

/// Returns true on Windows 11+ (OS build >= 22000), false on Windows 10 (build < 22000).
/// Read once from HKLM and cached so taskbar placement never depends on transient child-window heuristics.
pub fn is_windows_11() -> bool {
    static IS_WIN11: OnceLock<bool> = OnceLock::new();
    *IS_WIN11.get_or_init(|| {
        let sub_w = to_wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let name_w = to_wide("CurrentBuildNumber");
        let mut hkey = HKEY::default();
        unsafe {
            if RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sub_w.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_err()
            {
                return true;
            }
            let mut buf = [0u16; 32];
            let mut data_len: u32 = (buf.len() * 2) as u32;
            let mut reg_type = REG_VALUE_TYPE::default();
            let res = RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut data_len),
            );
            let _ = RegCloseKey(hkey);
            if res.is_ok() && reg_type == REG_SZ && data_len >= 2 {
                let units = (data_len as usize / 2).min(buf.len());
                let end = buf[..units].iter().position(|&c| c == 0).unwrap_or(units);
                let s = String::from_utf16_lossy(&buf[..end]);
                if let Ok(build) = s.trim().parse::<u32>() {
                    return build >= 22000;
                }
            }
            true
        }
    })
}

pub fn read_reg_dword(subkey: &str, name: &str, default_val: u32) -> u32 {
    let sub_w = to_wide(subkey);
    let name_w = to_wide(name);
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return default_val;
        }
        let mut data: u32 = 0;
        let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
        let mut reg_type = REG_VALUE_TYPE::default();
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() && reg_type == REG_DWORD {
            data
        } else {
            default_val
        }
    }
}

pub fn read_reg_string(subkey: &str, name: &str) -> String {
    let sub_w = to_wide(subkey);
    let name_w = to_wide(name);
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let mut data_len: u32 = (buf.len() * 2) as u32;
        let mut reg_type = REG_VALUE_TYPE::default();
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() && reg_type == REG_SZ && data_len >= 2 {
            let units = (data_len as usize / 2).min(buf.len());
            let end = buf[..units].iter().position(|&c| c == 0).unwrap_or(units);
            String::from_utf16_lossy(&buf[..end])
        } else {
            String::new()
        }
    }
}

pub fn write_app_dword(name: &str, value: u32) {
    let sub_w = to_wide(APP_SUBKEY);
    let name_w = to_wide(name);
    let mut hkey = HKEY::default();
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_ok()
        {
            let bytes = value.to_le_bytes();
            let _ = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_DWORD, Some(&bytes));
            let _ = RegCloseKey(hkey);
        }
    }
}

pub fn write_app_bool(name: &str, value: bool) {
    write_app_dword(name, if value { 1 } else { 0 });
}

pub fn write_app_string(name: &str, value: &str) {
    let sub_w = to_wide(APP_SUBKEY);
    let name_w = to_wide(name);
    let val_w = to_wide(value);
    let mut hkey = HKEY::default();
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_ok()
        {
            let bytes =
                std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2);
            let _ = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
        }
    }
}

pub fn is_auto_start_enabled() -> bool {
    let sub_w = to_wide(RUN_SUBKEY);
    let name_w = to_wide("BarVitals");
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut len: u32 = 0;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            None,
            None,
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        ok && len > 0
    }
}

pub fn set_auto_start(enable: bool) {
    let sub_w = to_wide(RUN_SUBKEY);
    let name_w = to_wide("BarVitals");
    let mut hkey = HKEY::default();
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_ok()
        {
            if enable {
                let mut exe = [0u16; 320];
                let len = GetModuleFileNameW(None, &mut exe) as usize;
                if len > 0 && len < exe.len() {
                    let mut quoted = Vec::with_capacity(len + 3);
                    quoted.push(b'"' as u16);
                    quoted.extend_from_slice(&exe[..len]);
                    quoted.push(b'"' as u16);
                    quoted.push(0);
                    let bytes = std::slice::from_raw_parts(
                        quoted.as_ptr() as *const u8,
                        quoted.len() * 2,
                    );
                    let _ =
                        RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_SZ, Some(bytes));
                }
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(name_w.as_ptr()));
            }
            let _ = RegCloseKey(hkey);
        }
    }
}

pub struct ThemeWatcher {
    hkey: HKEY,
    pub event: HANDLE,
}

impl ThemeWatcher {
    pub fn new() -> Option<Self> {
        let sub_w = to_wide(THEME_SUBKEY);
        let mut hkey = HKEY::default();
        unsafe {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                0,
                KEY_NOTIFY,
                &mut hkey,
            )
            .is_err()
            {
                return None;
            }
            let event = match CreateEventW(None, false, false, None) {
                Ok(h) => h,
                Err(_) => {
                    let _ = RegCloseKey(hkey);
                    return None;
                }
            };
            let w = Self { hkey, event };
            w.rearm();
            Some(w)
        }
    }

    pub fn rearm(&self) {
        unsafe {
            let _ = RegNotifyChangeKeyValue(
                self.hkey,
                false,
                REG_NOTIFY_CHANGE_LAST_SET,
                self.event,
                true,
            );
        }
    }
}

impl Drop for ThemeWatcher {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.hkey);
            let _ = CloseHandle(self.event);
        }
    }
}
