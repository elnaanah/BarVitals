//! Discrete-GPU utilisation + dedicated VRAM via a D0-gated hybrid backend:
//!
//! * **NVIDIA (primary):** `nvml.dll` (`nvmlDeviceGetUtilizationRates`), loaded lazily from
//!   `System32` only when an NVIDIA dGPU is present and awake in `D0`. Reads the true hardware
//!   GPU utilisation (covering **3D + CUDA + OptiX + AI/Compute** even under Windows 11 HAGS,
//!   where WDDM `D3DKMT` node counters report 0% for CUDA/OptiX workloads).
//! * **AMD / Intel (and NVIDIA fallback):** WDDM `D3DKMTQueryStatistics` polling only `3D` and
//!   `Compute`/`CUDA` engine node(s), plus `D3DKMT` dedicated VRAM segments queried only while
//!   the hover tooltip is open.
//!
//! **Zero D3 wake-ups:** Every sample is strictly gated on the caller's `cfgmgr32` `D0` power-state
//! check (`awake`). When the dGPU enters `D3` sleep (or monitoring is paused/hidden), NVML is
//! shut down via `nvmlShutdown` so no driver handles remain open.

use std::ffi::c_void;
use std::ptr;

use windows::core::{PCSTR, PCWSTR};
use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics,
    D3DKMT_CLOSEADAPTER, D3DKMT_NODEMETADATA, D3DKMT_OPENADAPTERFROMLUID,
    D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER,
    D3DKMT_QUERYSTATISTICS_NODE, D3DKMT_QUERYSTATISTICS_SEGMENT, D3DKMT_QUERYSTATISTICS_TYPE,
    DXGK_ENGINE_TYPE_3D, DXGK_ENGINE_TYPE_OTHER, KMTQAITYPE_NODEMETADATA,
};
use windows::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE, LUID};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

use crate::config::to_wide;

const MAX_NODES: usize = 8;
const MAX_SEGMENTS: usize = 8;
const NVML_SUCCESS: u32 = 0;

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

type FnNvmlInit = unsafe extern "C" fn() -> u32;
type FnNvmlShutdown = unsafe extern "C" fn() -> u32;
type FnNvmlDeviceGetCount = unsafe extern "C" fn(*mut u32) -> u32;
type FnNvmlDeviceGetHandleByIndex = unsafe extern "C" fn(u32, *mut *mut c_void) -> u32;
type FnNvmlDeviceGetName = unsafe extern "C" fn(*mut c_void, *mut u8, u32) -> u32;
type FnNvmlDeviceGetUtilizationRates =
    unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> u32;

struct NvmlSession {
    module: HMODULE,
    init: FnNvmlInit,
    shutdown: FnNvmlShutdown,
    get_count: FnNvmlDeviceGetCount,
    get_handle: FnNvmlDeviceGetHandleByIndex,
    get_name: Option<FnNvmlDeviceGetName>,
    get_util: FnNvmlDeviceGetUtilizationRates,
    initialized: bool,
    device: *mut c_void,
}

impl NvmlSession {
    fn load() -> Option<Self> {
        let dll_w = to_wide("nvml.dll");
        unsafe {
            let module =
                LoadLibraryExW(PCWSTR(dll_w.as_ptr()), HANDLE::default(), LOAD_LIBRARY_SEARCH_SYSTEM32)
                    .ok()?;
            let p_init = GetProcAddress(module, PCSTR(b"nvmlInit_v2\0".as_ptr()))
                .or_else(|| GetProcAddress(module, PCSTR(b"nvmlInit\0".as_ptr())));
            let p_shutdown = GetProcAddress(module, PCSTR(b"nvmlShutdown\0".as_ptr()));
            let p_count = GetProcAddress(module, PCSTR(b"nvmlDeviceGetCount_v2\0".as_ptr()))
                .or_else(|| GetProcAddress(module, PCSTR(b"nvmlDeviceGetCount\0".as_ptr())));
            let p_handle =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetHandleByIndex_v2\0".as_ptr()))
                    .or_else(|| {
                        GetProcAddress(module, PCSTR(b"nvmlDeviceGetHandleByIndex\0".as_ptr()))
                    });
            let p_name = GetProcAddress(module, PCSTR(b"nvmlDeviceGetName\0".as_ptr()));
            let p_util =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetUtilizationRates\0".as_ptr()));

            let (Some(p_init), Some(p_shutdown), Some(p_count), Some(p_handle), Some(p_util)) =
                (p_init, p_shutdown, p_count, p_handle, p_util)
            else {
                let _ = FreeLibrary(module);
                return None;
            };

            Some(Self {
                module,
                init: std::mem::transmute(p_init),
                shutdown: std::mem::transmute(p_shutdown),
                get_count: std::mem::transmute(p_count),
                get_handle: std::mem::transmute(p_handle),
                get_name: p_name.map(|p| std::mem::transmute(p)),
                get_util: std::mem::transmute(p_util),
                initialized: false,
                device: ptr::null_mut(),
            })
        }
    }

