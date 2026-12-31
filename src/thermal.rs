use std::ffi::c_void;
use windows::core::{GUID, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW,
    CM_Locate_DevNodeW, CM_GETIDLIST_FILTER_CLASS, CM_GETIDLIST_FILTER_PRESENT,
    CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{DEVPROPTYPE, DEVPROPKEY};
use windows::Win32::Foundation::LUID;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhExpandWildCardPathW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
};

use crate::config::to_wide;

const PDH_MORE_DATA: u32 = 0x800007D2;
const DISPLAY_CLASS_GUID: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";

// DEVPKEY_Device_PowerData: {a45c254e-df1c-4efd-8020-67d146a850e0}, pid = 32
const DEVPKEY_DEVICE_POWER_DATA: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 32,
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3DKMT_ADAPTERINFO {
    h_adapter: u32,
    adapter_luid: LUID,
    num_of_sources: u32,
    b_present_move_regions_preferred: i32,
}

#[repr(C)]
#[derive(Default)]
struct D3DKMT_ENUMADAPTERS2 {
    num_adapters: u32,
    p_adapters: *mut D3DKMT_ADAPTERINFO,
}

#[repr(C)]
#[derive(Default)]
struct D3DKMT_OPENADAPTERFROMLUID {
    adapter_luid: LUID,
    h_adapter: u32,
}

#[repr(C)]
#[derive(Default)]
struct D3DKMT_CLOSEADAPTER {
    h_adapter: u32,
}

#[repr(C)]
struct D3DKMT_QUERYADAPTERINFO {
    h_adapter: u32,
    query_type: u32,
    p_private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

#[repr(C)]
#[derive(Default)]
struct D3DKMT_ADAPTER_PERFDATA {
    physical_adapter_index: u32,
    memory_frequency: u64,
    max_memory_frequency: u64,
    max_memory_frequency_oc: u64,
    memory_bandwidth: u64,
    pcie_bandwidth: u64,
    fan_rpm: u32,
    power: u32,
    temperature: u32, // deci-Celsius (10 = 1.0 C)
    power_state_override: u8,
}

#[repr(C)]
struct D3DKMT_ADAPTERREGISTRYINFO {
    adapter_string: [u16; 260],
    bios_string: [u16; 260],
    dac_type: [u16; 260],
    chip_type: [u16; 260],
}

type FnEnumAdapters2 = unsafe extern "system" fn(*mut D3DKMT_ENUMADAPTERS2) -> i32;
type FnOpenAdapterFromLuid = unsafe extern "system" fn(*mut D3DKMT_OPENADAPTERFROMLUID) -> i32;
type FnQueryAdapterInfo = unsafe extern "system" fn(*mut D3DKMT_QUERYADAPTERINFO) -> i32;
type FnCloseAdapter = unsafe extern "system" fn(*mut D3DKMT_CLOSEADAPTER) -> i32;

struct D3dKmtApi {
    enum_adapters2: FnEnumAdapters2,
    open_from_luid: FnOpenAdapterFromLuid,
    query_info: FnQueryAdapterInfo,
    close_adapter: FnCloseAdapter,
}

impl D3dKmtApi {
    fn load() -> Option<Self> {
        let gdi_w = to_wide("gdi32.dll");
        unsafe {
            let hmod = GetModuleHandleW(PCWSTR(gdi_w.as_ptr())).ok()?;
            let p_enum = GetProcAddress(hmod, PCSTR(b"D3DKMTEnumAdapters2\0".as_ptr()))?;
            let p_open = GetProcAddress(hmod, PCSTR(b"D3DKMTOpenAdapterFromLuid\0".as_ptr()))?;
            let p_query = GetProcAddress(hmod, PCSTR(b"D3DKMTQueryAdapterInfo\0".as_ptr()))?;
            let p_close = GetProcAddress(hmod, PCSTR(b"D3DKMTCloseAdapter\0".as_ptr()))?;
            Some(Self {
                enum_adapters2: std::mem::transmute(p_enum),
                open_from_luid: std::mem::transmute(p_open),
                query_info: std::mem::transmute(p_query),
                close_adapter: std::mem::transmute(p_close),
            })
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct ThermalState {
    pub cpu_valid: bool,
    pub cpu_c: f64,
    pub gpu_found: bool,
    pub gpu_valid: bool,
    pub gpu_sleeping: bool,
    pub gpu_c: f64,
}

pub struct ThermalMonitor {
    pdh_query: isize,
    pdh_counter: isize,
    pdh_high_precision: bool,

    d3d: Option<D3dKmtApi>,
    gpu_found: bool,
    gpu_discrete: bool,
    gpu_name: String,
    gpu_luid: LUID,
    gpu_dev_inst: u32,
    gpu_has_power_node: bool,
    power_buf: [u8; 128],

    pub state: ThermalState,
}

impl ThermalMonitor {
    pub fn new() -> Self {
        let mut mon = Self {
            pdh_query: 0,
            pdh_counter: 0,
            pdh_high_precision: false,
            d3d: D3dKmtApi::load(),
            gpu_found: false,
            gpu_discrete: false,
            gpu_name: String::new(),
            gpu_luid: LUID::default(),
            gpu_dev_inst: 0,
            gpu_has_power_node: false,
            power_buf: [0u8; 128],
            state: ThermalState::default(),
        };
        mon.init_cpu_pdh();
        mon.rediscover_gpu();
        mon
    }

    fn close_pdh(&mut self) {
        if self.pdh_query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.pdh_query);
            }
            self.pdh_query = 0;
            self.pdh_counter = 0;
        }
    }

