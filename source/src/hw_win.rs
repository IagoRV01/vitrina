//! Every GPU and drive of a Windows PC.
//!
//! GPUs come from the graphics kernel (D3DKMT), the source Task Manager uses: it covers NVIDIA,
//! AMD and Intel alike, with load, memory and temperature, and needs no vendor library.
use crate::data::{Disk, Gpu};
use std::time::Instant;
use windows_sys::Wdk::Graphics::Direct3D::*;
use windows_sys::Win32::Foundation::LUID;

const GB: f32 = 1024.0 * 1024.0 * 1024.0;

struct Dev {
    handle: u32,
    luid: LUID,
    name: String,
    vram: f32,
    /// running time of each engine (100 ns units) at `at`
    prev: Vec<i64>,
    at: Instant,
}

impl Drop for Dev {
    fn drop(&mut self) {
        close(self.handle);
    }
}

fn close(handle: u32) {
    let c = D3DKMT_CLOSEADAPTER { hAdapter: handle };
    unsafe { D3DKMTCloseAdapter(&c) };
}

/// One D3DKMTQueryAdapterInfo answer; `v` holds the input too, for the queries that have one.
fn info<T>(handle: u32, kind: KMTQUERYADAPTERINFOTYPE, mut v: T) -> Option<T> {
    let mut q = D3DKMT_QUERYADAPTERINFO {
        hAdapter: handle,
        Type: kind,
        pPrivateDriverData: &mut v as *mut T as *mut _,
        PrivateDriverDataSize: std::mem::size_of::<T>() as u32,
    };
    (unsafe { D3DKMTQueryAdapterInfo(&mut q) } >= 0).then_some(v)
}

fn stats(luid: LUID, kind: D3DKMT_QUERYSTATISTICS_TYPE, index: u32) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
    let mut q: D3DKMT_QUERYSTATISTICS = unsafe { std::mem::zeroed() };
    q.Type = kind;
    q.AdapterLuid = luid;
    // segments and nodes take their index in the same place
    q.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: index };
    // the kernel writes the answer into the same structure
    (unsafe { D3DKMTQueryStatistics(&mut q as *mut _ as *const _) } >= 0).then_some(q.QueryResult)
}

/// (segments, engines)
fn counts(luid: LUID) -> (u32, u32) {
    stats(luid, D3DKMT_QUERYSTATISTICS_ADAPTER, 0)
        .map(|r| unsafe { (r.AdapterInformation.NbSegments, r.AdapterInformation.NodeCount) })
        .unwrap_or((0, 0))
}

fn engines(luid: LUID) -> Vec<i64> {
    (0..counts(luid).1)
        .map(|n| stats(luid, D3DKMT_QUERYSTATISTICS_NODE, n).map(|r| unsafe { r.NodeInformation.GlobalInformation.RunningTime }).unwrap_or(0))
        .collect()
}

/// Dedicated memory in use, GB.
fn vram_used(luid: LUID) -> f32 {
    (0..counts(luid).0)
        .filter_map(|n| stats(luid, D3DKMT_QUERYSTATISTICS_SEGMENT, n))
        .map(|r| unsafe { r.SegmentInformation })
        .filter(|s| s.Aperture == 0)
        .map(|s| s.BytesResident as f32 / GB)
        .sum()
}

impl Dev {
    fn sample(&mut self) -> Gpu {
        let (cur, at) = (engines(self.luid), Instant::now());
        let dt = at.duration_since(self.at).as_nanos() as f32 / 100.0;
        // like Task Manager: the busiest engine is the load of the GPU
        let load = (cur.len() == self.prev.len() && !cur.is_empty() && dt > 0.0)
            .then(|| cur.iter().zip(&self.prev).map(|(c, p)| (c - p).max(0) as f32 / dt).fold(0.0, f32::max).min(1.0));
        (self.prev, self.at) = (cur, at);
        let perf: D3DKMT_ADAPTER_PERFDATA = unsafe { std::mem::zeroed() };
        let temp = info(self.handle, KMTQAITYPE_ADAPTERPERFDATA, perf).map(|p| p.Temperature as f32 / 10.0);
        Gpu {
            name: self.name.clone(),
            load,
            temp: temp.filter(|t| (1.0..150.0).contains(t)),
            vram_used: vram_used(self.luid),
            vram_total: self.vram,
        }
    }
}

pub struct Gpus {
    devs: Vec<Dev>,
}

impl Gpus {
    pub fn new() -> Gpus {
        let mut g = Gpus { devs: Vec::new() };
        g.rescan();
        g
    }

    /// Looks for GPUs again: an external one was plugged in, or a driver restarted.
    pub fn rescan(&mut self) {
        let found = scan();
        let ids = |v: &[Dev]| v.iter().map(|d| (d.luid.HighPart, d.luid.LowPart)).collect::<Vec<_>>();
        if ids(&found) != ids(&self.devs) {
            self.devs = found;
        }
    }