    fn ensure_session(&mut self, expected_name: &str) -> bool {
        if self.initialized && !self.device.is_null() {
            return true;
        }
        unsafe {
            if (self.init)() != NVML_SUCCESS {
                return false;
            }
            let mut count: u32 = 0;
            if (self.get_count)(&mut count) != NVML_SUCCESS || count == 0 {
                let _ = (self.shutdown)();
                return false;
            }

            let mut chosen: *mut c_void = ptr::null_mut();
            let expected_upper = expected_name.to_ascii_uppercase();
            let limit = count.min(8);

            for idx in 0..limit {
                let mut dev: *mut c_void = ptr::null_mut();
                if (self.get_handle)(idx, &mut dev) != NVML_SUCCESS || dev.is_null() {
                    continue;
                }
                if chosen.is_null() {
                    chosen = dev;
                }
                if count == 1 || expected_upper.is_empty() {
                    break;
                }
                if let Some(get_name) = self.get_name {
                    let mut buf = [0u8; 96];
                    if get_name(dev, buf.as_mut_ptr(), buf.len() as u32) == NVML_SUCCESS {
                        let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                        if let Ok(s) = std::str::from_utf8(&buf[..nul]) {
                            let su = s.trim().to_ascii_uppercase();
                            if !su.is_empty()
                                && (expected_upper.contains(&su) || su.contains(&expected_upper))
                            {
                                chosen = dev;
                                break;
                            }
                        }
                    }
                }
            }

            if chosen.is_null() {
                let _ = (self.shutdown)();
                return false;
            }
            self.device = chosen;
            self.initialized = true;
            true
        }
    }

    fn sample_gpu_pct(&mut self, expected_name: &str) -> Option<f64> {
        if !self.ensure_session(expected_name) {
            return None;
        }
        let mut util = NvmlUtilization::default();
        let rc = unsafe { (self.get_util)(self.device, &mut util) };
        if rc == NVML_SUCCESS && util.gpu <= 100 {
            Some(util.gpu as f64)
        } else {
            self.shutdown_session();
            None
        }
    }

    fn shutdown_session(&mut self) {
        if self.initialized {
            unsafe {
                let _ = (self.shutdown)();
            }
            self.initialized = false;
            self.device = ptr::null_mut();
        }
    }
}

impl Drop for NvmlSession {
    fn drop(&mut self) {
        self.shutdown_session();
        if !self.module.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.module);
            }
            self.module = HMODULE::default();
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct GpuState {
    pub present: bool,
    pub valid: bool,
    pub sleeping: bool,
    pub pct: f64,
    pub vram_valid: bool,
    pub vram_used: u64,
    pub vram_total: u64,
}

pub struct GpuMonitor {
    luid: LUID,
    present: bool,
    is_nvidia: bool,
    full_name: String,

    nvml: Option<NvmlSession>,
    nvml_unavailable: bool,

    /// Node ordinals of DXGK 3D and Compute/CUDA engine(s) (used on AMD/Intel or NVML fallback).
    nodes: [u32; MAX_NODES],
    node_count: usize,
    dedicated_segments: [u32; MAX_SEGMENTS],
    dedicated_count: usize,

    // One reusable query buffer (zeroed once; only input fields are rewritten).
    q: Box<D3DKMT_QUERYSTATISTICS>,

    prev_run: [i64; MAX_NODES],
    prev_qpc: i64,
    qpc_freq: i64,
    have_prev: bool,

    pub name: String,
    pub state: GpuState,
}

impl GpuMonitor {
    pub fn new() -> Self {
        let mut freq = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        Self {
            luid: LUID::default(),
            present: false,
            is_nvidia: false,
            full_name: String::new(),
            nvml: None,
            nvml_unavailable: false,
            nodes: [0; MAX_NODES],
            node_count: 0,
            dedicated_segments: [0; MAX_SEGMENTS],
            dedicated_count: 0,
            q: Box::new(D3DKMT_QUERYSTATISTICS::default()),
            prev_run: [0; MAX_NODES],
            prev_qpc: 0,
            qpc_freq: freq.max(1),
            have_prev: false,
            name: String::new(),
            state: GpuState::default(),
        }
    }

