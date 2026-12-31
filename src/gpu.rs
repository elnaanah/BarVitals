//! Discrete-GPU utilisation + dedicated VRAM via a D0-gated hybrid backend:
//!
//! * **NVIDIA (primary):** `System32\nvapi64.dll` (`NvAPI_GPU_GetDynamicPstatesInfoEx`), loaded
//!   lazily only when an NVIDIA dGPU is present and awake in `D0`. Reads the true hardware GPU
//!   utilisation (covering **3D + CUDA + OptiX + AI/Compute** even under Windows 11 HAGS, where
//!   WDDM `D3DKMT` node counters report 0% for CUDA/OptiX workloads) with ~8× smaller RAM
//!   footprint than `nvml.dll` (~2.7 MB vs ~24 MB).
//! * **AMD / Intel (and NVIDIA fallback):** WDDM `D3DKMTQueryStatistics` polling only `3D` and
//!   `Compute`/`CUDA` engine node(s), plus `D3DKMT` dedicated VRAM segments queried only while
//!   the hover tooltip is open.
//!
//! **Zero D3 wake-ups:** Every sample is strictly gated on the caller's `cfgmgr32` `D0` power-state
//! check (`awake`). When the dGPU enters `D3` sleep (or monitoring is paused/hidden), NVAPI is
//! unloaded via `NvAPI_Unload` so no driver handles remain open.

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

const NVAPI_OK: i32 = 0;
const NVAPI_ID_INITIALIZE: u32 = 0x0150_E828;
const NVAPI_ID_UNLOAD: u32 = 0xD22B_DD7E;
const NVAPI_ID_ENUM_PHYSICAL_GPUS: u32 = 0xE5AC_921F;
const NVAPI_ID_GPU_GET_FULL_NAME: u32 = 0xCEEE_8E9F;
const NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX: u32 = 0x60DE_D2ED;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvPstateUtil {
    is_present: u32,
    percentage: u32,
}

#[repr(C)]
struct NvGpuDynamicPstatesInfoEx {
    version: u32,
    flags: u32,
    utilization: [NvPstateUtil; 8],
}

impl Default for NvGpuDynamicPstatesInfoEx {
    fn default() -> Self {
        Self {
            version: (1u32 << 16) | (std::mem::size_of::<Self>() as u32),
            flags: 0,
            utilization: [NvPstateUtil::default(); 8],
        }
    }
}

type FnNvApiQueryInterface = unsafe extern "C" fn(u32) -> *const c_void;
type FnNvApiInit = unsafe extern "C" fn() -> i32;
type FnNvApiUnload = unsafe extern "C" fn() -> i32;
type FnNvApiEnumPhysicalGpus = unsafe extern "C" fn(*mut [*mut c_void; 64], *mut u32) -> i32;
type FnNvApiGpuGetFullName = unsafe extern "C" fn(*mut c_void, *mut u8) -> i32;
type FnNvApiGpuGetPstates =
    unsafe extern "C" fn(*mut c_void, *mut NvGpuDynamicPstatesInfoEx) -> i32;

struct NvApiSession {
    module: HMODULE,
    init: FnNvApiInit,
    unload: FnNvApiUnload,
    enum_gpus: FnNvApiEnumPhysicalGpus,
    get_name: Option<FnNvApiGpuGetFullName>,
    get_pstates: FnNvApiGpuGetPstates,
    initialized: bool,
    gpu_handle: *mut c_void,
}

