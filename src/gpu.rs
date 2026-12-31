//! Discrete-GPU utilisation + dedicated VRAM via WDDM `D3DKMTQueryStatistics`.
//!
//! Why this API (and not PDH `GPU Engine(*)` counters)?
//! * One tiny kernel call per DXGK 3D engine node (typically 1 call per sample, ~0.3 ms) —
//!   no wildcard expansion over hundreds of per-process instances.
//! * No `pdh` allocations, no extra threads and no extra DLLs: `gdi32.dll` is
//!   already loaded by the process.
//! * It reads the scheduler's cumulative `RunningTime` counters kept by
//!   `dxgkrnl`; it never touches the hardware, so a sleeping (D3) dGPU is never
//!   woken. The caller additionally gates every sample on the D0 power-state.
//!
//! Utilisation is the Task Manager "3D" engine figure. Each node query costs roughly
//! 0.3 ms inside the vendor kernel driver (an NVIDIA dGPU exposes 14 nodes, i.e. ~5 ms for
//! all of them), so only the DXGK 3D-type node(s) are polled: ~0.3 ms every 2 s.

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics,
    D3DKMT_CLOSEADAPTER, D3DKMT_NODEMETADATA, D3DKMT_OPENADAPTERFROMLUID,
    D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER,
    D3DKMT_QUERYSTATISTICS_NODE, D3DKMT_QUERYSTATISTICS_SEGMENT, D3DKMT_QUERYSTATISTICS_TYPE,
    DXGK_ENGINE_TYPE_3D, KMTQAITYPE_NODEMETADATA,
};
use windows::Win32::Foundation::LUID;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

const MAX_NODES: usize = 8;
const MAX_SEGMENTS: usize = 8;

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
    /// Node ordinals of the DXGK 3D engine(s) (the only nodes that are polled).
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
    pub fn set_adapter(&mut self, adapter: Option<(LUID, String)>) {
        self.reset();
        self.present = false;
        self.node_count = 0;
        self.dedicated_count = 0;
        self.state = GpuState::default();
        self.name.clear();

        let (luid, name) = match adapter {
            Some(a) => a,
            None => return,
        };
        self.luid = luid;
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
        self.discover_3d_nodes(total_nodes);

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

    /// One-time: ask the adapter which nodes are DXGK 3D engines (fallback: node 0).
    fn discover_3d_nodes(&mut self, total_nodes: usize) {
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
                        pPrivateDriverData: &mut md as *mut _ as *mut core::ffi::c_void,
                        PrivateDriverDataSize: std::mem::size_of::<D3DKMT_NODEMETADATA>() as u32,
                    };
                    if D3DKMTQueryAdapterInfo(&mut q).0 >= 0 {
                        let node_data = md.NodeData; // packed struct: copy before reading
                        let engine = node_data.EngineType.0;
                        if engine == DXGK_ENGINE_TYPE_3D.0 && self.node_count < MAX_NODES
                        {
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

    /// Forget the previous counters (call when sampling was paused so the first
    /// delta after resume is never averaged over a long gap).
    pub fn reset(&mut self) {
        self.have_prev = false;
        self.state.valid = false;
    }

    #[inline]
    fn query(&mut self, ty: D3DKMT_QUERYSTATISTICS_TYPE, id: u32) -> bool {
        self.q.Type = ty;
        self.q.AdapterLuid = self.luid;
        // `NodeId` and `SegmentId` share the same offset in the input union.
        self.q.Anonymous.QueryNode.NodeId = id;
        unsafe { D3DKMTQueryStatistics(&*self.q).0 >= 0 }
    }

    /// `awake` must come from the D0 power-state check; when false nothing is queried.
    pub fn sample(&mut self, awake: bool, want_vram: bool) {
        if !self.present {
            return;
        }
        if !awake {
            self.state.sleeping = true;
            self.state.valid = false;
            self.state.vram_valid = false;
            self.have_prev = false;
            return;
        }
        self.state.sleeping = false;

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
