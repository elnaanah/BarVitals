use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, KEY_SET_VALUE,
    REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::CreateEventW;

const APP_SUBKEY: &str = "Software\\BarVitals";
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const THEME_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

#[derive(Clone)]
pub struct AppConfig {
    pub show_temp: bool,
    pub show_disk: bool,
    pub compact: bool,
    pub glass_pill: bool,
    pub auto_start: bool,
    pub light_theme: bool,
    pub arabic_ui: bool,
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
            show_disk: read_reg_dword(APP_SUBKEY, "ShowDisk", 1) != 0,
            compact: read_reg_dword(APP_SUBKEY, "Compact", 0) != 0,
            glass_pill: read_reg_dword(APP_SUBKEY, "GlassPill", 0) != 0,
            auto_start: is_auto_start_enabled(),
            light_theme: read_light_theme(),
            arabic_ui,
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

pub fn write_app_bool(name: &str, value: bool) {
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
            let v: u32 = if value { 1 } else { 0 };
            let bytes = v.to_le_bytes();
            let _ = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_DWORD, Some(&bytes));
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
