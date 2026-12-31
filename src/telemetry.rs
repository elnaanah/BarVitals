use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as FmtWrite;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GetIfEntry2, GetIfTable2, NotifyIpInterfaceChange,
    MIB_IF_ROW2, MIB_IF_TABLE2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::{CreateEventW, GetSystemTimes, SetEvent};

use crate::config::to_wide;

const DRIVE_FIXED: u32 = 3;
const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_IEEE80211: u32 = 71;

const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
struct SystemProcessInformationPrefix {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
}

type FnNtQuerySystemInformation = unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;

#[derive(Clone)]
pub struct DiskInfo {
    pub letter: u8,
    pub free_gb: f64,
    pub total_gb: f64,
}

#[derive(Default)]
pub struct Metrics {
    pub cpu_pct: f64,
    pub ram_pct: f64,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub down_bps: f64,
    pub up_bps: f64,
    pub session_rx: u64,
    pub session_tx: u64,
    pub vpn_active: bool,
    pub disk_free_gb: f64,
    pub disk_total_gb: f64,
    pub disk_used_pct: f64,
    pub other_disks: Vec<DiskInfo>,
    pub top_apps: String,
}

pub struct NetWatcher {
    pub event: HANDLE,
    notify_handle: HANDLE,
}

unsafe extern "system" fn net_change_cb(
    caller_context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _notification_type: MIB_NOTIFICATION_TYPE,
) {
    if !caller_context.is_null() {
        let ev = HANDLE(caller_context as *mut c_void);
        let _ = SetEvent(ev);
    }
}

impl NetWatcher {
    pub fn new() -> Option<Self> {
        unsafe {
            let event = CreateEventW(None, false, false, None).ok()?;
            let mut notify_handle = HANDLE::default();
            let err = NotifyIpInterfaceChange(
                AF_UNSPEC,
                Some(net_change_cb),
                Some(event.0 as *const c_void),
                false,
                &mut notify_handle,
            );
            if err.0 != 0 {
                let _ = CloseHandle(event);
                return None;
            }
            Some(Self {
                event,
                notify_handle,
            })
        }
    }
}

impl Drop for NetWatcher {
    fn drop(&mut self) {
        unsafe {
            let _ = CancelMibChangeNotify2(self.notify_handle);
            let _ = CloseHandle(self.event);
        }
    }
}

pub struct Telemetry {
    qpc_freq: f64,
    last_idle: u64,
    last_total: u64,
    net_indices: Vec<u32>,
    pub net_dirty: bool,
    last_rx: u64,
    last_tx: u64,
    prev_net_time: f64,

    nt_query: Option<FnNtQuerySystemInformation>,
    proc_buf: Vec<u8>,
    last_top_time: f64,

    pub metrics: Metrics,
}

impl Telemetry {
    pub fn new() -> Self {
        let mut freq: i64 = 1;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        let ntdll_w = to_wide("ntdll.dll");
        let nt_query = unsafe {
            GetModuleHandleW(PCWSTR(ntdll_w.as_ptr()))
                .ok()
                .and_then(|h| {
                    GetProcAddress(h, PCSTR(b"NtQuerySystemInformation\0".as_ptr()))
                        .map(|p| std::mem::transmute::<_, FnNtQuerySystemInformation>(p))
                })
        };

        Self {
            qpc_freq: if freq > 0 { freq as f64 } else { 1.0 },
            last_idle: 0,
            last_total: 0,
            net_indices: Vec::with_capacity(4),
            net_dirty: true,
            last_rx: 0,
            last_tx: 0,
            prev_net_time: 0.0,
            nt_query,
            proc_buf: Vec::new(),
            last_top_time: -10.0,
            metrics: Metrics::default(),
        }
    }

    pub fn now_secs(&self) -> f64 {
        let mut c: i64 = 0;
        unsafe {
            let _ = QueryPerformanceCounter(&mut c);
        }
        (c as f64) / self.qpc_freq
    }