    pub fn is_present(&self) -> bool {
        self.present
    }

    /// Binds the monitor to a discrete adapter (or unbinds with `None`).
    /// Never loads or initializes NVML here so a sleeping (D3) dGPU is never touched at startup.
    pub fn set_adapter(&mut self, adapter: Option<(LUID, String)>) {
        self.reset();
        self.present = false;
        self.is_nvidia = false;
        self.nvml_unavailable = false;
        self.node_count = 0;
        self.dedicated_count = 0;
        self.state = GpuState::default();
        self.name.clear();
        self.full_name.clear();

        let (luid, name) = match adapter {
            Some(a) => a,
            None => return,
        };
        self.luid = luid;
        self.is_nvidia = name.to_ascii_uppercase().contains("NVIDIA");
        self.full_name = name.clone();
        self.name = short_gpu_name(&name);

        if !self.query(D3DKMT_QUERYSTATISTICS_ADAPTER, 0) {
            return;
        }
        let (nb_segments, total_nodes) = unsafe {
            let a = &self.q.QueryResult.AdapterInformation;
            (a.NbSegments as usize, a.NodeCount as usize)
        };
        if total_nodes == 0 {
            return;
        }
        self.discover_poll_nodes(total_nodes);

        // Dedicated VRAM = every non-aperture (non system-memory) segment.
        for seg in 0..nb_segments.min(MAX_SEGMENTS) {
            if self.query(D3DKMT_QUERYSTATISTICS_SEGMENT, seg as u32) {
                let aperture = unsafe { self.q.QueryResult.SegmentInformation.Aperture };
                if aperture == 0 && self.dedicated_count < MAX_SEGMENTS {
                    self.dedicated_segments[self.dedicated_count] = seg as u32;
                    self.dedicated_count += 1;
                }
            }
        }
        self.present = true;
        self.state.present = true;
    }

    /// One-time: ask the adapter which nodes are DXGK 3D or Compute/CUDA engines (fallback: node 0).
    fn discover_poll_nodes(&mut self, total_nodes: usize) {
        self.node_count = 0;
        unsafe {
            let mut open = D3DKMT_OPENADAPTERFROMLUID {
                AdapterLuid: self.luid,
                hAdapter: 0,
            };
            if D3DKMTOpenAdapterFromLuid(&mut open).0 >= 0 {
                for n in 0..total_nodes.min(64) {
                    let mut md = D3DKMT_NODEMETADATA::default();
                    md.NodeOrdinalAndAdapterIndex = n as u32;
                    let mut q = D3DKMT_QUERYADAPTERINFO {
                        hAdapter: open.hAdapter,
                        Type: KMTQAITYPE_NODEMETADATA,
                        pPrivateDriverData: &mut md as *mut _ as *mut c_void,
                        PrivateDriverDataSize: std::mem::size_of::<D3DKMT_NODEMETADATA>() as u32,
                    };
                    if D3DKMTQueryAdapterInfo(&mut q).0 >= 0 {
                        let node_data = md.NodeData; // packed struct: copy before reading
                        let engine = node_data.EngineType.0;
                        let is_3d = engine == DXGK_ENGINE_TYPE_3D.0;
                        let is_compute = if engine == DXGK_ENGINE_TYPE_OTHER.0 {
                            let fname = node_data.FriendlyName;
                            let nul = fname.iter().position(|&c| c == 0).unwrap_or(fname.len());
                            let s = String::from_utf16_lossy(&fname[..nul]).to_ascii_uppercase();
                            s.contains("COMPUTE") || s.contains("CUDA") || s.contains("OPTIX")
                        } else {
                            false
                        };
                        if (is_3d || is_compute) && self.node_count < MAX_NODES {
                            self.nodes[self.node_count] = n as u32;
                            self.node_count += 1;
                        }
                    }
                }
                let cl = D3DKMT_CLOSEADAPTER {
                    hAdapter: open.hAdapter,
                };
                let _ = D3DKMTCloseAdapter(&cl);
            }
        }
        if self.node_count == 0 {
            self.nodes[0] = 0;
            self.node_count = 1;
        }
    }

    /// Forget the previous counters and release any active NVML session (call when sampling
    /// is paused, hidden, locked, or suspended).
    pub fn reset(&mut self) {
        self.have_prev = false;
        self.state.valid = false;
        if let Some(nv) = &mut self.nvml {
            nv.shutdown_session();
        }
    }