impl NvApiSession {
    fn load() -> Option<Self> {
        let dll_w = to_wide("nvapi64.dll");
        unsafe {
            let module = LoadLibraryExW(
                PCWSTR(dll_w.as_ptr()),
                HANDLE::default(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .ok()?;

            let p_qi = match GetProcAddress(module, PCSTR(b"nvapi_QueryInterface\0".as_ptr())) {
                Some(p) => p,
                None => {
                    let _ = FreeLibrary(module);
                    return None;
                }
            };
            let qi: FnNvApiQueryInterface = std::mem::transmute(p_qi);

            let p_init = qi(NVAPI_ID_INITIALIZE);
            let p_unload = qi(NVAPI_ID_UNLOAD);
            let p_enum = qi(NVAPI_ID_ENUM_PHYSICAL_GPUS);
            let p_name = qi(NVAPI_ID_GPU_GET_FULL_NAME);
            let p_pstates = qi(NVAPI_ID_GPU_GET_DYNAMIC_PSTATES_INFO_EX);

            if p_init.is_null() || p_unload.is_null() || p_enum.is_null() || p_pstates.is_null() {
                let _ = FreeLibrary(module);
                return None;
            }

            Some(Self {
                module,
                init: std::mem::transmute(p_init),
                unload: std::mem::transmute(p_unload),
                enum_gpus: std::mem::transmute(p_enum),
                get_name: if p_name.is_null() {
                    None
                } else {
                    Some(std::mem::transmute(p_name))
                },
                get_pstates: std::mem::transmute(p_pstates),
                initialized: false,
                gpu_handle: ptr::null_mut(),
            })
        }
    }

    fn ensure_session(&mut self, expected_name: &str) -> bool {
        if self.initialized && !self.gpu_handle.is_null() {
            return true;
        }
        unsafe {
            if (self.init)() != NVAPI_OK {
                return false;
            }
            let mut handles = [ptr::null_mut::<c_void>(); 64];
            let mut count: u32 = 0;
            if (self.enum_gpus)(&mut handles, &mut count) != NVAPI_OK || count == 0 {
                let _ = (self.unload)();
                return false;
            }

            let limit = (count as usize).min(handles.len());
            let mut chosen = handles[0];
            let expected_upper = expected_name.to_ascii_uppercase();

            if limit > 1 && !expected_upper.is_empty() {
                if let Some(get_name) = self.get_name {
                    for &h in &handles[..limit] {
                        if h.is_null() {
                            continue;
                        }
                        let mut buf = [0u8; 64];
                        if get_name(h, buf.as_mut_ptr()) == NVAPI_OK {
                            let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                            if let Ok(s) = std::str::from_utf8(&buf[..nul]) {
                                let su = s.trim().to_ascii_uppercase();
                                if !su.is_empty()
                                    && (expected_upper.contains(&su) || su.contains(&expected_upper))
                                {
                                    chosen = h;
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            if chosen.is_null() {
                let _ = (self.unload)();
                return false;
            }
            self.gpu_handle = chosen;
            self.initialized = true;
            true
        }
    }

    fn sample_gpu_pct(&mut self, expected_name: &str) -> Option<f64> {
        if !self.ensure_session(expected_name) {
            return None;
        }
        let mut info = NvGpuDynamicPstatesInfoEx::default();
        let rc = unsafe { (self.get_pstates)(self.gpu_handle, &mut info) };
        if rc == NVAPI_OK && info.utilization[0].is_present != 0 && info.utilization[0].percentage <= 100
        {
            Some(info.utilization[0].percentage as f64)
        } else {
            self.shutdown_session();
            None
        }
    }

    fn shutdown_session(&mut self) {
        if self.initialized {
            unsafe {
                let _ = (self.unload)();
            }
            self.initialized = false;
            self.gpu_handle = ptr::null_mut();
        }
    }
}

impl Drop for NvApiSession {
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

    nvapi: Option<NvApiSession>,
    nvapi_unavailable: bool,

    /// Node ordinals of DXGK 3D and Compute/CUDA engine(s) (used on AMD/Intel or NVAPI fallback).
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
            nvapi: None,
            nvapi_unavailable: false,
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
    /// Never loads or initializes NVAPI here so a sleeping (D3) dGPU is never touched at startup.
    pub fn set_adapter(&mut self, adapter: Option<(LUID, String)>) {
        self.reset();
        self.present = false;
        self.is_nvidia = false;
        self.nvapi_unavailable = false;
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

    /// Forget the previous counters and release any active NVAPI session (call when sampling
    /// is paused, hidden, locked, or suspended).
    pub fn reset(&mut self) {
        self.have_prev = false;
        self.state.valid = false;
        if let Some(nv) = &mut self.nvapi {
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

    fn try_sample_nvapi(&mut self) -> Option<f64> {
        if !self.is_nvidia || self.nvapi_unavailable {
            return None;
        }
        let just_loaded = if self.nvapi.is_none() {
            match NvApiSession::load() {
                Some(session) => {
                    self.nvapi = Some(session);
                    true
                }
                None => {
                    self.nvapi_unavailable = true;
                    return None;
                }
            }
        } else {
            false
        };
        let res = self
            .nvapi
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
    /// and any open NVAPI session is unloaded so D3 sleep is never impeded.
    pub fn sample(&mut self, awake: bool, want_vram: bool) {
        if !self.present {
            return;
        }
        if !awake {
            if let Some(nv) = &mut self.nvapi {
                nv.shutdown_session();
            }
            self.state.sleeping = true;
            self.state.valid = false;
            self.state.vram_valid = false;
            self.have_prev = false;
            return;
        }
        self.state.sleeping = false;

        // Primary path for NVIDIA: hardware utilisation via lightweight NVAPI (3D + CUDA + OptiX + AI).
        if let Some(pct) = self.try_sample_nvapi() {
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