    pub fn reset_net_baseline(&mut self) {
        self.prev_net_time = 0.0;
    }

    pub fn refresh_net_interfaces(&mut self) {
        self.net_dirty = false;
        self.net_indices.clear();
        let mut has_vpn = false;

        unsafe {
            let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table_ptr).0 == 0 && !table_ptr.is_null() {
                let count = (*table_ptr).NumEntries as usize;
                let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count);

                for row in rows {
                    if row.OperStatus != IfOperStatusUp {
                        continue;
                    }
                    let alias = utf16_z_to_string(&row.Alias);
                    let desc = utf16_z_to_string(&row.Description);
                    let alias_u = alias.to_ascii_uppercase();
                    let desc_u = desc.to_ascii_uppercase();

                    if alias_u.contains("PROTON")
                        || alias_u.contains("WIREGUARD")
                        || alias_u.contains("TAILSCALE")
                        || desc_u.contains("WIREGUARD")
                        || desc_u.contains("OPENVPN")
                        || desc_u.contains("VPN")
                    {
                        has_vpn = true;
                    }

                    if row.Type != IF_TYPE_ETHERNET_CSMACD && row.Type != IF_TYPE_IEEE80211 {
                        continue;
                    }
                    // Exclude virtual / tunnel / loopback / bluetooth adapters
                    if desc_u.contains("VIRTUAL")
                        || desc_u.contains("HYPER-V")
                        || desc_u.contains("LOOPBACK")
                        || desc_u.contains("BLUETOOTH")
                        || desc_u.contains("VMWARE")
                        || desc_u.contains("VIRTUALBOX")
                        || desc_u.contains("WINTUN")
                        || desc_u.contains("TAP-")
                        || alias_u.contains("VETHERNET")
                        || (row.InterfaceAndOperStatusFlags._bitfield & 1) == 0
                    {
                        continue;
                    }
                    if row.InterfaceIndex > 0 {
                        self.net_indices.push(row.InterfaceIndex);
                    }
                }
                FreeMibTable(table_ptr as *const c_void);
            }
        }

        self.metrics.vpn_active = has_vpn;
        self.prev_net_time = 0.0;
    }

    pub fn sample_core(&mut self) {
        // 1. CPU % via GetSystemTimes
        let mut idle_ft = FILETIME::default();
        let mut kernel_ft = FILETIME::default();
        let mut user_ft = FILETIME::default();
        unsafe {
            if GetSystemTimes(Some(&mut idle_ft), Some(&mut kernel_ft), Some(&mut user_ft)).is_ok()
            {
                let idle = ft_to_u64(idle_ft);
                let total = ft_to_u64(kernel_ft).saturating_add(ft_to_u64(user_ft));
                if self.last_total > 0 && total > self.last_total {
                    let diff_total = (total - self.last_total) as f64;
                    let diff_idle = idle.saturating_sub(self.last_idle) as f64;
                    self.metrics.cpu_pct =
                        (100.0 * (1.0 - diff_idle / diff_total)).clamp(0.0, 100.0);
                }
                self.last_idle = idle;
                self.last_total = total;
            }
        }

        // 2. RAM via GlobalMemoryStatusEx
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            if GlobalMemoryStatusEx(&mut mem).is_ok() && mem.ullTotalPhys > 0 {
                const GB: f64 = 1024.0 * 1024.0 * 1024.0;
                self.metrics.ram_pct = mem.dwMemoryLoad as f64;
                self.metrics.ram_total_gb = (mem.ullTotalPhys as f64) / GB;
                self.metrics.ram_used_gb =
                    (mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys) as f64) / GB;
            }
        }

        // 3. Physical-only Network via zero-allocation GetIfEntry2
        if self.net_dirty {
            self.refresh_net_interfaces();
        }
        let now = self.now_secs();
        let mut rx: u64 = 0;
        let mut tx: u64 = 0;
        let mut failed = false;

        unsafe {
            for &idx in &self.net_indices {
                let mut row: MIB_IF_ROW2 = std::mem::zeroed();
                row.InterfaceIndex = idx;
                if GetIfEntry2(&mut row).0 == 0 {
                    rx = rx.saturating_add(row.InOctets);
                    tx = tx.saturating_add(row.OutOctets);
                } else {
                    failed = true;
                }
            }
        }
        if failed {
            self.net_dirty = true;
        }

        if self.prev_net_time > 0.0
            && now > self.prev_net_time
            && rx >= self.last_rx
            && tx >= self.last_tx
        {
            let dt = now - self.prev_net_time;
            let drx = rx - self.last_rx;
            let dtx = tx - self.last_tx;
            self.metrics.down_bps = (drx as f64) / dt;
            self.metrics.up_bps = (dtx as f64) / dt;
            self.metrics.session_rx = self.metrics.session_rx.saturating_add(drx);
            self.metrics.session_tx = self.metrics.session_tx.saturating_add(dtx);
        } else if self.net_indices.is_empty() {
            self.metrics.down_bps = 0.0;
            self.metrics.up_bps = 0.0;
        }
        self.last_rx = rx;
        self.last_tx = tx;
        self.prev_net_time = now;
    }

    pub fn refresh_disks(&mut self, sys_letter: u8) {
        const GB: f64 = 1024.0 * 1024.0 * 1024.0;
        self.metrics.other_disks.clear();
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u8 {
            if (mask & (1u32 << i)) == 0 {
                continue;
            }
            let letter = b'A' + i;
            let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
            unsafe {
                if GetDriveTypeW(PCWSTR(root.as_ptr())) != DRIVE_FIXED {
                    continue;
                }
                let mut avail: u64 = 0;
                let mut total: u64 = 0;
                let mut total_free: u64 = 0;
                if GetDiskFreeSpaceExW(
                    PCWSTR(root.as_ptr()),
                    Some(&mut avail),
                    Some(&mut total),
                    Some(&mut total_free),
                )
                .is_ok()
                    && total > 0
                {
                    let free_gb = (avail as f64) / GB;
                    let total_gb = (total as f64) / GB;
                    if letter.eq_ignore_ascii_case(&sys_letter) {
                        self.metrics.disk_free_gb = free_gb;
                        self.metrics.disk_total_gb = total_gb;
                        self.metrics.disk_used_pct =
                            ((1.0 - (avail as f64) / (total as f64)) * 100.0).clamp(0.0, 100.0);
                    } else {
                        self.metrics.other_disks.push(DiskInfo {
                            letter,
                            free_gb,
                            total_gb,
                        });
                    }
                }
            }
        }
    }

    /// Native NtQuerySystemInformation(SystemProcessInformation) — single kernel syscall,
    /// reusable byte buffer, zero per-process handles. Cached for 4 seconds on hover.
    pub fn refresh_top_apps_if_needed(&mut self) {
        let now = self.now_secs();
        if (now - self.last_top_time) < 4.0 && !self.metrics.top_apps.is_empty() {
            return;
        }
        self.last_top_time = now;

        let nt_query = match self.nt_query {
            Some(f) => f,
            None => return,
        };

        if self.proc_buf.len() < 256 * 1024 {
            self.proc_buf.resize(256 * 1024, 0);
        }

        let mut ret_len: u32 = 0;
        let mut ok = false;
        for _ in 0..4 {
            let status = unsafe {
                nt_query(
                    5, // SystemProcessInformation
                    self.proc_buf.as_mut_ptr() as *mut c_void,
                    self.proc_buf.len() as u32,
                    &mut ret_len,
                )
            };
            if status == 0 {
                ok = true;
                break;
            } else if status == STATUS_INFO_LENGTH_MISMATCH {
                let next_sz = (ret_len as usize).saturating_add(65536).max(self.proc_buf.len() * 2);
                self.proc_buf.resize(next_sz, 0);
            } else {
                break;
            }
        }
        if !ok {
            return;
        }

        // Group WorkingSetSize by display name (case-insensitive key)
        let mut totals: HashMap<String, (String, u64)> = HashMap::with_capacity(64);
        let mut offset = 0usize;
        let min_sz = std::mem::size_of::<SystemProcessInformationPrefix>();

        while offset + min_sz <= self.proc_buf.len() {
            let entry = unsafe {
                std::ptr::read_unaligned(
                    self.proc_buf.as_ptr().add(offset) as *const SystemProcessInformationPrefix
                )
            };

            if entry.image_name.length > 0 && !entry.image_name.buffer.is_null() {
                let char_len = ((entry.image_name.length as usize) / 2).min(512);
                let slice = unsafe { std::slice::from_raw_parts(entry.image_name.buffer, char_len) };
                let mut name = String::from_utf16_lossy(slice);
                if name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
                    name.truncate(name.len() - 4);
                }
                let lower = name.to_ascii_lowercase();
                if lower != "idle"
                    && lower != "system"
                    && lower != "svchost"
                    && lower != "memory compression"
                    && lower != "registry"
                {
                    let ws = entry.working_set_size as u64;
                    totals
                        .entry(lower)
                        .and_modify(|e| e.1 = e.1.saturating_add(ws))
                        .or_insert((name, ws));
                }
            }

            if entry.next_entry_offset == 0 {
                break;
            }
            offset = offset.saturating_add(entry.next_entry_offset as usize);
        }

        let mut ranked: Vec<(String, u64)> = totals.into_values().collect();
        ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1));

        self.metrics.top_apps.clear();
        let mut bytes_buf = String::with_capacity(16);
        for (i, (name, ws)) in ranked.iter().take(3).enumerate() {
            if i > 0 {
                self.metrics.top_apps.push_str("  \u{2022}  ");
            }
            if name.chars().count() > 16 {
                for ch in name.chars().take(15) {
                    self.metrics.top_apps.push(ch);
                }
                self.metrics.top_apps.push('\u{2026}');
            } else {
                self.metrics.top_apps.push_str(name);
            }
            self.metrics.top_apps.push(' ');
            bytes_buf.clear();
            format_bytes_into(*ws, &mut bytes_buf);
            self.metrics.top_apps.push_str(&bytes_buf);
        }
    }
}