    fn expand_first_pdh(wildcard: &str) -> Option<Vec<u16>> {
        let wc_w = to_wide(wildcard);
        let mut len: u32 = 0;
        unsafe {
            let st = PdhExpandWildCardPathW(None, PCWSTR(wc_w.as_ptr()), PWSTR::null(), &mut len, 0);
            if (st != 0 && st != PDH_MORE_DATA) || len < 2 {
                return None;
            }
            let mut buf = vec![0u16; len as usize];
            let st2 = PdhExpandWildCardPathW(
                None,
                PCWSTR(wc_w.as_ptr()),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
                0,
            );
            if st2 != 0 {
                return None;
            }
            let nul = buf.iter().position(|&c| c == 0)?;
            if nul == 0 {
                return None;
            }
            buf.truncate(nul + 1);
            Some(buf)
        }
    }

    fn init_cpu_pdh(&mut self) {
        self.close_pdh();
        unsafe {
            let mut q: isize = 0;
            if PdhOpenQueryW(None, 0, &mut q) != 0 {
                return;
            }
            self.pdh_query = q;

            if let Some(path) =
                Self::expand_first_pdh("\\Thermal Zone Information(*)\\High Precision Temperature")
            {
                let mut c: isize = 0;
                if PdhAddEnglishCounterW(self.pdh_query, PCWSTR(path.as_ptr()), 0, &mut c) == 0 {
                    self.pdh_counter = c;
                    self.pdh_high_precision = true;
                    return;
                }
            }

            if let Some(path) =
                Self::expand_first_pdh("\\Thermal Zone Information(*)\\Temperature")
            {
                let mut c: isize = 0;
                if PdhAddEnglishCounterW(self.pdh_query, PCWSTR(path.as_ptr()), 0, &mut c) == 0 {
                    self.pdh_counter = c;
                    self.pdh_high_precision = false;
                    return;
                }
            }
            self.close_pdh();
        }
    }