    #[inline]
    fn query(&mut self, ty: D3DKMT_QUERYSTATISTICS_TYPE, id: u32) -> bool {
        self.q.Type = ty;
        self.q.AdapterLuid = self.luid;
        // `NodeId` and `SegmentId` share the same offset in the input union.
        self.q.Anonymous.QueryNode.NodeId = id;
        unsafe { D3DKMTQueryStatistics(&*self.q).0 >= 0 }
    }

    fn try_sample_nvml(&mut self) -> Option<f64> {
        if !self.is_nvidia || self.nvml_unavailable {
            return None;
        }
        let just_loaded = if self.nvml.is_none() {
            match NvmlSession::load() {
                Some(session) => {
                    self.nvml = Some(session);
                    true
                }
                None => {
                    self.nvml_unavailable = true;
                    return None;
                }
            }
        } else {
            false
        };
        let res = self
            .nvml
            .as_mut()
            .and_then(|nv| nv.sample_gpu_pct(&self.full_name));
        if just_loaded {
            unsafe {
                let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
            }
        }
        res
    }

    /// `awake` must come from the D0 power-state check; when false nothing is queried
    /// and any open NVML session is shut down so D3 sleep is never impeded.
    pub fn sample(&mut self, awake: bool, want_vram: bool) {
        if !self.present {
            return;
        }
        if !awake {
            if let Some(nv) = &mut self.nvml {
                nv.shutdown_session();
            }
            self.state.sleeping = true;
            self.state.valid = false;
            self.state.vram_valid = false;
            self.have_prev = false;
            return;
        }
        self.state.sleeping = false;

        // Primary path for NVIDIA: hardware utilisation via NVML (covers 3D + CUDA + OptiX + AI).
        if let Some(pct) = self.try_sample_nvml() {
            self.state.pct = pct.clamp(0.0, 100.0);
            self.state.valid = true;
            self.have_prev = false;
            if want_vram {
                self.sample_vram();
            }
            return;
        }

        // AMD / Intel (and NVIDIA fallback): WDDM D3DKMT 3D + Compute nodes.
        let mut now = 0i64;
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
        }
        // RunningTime is expressed in 100 ns units.
        let dt_100ns = if self.have_prev {
            ((now - self.prev_qpc) as i128 * 10_000_000 / self.qpc_freq as i128) as i64
        } else {
            0
        };

        let mut busiest = 0.0f64;
        let mut got_any = false;
        for n in 0..self.node_count {
            if !self.query(D3DKMT_QUERYSTATISTICS_NODE, self.nodes[n]) {
                continue;
            }
            got_any = true;
            let run = unsafe {
                self.q
                    .QueryResult
                    .NodeInformation
                    .GlobalInformation
                    .RunningTime
            };
            if self.have_prev && dt_100ns > 0 {
                let d = (run - self.prev_run[n]).max(0) as f64;
                let pct = d * 100.0 / dt_100ns as f64;
                if pct > busiest {
                    busiest = pct;
                }
            }
            self.prev_run[n] = run;
        }

        if got_any {
            if self.have_prev && dt_100ns > 0 {
                self.state.pct = busiest.clamp(0.0, 100.0);
                self.state.valid = true;
            }
            self.prev_qpc = now;
            self.have_prev = true;
        } else {
            self.state.valid = false;
            self.have_prev = false;
        }

        if want_vram {
            self.sample_vram();
        }
    }

    fn sample_vram(&mut self) {
        let mut used = 0u64;
        let mut total = 0u64;
        let mut ok = false;
        for i in 0..self.dedicated_count {
            let seg = self.dedicated_segments[i];
            if self.query(D3DKMT_QUERYSTATISTICS_SEGMENT, seg) {
                let s = unsafe { &self.q.QueryResult.SegmentInformation };
                used += s.BytesResident;
                total += s.CommitLimit;
                ok = true;
            }
        }
        self.state.vram_valid = ok && total > 0;
        self.state.vram_used = used;
        self.state.vram_total = total;
    }
}

/// "NVIDIA GeForce RTX 4050 Laptop GPU" -> "RTX 4050 Laptop"
fn short_gpu_name(full: &str) -> String {
    let mut s = full.trim().to_string();
    for junk in [
        "NVIDIA GeForce ",
        "NVIDIA ",
        "AMD Radeon(TM) ",
        "AMD Radeon ",
        "Intel(R) ",
        " Graphics",
        " GPU",
        "(TM)",
    ] {
        s = s.replace(junk, "");
    }
    s.trim().to_string()
}