pub fn uptime_string(out: &mut String) {
    let ms = unsafe { GetTickCount64() };
    let total_min = ms / 60_000;
    let days = total_min / (60 * 24);
    let hours = (total_min / 60) % 24;
    let mins = total_min % 60;
    if days > 0 {
        let _ = write!(out, "{}d {}h {}m", days, hours, mins);
    } else {
        let _ = write!(out, "{}h {}m", hours, mins);
    }
}

pub fn format_rate_into(bps: f64, out: &mut String) {
    let kb = bps / 1024.0;
    if kb < 1024.0 {
        if kb >= 100.0 || kb < 0.05 {
            let _ = write!(out, "{:.0} KB/s", kb);
        } else {
            let _ = write!(out, "{:.1} KB/s", kb);
        }
    } else {
        let mb = kb / 1024.0;
        if mb >= 100.0 {
            let _ = write!(out, "{:.0} MB/s", mb);
        } else {
            let _ = write!(out, "{:.1} MB/s", mb);
        }
    }
}

pub fn format_bytes_into(bytes: u64, out: &mut String) {
    let kb = (bytes as f64) / 1024.0;
    if kb < 1024.0 {
        let _ = write!(out, "{:.0} KB", kb);
        return;
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        if mb >= 100.0 {
            let _ = write!(out, "{:.0} MB", mb);
        } else {
            let _ = write!(out, "{:.1} MB", mb);
        }
        return;
    }
    let gb = mb / 1024.0;
    let _ = write!(out, "{:.2} GB", gb);
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..nul])
}