    pub fn rediscover_gpu(&mut self) {
        self.gpu_found = false;
        self.gpu_discrete = false;
        self.gpu_name.clear();
        self.gpu_has_power_node = false;
        self.gpu_dev_inst = 0;
        self.state.gpu_found = false;

        let api = match &self.d3d {
            Some(a) => a,
            None => return,
        };

        let mut enum_arg = D3DKMT_ENUMADAPTERS2::default();
        unsafe {
            if (api.enum_adapters2)(&mut enum_arg) != 0 || enum_arg.num_adapters == 0 {
                return;
            }
            let mut adapters = vec![D3DKMT_ADAPTERINFO::default(); enum_arg.num_adapters as usize];
            enum_arg.p_adapters = adapters.as_mut_ptr();
            if (api.enum_adapters2)(&mut enum_arg) != 0 {
                return;
            }

            let mut chosen_name = String::new();
            let mut fallback_luid = LUID::default();
            let mut fallback_name = String::new();
            let mut has_fallback = false;

            let mut reg_info: D3DKMT_ADAPTERREGISTRYINFO = std::mem::zeroed();

            for info in adapters.iter().take(enum_arg.num_adapters as usize) {
                let mut name = String::new();
                let mut q_reg = D3DKMT_QUERYADAPTERINFO {
                    h_adapter: info.h_adapter,
                    query_type: 8, // KMTQAITYPE_ADAPTERREGISTRYINFO
                    p_private_driver_data: &mut reg_info as *mut _ as *mut c_void,
                    private_driver_data_size: std::mem::size_of::<D3DKMT_ADAPTERREGISTRYINFO>()
                        as u32,
                };
                if (api.query_info)(&mut q_reg) == 0 {
                    let nul = reg_info
                        .adapter_string
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(reg_info.adapter_string.len());
                    name = String::from_utf16_lossy(&reg_info.adapter_string[..nul])
                        .trim()
                        .to_string();
                }

                let name_upper = name.to_ascii_uppercase();
                let is_discrete = name_upper.contains("NVIDIA")
                    || name_upper.contains("RADEON RX")
                    || name_upper.contains("RADEON(TM) RX")
                    || name_upper.contains("RADEON PRO")
                    || name_upper.contains(" ARC")
                    || name_upper.contains("ARC(");

                if is_discrete && !self.gpu_found {
                    self.gpu_luid = info.adapter_luid;
                    chosen_name = name;
                    self.gpu_found = true;
                    self.gpu_discrete = true;
                } else if !has_fallback
                    && !name.is_empty()
                    && !name_upper.contains("BASIC RENDER")
                {
                    let mut perf_data = D3DKMT_ADAPTER_PERFDATA::default();
                    let mut q_perf = D3DKMT_QUERYADAPTERINFO {
                        h_adapter: info.h_adapter,
                        query_type: 62, // KMTQAITYPE_ADAPTERPERFDATA
                        p_private_driver_data: &mut perf_data as *mut _ as *mut c_void,
                        private_driver_data_size: std::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>()
                            as u32,
                    };
                    if (api.query_info)(&mut q_perf) == 0 && perf_data.temperature > 0 {
                        fallback_luid = info.adapter_luid;
                        fallback_name = name;
                        has_fallback = true;
                    }
                }

                let mut cl = D3DKMT_CLOSEADAPTER {
                    h_adapter: info.h_adapter,
                };
                let _ = (api.close_adapter)(&mut cl);
            }

            if !self.gpu_found && has_fallback {
                self.gpu_luid = fallback_luid;
                chosen_name = fallback_name;
                self.gpu_found = true;
            }

            self.state.gpu_found = self.gpu_found;
            self.gpu_name = chosen_name.clone();

            if self.gpu_found {
                let u = chosen_name.to_ascii_uppercase();
                let ven = if u.contains("NVIDIA") {
                    "VEN_10DE"
                } else if u.contains("AMD") || u.contains("RADEON") {
                    "VEN_1002"
                } else {
                    "VEN_8086"
                };
                self.locate_gpu_devnode(ven);
            }
        }
    }

    fn locate_gpu_devnode(&mut self, vendor_token: &str) {
        let cls_w = to_wide(DISPLAY_CLASS_GUID);
        let flags = CM_GETIDLIST_FILTER_PRESENT | CM_GETIDLIST_FILTER_CLASS;
        let mut len: u32 = 0;
        unsafe {
            if CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR(cls_w.as_ptr()), flags) != CR_SUCCESS
                || len == 0
            {
                return;
            }
            let mut buf = vec![0u16; len as usize];
            if CM_Get_Device_ID_ListW(PCWSTR(cls_w.as_ptr()), &mut buf, flags) != CR_SUCCESS {
                return;
            }
            let mut start = 0usize;
            while start < buf.len() {
                if buf[start] == 0 {
                    break;
                }
                let end = buf[start..]
                    .iter()
                    .position(|&c| c == 0)
                    .map(|p| start + p)
                    .unwrap_or(buf.len());
                let dev_str = String::from_utf16_lossy(&buf[start..end]);
                if dev_str
                    .to_ascii_uppercase()
                    .contains(&vendor_token.to_ascii_uppercase())
                {
                    let mut dev_inst: u32 = 0;
                    if CM_Locate_DevNodeW(
                        &mut dev_inst,
                        PCWSTR(buf[start..].as_ptr()),
                        CM_LOCATE_DEVNODE_NORMAL,
                    ) == CR_SUCCESS
                    {
                        self.gpu_dev_inst = dev_inst;
                        self.gpu_has_power_node = true;
                        return;
                    }
                }
                start = end + 1;
            }
        }
    }