    pub fn sample(&mut self) -> Vec<Gpu> {
        self.devs.iter_mut().map(|d| d.sample()).collect()
    }
}

fn scan() -> Vec<Dev> {
    let mut e = D3DKMT_ENUMADAPTERS2 { NumAdapters: 0, pAdapters: std::ptr::null_mut() };
    if unsafe { D3DKMTEnumAdapters2(&mut e) } < 0 || e.NumAdapters == 0 {
        return Vec::new();
    }
    let mut list: Vec<D3DKMT_ADAPTERINFO> = vec![unsafe { std::mem::zeroed() }; e.NumAdapters as usize];
    e.pAdapters = list.as_mut_ptr();
    if unsafe { D3DKMTEnumAdapters2(&mut e) } < 0 {
        return Vec::new();
    }
    list.truncate(e.NumAdapters as usize);
    let mut out: Vec<Dev> = Vec::new();
    let mut seen: Vec<(u32, u32, u32)> = Vec::new();
    for a in list {
        // every listed adapter comes opened; Dev closes the ones that are kept
        let kind = info(a.hAdapter, KMTQAITYPE_ADAPTERTYPE, 0u32).unwrap_or(0);
        const RENDER: u32 = 1;
        const SOFTWARE: u32 = 1 << 2;
        const INDIRECT: u32 = 1 << 6;
        // virtual displays (Parsec, SuperDisplay…) borrow a real GPU: same PCI address
        let addr = info(a.hAdapter, KMTQAITYPE_ADAPTERADDRESS, unsafe { std::mem::zeroed::<D3DKMT_ADAPTERADDRESS>() })
            .map(|p| (p.BusNumber, p.DeviceNumber, p.FunctionNumber));
        let repeated = addr.map(|p| p.0 != u32::MAX && seen.contains(&p)).unwrap_or(false);
        if kind & RENDER == 0 || kind & (SOFTWARE | INDIRECT) != 0 || repeated {
            close(a.hAdapter);
            continue;
        }
        seen.extend(addr);
        let reg = info(a.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO, unsafe { std::mem::zeroed::<D3DKMT_ADAPTERREGISTRYINFO>() });
        let name = reg.map(|r| text(&r.AdapterString)).unwrap_or_default();
        let seg = info(a.hAdapter, KMTQAITYPE_GETSEGMENTSIZE, unsafe { std::mem::zeroed::<D3DKMT_SEGMENTSIZEINFO>() });
        out.push(Dev {
            handle: a.hAdapter,
            luid: a.AdapterLuid,
            name,
            vram: seg.map(|s| s.DedicatedVideoMemorySize as f32 / GB).unwrap_or(0.0),
            prev: engines(a.AdapterLuid),
            at: Instant::now(),
        });
    }
    // the main card first; the order never changes while the hardware is the same
    out.sort_by(|a, b| b.vram.total_cmp(&a.vram).then((a.luid.HighPart, a.luid.LowPart).cmp(&(b.luid.HighPart, b.luid.LowPart))));
    out
}

fn text(w: &[u16]) -> String {
    let n = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n]).trim().to_string()
}

/// Every local drive with something in it: fixed ones first, then removable ones.
pub fn disks() -> Vec<Disk> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
    use windows_sys::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS};
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    // an empty card reader must not open a "there is no disk in the drive" dialog
    unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, std::ptr::null_mut()) };
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for want in [FIXED, REMOVABLE] {
        for i in (0..26).filter(|i| mask & (1 << i) != 0) {
            let letter = (b'A' + i as u8) as char;
            let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
            if unsafe { GetDriveTypeW(root.as_ptr()) } != want {
                continue;
            }
            let (mut total, mut free) = (0u64, 0u64);
            if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), &mut total, &mut free) } != 0 && total > 0 {
                out.push(Disk { name: format!("{letter}:"), used: (total - free) as f32 / GB, total: total as f32 / GB });
            }
        }
    }
    out
}

pub fn cpu_name() -> String {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (k, v) = (w(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"), w("ProcessorNameString"));
    let mut buf = [0u16; 128];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut len) };
    if r == 0 { text(&buf) } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test this_pc -- --nocapture` prints what this computer has, to compare with
    /// Task Manager or nvidia-smi.
    #[test]
    fn this_pc() {
        println!("{} · {:?}", cpu_name(), disks());
        let mut g = Gpus::new();
        g.rescan();
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let t = Instant::now();
            let v = g.sample();
            let took = t.elapsed();
            for d in &v {
                assert!(d.load.unwrap_or(0.0) <= 1.0 && !d.name.is_empty());
                println!("{d:?}");
            }
            println!("{took:?}");
        }
    }
}