    /// The discrete GPU (NVIDIA / Radeon RX / Arc) if one is present; never an iGPU fallback.
    pub fn discrete_gpu(&self) -> Option<(LUID, String)> {
        if self.gpu_found && self.gpu_discrete {
            Some((self.gpu_luid, self.gpu_name.clone()))
        } else {
            None
        }
    }

    pub fn is_gpu_awake_d0(&mut self) -> bool {
        if !self.gpu_has_power_node {
            return true;
        }
        let mut prop_type = DEVPROPTYPE::default();
        let mut buf_size = self.power_buf.len() as u32;
        unsafe {
            let cr = CM_Get_DevNode_PropertyW(
                self.gpu_dev_inst,
                &DEVPKEY_DEVICE_POWER_DATA,
                &mut prop_type,
                Some(self.power_buf.as_mut_ptr()),
                &mut buf_size,
                0,
            );
            if cr == CR_SUCCESS && buf_size >= 8 {
                let state = i32::from_le_bytes([
                    self.power_buf[4],
                    self.power_buf[5],
                    self.power_buf[6],
                    self.power_buf[7],
                ]);
                // PowerDeviceD0 == 1; D1=2, D2=3, D3=4 (sleeping)
                return state == 1;
            }
        }
        true
    }

    pub fn sample(&mut self) -> ThermalState {
        // 1. CPU / ACPI Thermal Zone via persistent PDH query
        if self.pdh_query != 0 && self.pdh_counter != 0 {
            unsafe {
                if PdhCollectQueryData(self.pdh_query) == 0 {
                    let mut ctype: u32 = 0;
                    let mut val = PDH_FMT_COUNTERVALUE::default();
                    if PdhGetFormattedCounterValue(
                        self.pdh_counter,
                        PDH_FMT_DOUBLE,
                        Some(&mut ctype),
                        &mut val,
                    ) == 0
                        && val.CStatus == 0
                    {
                        let raw = val.Anonymous.doubleValue;
                        let c = if self.pdh_high_precision {
                            (raw / 10.0) - 273.15
                        } else {
                            raw - 273.15
                        };
                        if c > 5.0 && c < 125.0 {
                            self.state.cpu_c = c;
                            self.state.cpu_valid = true;
                        }
                    }
                }
            }
        }

        // 2. GPU Temp via WDDM D3DKMT — strictly guarded by D0 power-state check (0% dGPU wake)
        if self.gpu_found {
            if !self.is_gpu_awake_d0() {
                self.state.gpu_sleeping = true;
                self.state.gpu_valid = false;
                return self.state;
            }
            self.state.gpu_sleeping = false;

            if let Some(api) = &self.d3d {
                unsafe {
                    let mut open = D3DKMT_OPENADAPTERFROMLUID {
                        adapter_luid: self.gpu_luid,
                        h_adapter: 0,
                    };
                    if (api.open_from_luid)(&mut open) == 0 {
                        let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
                        let mut q = D3DKMT_QUERYADAPTERINFO {
                            h_adapter: open.h_adapter,
                            query_type: 62, // KMTQAITYPE_ADAPTERPERFDATA
                            p_private_driver_data: &mut perf as *mut _ as *mut c_void,
                            private_driver_data_size: std::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>()
                                as u32,
                        };
                        if (api.query_info)(&mut q) == 0 {
                            let c = (perf.temperature as f64) / 10.0;
                            if c > 5.0 && c < 125.0 {
                                self.state.gpu_c = c;
                                self.state.gpu_valid = true;
                            }
                        }
                        let mut cl = D3DKMT_CLOSEADAPTER {
                            h_adapter: open.h_adapter,
                        };
                        let _ = (api.close_adapter)(&mut cl);
                    }
                }
            }
        }

        self.state
    }
}

impl Drop for ThermalMonitor {
    fn drop(&mut self) {
        self.close_pdh();
    }
}
