//! Every GPU and drive of a Linux PC, from /sys and /proc. GPUs: amdgpu, i915/xe, nouveau… through
//! sysfs and the DRM fdinfo of each process (like nvtop); NVIDIA's own driver through NVML.
//!
//! The parsing takes the root folder as a parameter so the tests can feed it made-up machines;
//! it also builds on Windows for that reason.
use crate::data::Gpu;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const GB: f32 = 1024.0 * 1024.0 * 1024.0;

fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn num(p: impl AsRef<Path>) -> Option<f32> {
    read(p)?.parse().ok()
}

/// A graphics card as the kernel lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    dev: PathBuf,
    driver: String,
    /// PCI address ("0000:03:00.0"); empty on ARM boards
    slot: String,
    name: String,
}

pub fn cards(root: &Path) -> Vec<Card> {
    let mut nums: Vec<(u32, PathBuf)> = std::fs::read_dir(root.join("sys/class/drm"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.strip_prefix("card")?.parse().ok()?, e.path().join("device"))))
        .collect();
    nums.sort();
    let mut out: Vec<Card> = Vec::new();
    for (_, dev) in nums {
        // display-only devices (simpledrm, USB docks, virtual screens) have no render node
        let renders = std::fs::read_dir(dev.join("drm")).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("renderD"));
        if !renders {
            continue;
        }
        let ue = read(dev.join("uevent")).unwrap_or_default();
        let get = |k: &str| ue.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
        let (driver, slot, id) = (get("DRIVER"), get("PCI_SLOT_NAME"), get("PCI_ID"));
        if !slot.is_empty() && out.iter().any(|c| c.slot == slot) {
            continue;
        }
        let name = pci_name(root, &id).unwrap_or_else(|| {
            match id.split(':').next().unwrap_or("") {
                "1002" => "AMD Radeon",
                "10DE" => "NVIDIA",
                "8086" => "Intel Graphics",
                _ => driver.as_str(),
            }
            .to_string()
        });
        out.push(Card { dev, driver, slot, name });
    }
    out
}

/// "Navi 21 [Radeon RX 6800/6800 XT / 6900 XT]" → "Radeon RX 6800/6800 XT / 6900 XT".
fn pci_name(root: &Path, id: &str) -> Option<String> {
    let (ven, dev) = id.split_once(':')?;
    let (ven, dev) = (ven.to_lowercase(), dev.to_lowercase());
    let db = ["usr/share/hwdata/pci.ids", "usr/share/misc/pci.ids"].iter().find_map(|p| std::fs::read(root.join(p)).ok())?;
    let db = String::from_utf8_lossy(&db);
    let mut inside = false;
    for l in db.lines() {
        if l.starts_with('#') || l.starts_with("\t\t") {
            continue;
        }
        if let Some(d) = l.strip_prefix('\t') {
            if inside && d.starts_with(&dev) {
                let n = d[dev.len()..].trim();
                let short = n.split_once('[').and_then(|(_, r)| r.split_once(']')).map(|(a, _)| a);
                return Some(short.unwrap_or(n).to_string());
            }
        } else {
            if inside {
                return None;
            }
            inside = l.starts_with(&ven);
        }
    }
    None
}

/// What a process has used of a GPU: busy ns per engine, or cycles (busy, elapsed) on Intel xe.
#[derive(Clone, Debug, Default)]
struct Usage {
    ns: HashMap<String, u64>,
    cycles: HashMap<String, (u64, u64)>,
}

/// One fdinfo file → (GPU: its PCI address, or its driver; client; usage).
fn fdinfo(s: &str) -> Option<(String, String, Usage)> {
    let (mut pdev, mut driver, mut client, mut u) = (None, None, None, Usage::default());
    let int = |v: &str| v.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
    for l in s.lines() {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        match k {
            "drm-pdev" => pdev = Some(v.to_string()),
            "drm-driver" => driver = Some(v.to_string()),
            "drm-client-id" => client = Some(v.to_string()),
            _ => {
                if k.starts_with("drm-engine-capacity-") {
                    continue;
                }
                if let (Some(e), Some(n)) = (k.strip_prefix("drm-engine-"), int(v)) {
                    u.ns.insert(e.into(), n);
                } else if let (Some(e), Some(n)) = (k.strip_prefix("drm-cycles-"), int(v)) {
                    u.cycles.entry(e.into()).or_default().0 = n;
                } else if let (Some(e), Some(n)) = (k.strip_prefix("drm-total-cycles-"), int(v)) {
                    u.cycles.entry(e.into()).or_default().1 = n;
                }
            }
        }
    }
    Some((pdev.or(driver)?, client?, u))
}

type Clients = HashMap<(String, String), Usage>;

/// Load of each GPU between two readings: the busiest engine, adding up every process.
fn loads(prev: &Clients, cur: &Clients, dt_ns: f64) -> HashMap<String, f32> {
    let mut ns: HashMap<(&str, &str), u64> = HashMap::new();
    let mut cy: HashMap<(&str, &str), (u64, u64)> = HashMap::new();
    let mut out: HashMap<String, f32> = HashMap::new();
    for (key, u) in cur {
        out.entry(key.0.clone()).or_insert(0.0);
        let Some(p) = prev.get(key) else { continue };
        for (e, v) in &u.ns {
            *ns.entry((&key.0, e)).or_default() += v.saturating_sub(p.ns.get(e).copied().unwrap_or(*v));
        }
        for (e, (busy, total)) in &u.cycles {
            let (b0, t0) = p.cycles.get(e).copied().unwrap_or((*busy, *total));
            let c = cy.entry((&key.0, e)).or_default();
            c.0 += busy.saturating_sub(b0);
            // the elapsed cycles are the same clock for everybody
            c.1 = c.1.max(total.saturating_sub(t0));
        }
    }
    let mut max = |gpu: &str, v: f64| {
        let o = out.entry(gpu.to_string()).or_insert(0.0);
        *o = o.max(v.clamp(0.0, 1.0) as f32);
    };
    for ((g, _), v) in ns {
        if dt_ns > 0.0 {
            max(g, v as f64 / dt_ns);
        }
    }
    for ((g, _), (b, t)) in cy {
        if t > 0 {
            max(g, b as f64 / t as f64);
        }
    }
    out
}

#[derive(Default)]
struct FdInfo {
    files: Vec<PathBuf>,
    scanned: Option<Instant>,
    last: Option<(Instant, Clients)>,
}

impl FdInfo {
    fn scan(&mut self, root: &Path) {
        self.files.clear();
        for e in std::fs::read_dir(root.join("proc")).into_iter().flatten().flatten() {
            if !e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            for f in std::fs::read_dir(e.path().join("fd")).into_iter().flatten().flatten() {
                if std::fs::read_link(f.path()).map(|t| t.to_string_lossy().starts_with("/dev/dri/")).unwrap_or(false) {
                    self.files.push(e.path().join("fdinfo").join(f.file_name()));
                }
            }
        }
        self.scanned = Some(Instant::now());
    }

    fn sample(&mut self, root: &Path) -> HashMap<String, f32> {
        if self.scanned.map(|t| t.elapsed() > Duration::from_secs(10)).unwrap_or(true) {
            self.scan(root);
        }
        let cur: Clients = self.files.iter().filter_map(|p| fdinfo(&read(p)?)).map(|(g, c, u)| ((g, c), u)).collect();
        let now = Instant::now();
        let out = self.last.as_ref().map(|(t, prev)| loads(prev, &cur, now.duration_since(*t).as_nanos() as f64)).unwrap_or_default();
        self.last = Some((now, cur));
        out
    }
}

/// NVIDIA Management Library, loaded at run time (ships with NVIDIA's own driver).
struct Nvml {
    lib: libloading::Library,
    /// PCI address → device
    devs: Vec<(String, usize)>,
}

type Handle = *mut std::ffi::c_void;

#[repr(C)]
struct NvPci {
    legacy: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    ids: [u32; 2],
    bus_id: [u8; 32],
}

impl Nvml {
    fn load() -> Option<Nvml> {
        unsafe {
            let lib = libloading::Library::new("libnvidia-ml.so.1").ok()?;
            let (mut n, mut devs) = (0u32, Vec::new());
            {
                let init = lib.get::<unsafe extern "C" fn() -> i32>(b"nvmlInit_v2\0").ok()?;
                let count = lib.get::<unsafe extern "C" fn(*mut u32) -> i32>(b"nvmlDeviceGetCount_v2\0").ok()?;
                let handle = lib.get::<unsafe extern "C" fn(u32, *mut Handle) -> i32>(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
                let pci = lib.get::<unsafe extern "C" fn(Handle, *mut NvPci) -> i32>(b"nvmlDeviceGetPciInfo_v3\0").ok()?;
                if init() != 0 || count(&mut n) != 0 {
                    return None;
                }
                for i in 0..n {
                    let mut h: Handle = std::ptr::null_mut();
                    let mut p: NvPci = std::mem::zeroed();
                    if handle(i, &mut h) == 0 && pci(h, &mut p) == 0 {
                        devs.push((format!("{:04x}:{:02x}:{:02x}.0", p.domain, p.bus, p.device), h as usize));
                    }
                }
            }
            Some(Nvml { lib, devs })
        }
    }

    fn sample(&self, h: usize, g: &mut Gpu) {
        let h = h as Handle;
        unsafe {
            let mut u = [0u32; 2];
            if let Ok(f) = self.lib.get::<unsafe extern "C" fn(Handle, *mut [u32; 2]) -> i32>(b"nvmlDeviceGetUtilizationRates\0") {
                if f(h, &mut u) == 0 {
                    g.load = Some(u[0] as f32 / 100.0);
                }
            }
            let mut t = 0u32;
            if let Ok(f) = self.lib.get::<unsafe extern "C" fn(Handle, u32, *mut u32) -> i32>(b"nvmlDeviceGetTemperature\0") {
                if f(h, 0, &mut t) == 0 {
                    g.temp = Some(t as f32);
                }
            }
            // total, free, used
            let mut m = [0u64; 3];
            if let Ok(f) = self.lib.get::<unsafe extern "C" fn(Handle, *mut [u64; 3]) -> i32>(b"nvmlDeviceGetMemoryInfo\0") {
                if f(h, &mut m) == 0 {
                    (g.vram_total, g.vram_used) = (m[0] as f32 / GB, m[2] as f32 / GB);
                }
            }
            let mut b = [0u8; 96];
            if let Ok(f) = self.lib.get::<unsafe extern "C" fn(Handle, *mut u8, u32) -> i32>(b"nvmlDeviceGetName\0") {
                if f(h, b.as_mut_ptr(), b.len() as u32) == 0 {
                    let n = b.iter().position(|c| *c == 0).unwrap_or(b.len());
                    g.name = String::from_utf8_lossy(&b[..n]).into_owned();
                }
            }
        }
    }
}

pub struct Gpus {
    root: PathBuf,
    cards: Vec<Card>,
    fd: FdInfo,
    /// None = not tried yet
    nvml: Option<Option<Nvml>>,
}

impl Gpus {
    pub fn new() -> Gpus {
        Gpus::at(Path::new("/"))
    }
    fn at(root: &Path) -> Gpus {
        Gpus { root: root.into(), cards: cards(root), fd: FdInfo::default(), nvml: None }
    }
    /// Looks for GPUs again: an external one was plugged in, or a driver was loaded late.
    pub fn rescan(&mut self) {
        let c = cards(&self.root);
        if c != self.cards {
            self.cards = c;
            self.nvml = None;
        }
    }

    pub fn sample(&mut self) -> Vec<Gpu> {
        let mut out: Vec<(Gpu, &Card)> = Vec::new();
        let mut need_fd = false;
        for c in &self.cards {
            let mut g = Gpu { name: c.name.clone(), ..Default::default() };
            // a laptop's second GPU that is switched off: reading it would wake it up
            if read(c.dev.join("power/runtime_status")).as_deref() == Some("suspended") {
                g.load = Some(0.0);
                out.push((g, c));
                continue;
            }
            if c.driver == "nvidia" {
                if let Some(n) = self.nvml.get_or_insert_with(Nvml::load) {
                    if let Some((_, h)) = n.devs.iter().find(|(s, _)| s.eq_ignore_ascii_case(&c.slot)) {
                        n.sample(*h, &mut g);
                    }
                }
            } else {
                g.load = num(c.dev.join("gpu_busy_percent")).map(|v| (v / 100.0).clamp(0.0, 1.0));
                need_fd |= g.load.is_none();
                let gb = |f: &str| num(c.dev.join(f)).map(|v| v / GB).unwrap_or(0.0);
                (g.vram_used, g.vram_total) = (gb("mem_info_vram_used"), gb("mem_info_vram_total"));
                g.temp = std::fs::read_dir(c.dev.join("hwmon")).into_iter().flatten().flatten().find_map(|e| num(e.path().join("temp1_input"))).map(|t| t / 1000.0);
            }
            out.push((g, c));
        }
        if need_fd {
            let l = self.fd.sample(&self.root);
            for (g, c) in out.iter_mut().filter(|(g, c)| g.load.is_none() && c.driver != "nvidia") {
                g.load = l.get(&c.slot).or_else(|| l.get(&c.driver)).copied().or(Some(0.0));
            }
        }
        let mut v: Vec<Gpu> = out.into_iter().map(|(g, _)| g).collect();
        // the main card first (stable: equal cards keep the kernel's order)
        v.sort_by(|a, b| (b.vram_total.round() as i32).cmp(&(a.vram_total.round() as i32)));
        v
    }
}

/// Real drives in /proc/mounts, each once: (name to show, mount point).
pub fn drives(mounts: &str) -> Vec<(String, String)> {
    const SYSTEM: [&str; 6] = ["/", "/sysroot", "/usr", "/var", "/etc", "/home"];
    let mut found: Vec<(&str, String)> = Vec::new();
    for l in mounts.lines() {
        let mut it = l.split(' ');
        let (Some(dev), Some(at)) = (it.next(), it.next()) else { continue };
        // spaces come as \040
        let at = at.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\");
        let zfs = it.next() == Some("zfs");
        let hidden = ["/boot", "/efi", "/snap/", "/var/lib/", "/var/snap/", "/run/", "/ostree"].iter().any(|p| at.starts_with(p)) && !at.starts_with("/run/media/");
        if !(dev.starts_with("/dev/") || zfs) || dev.starts_with("/dev/loop") || dev.starts_with("/dev/sr") || hidden {
            continue;
        }
        // datasets of one pool share its space
        let dev = if zfs { dev.split('/').next().unwrap_or(dev) } else { dev };
        // the same partition mounted in several places (subvolumes, bind mounts): the best name
        let rank = |m: &str| SYSTEM.iter().position(|s| *s == m).unwrap_or(SYSTEM.len() + m.len());
        match found.iter_mut().find(|(d, _)| *d == dev) {
            Some((_, old)) if rank(&at) < rank(old) => *old = at,
            Some(_) => {}
            None => found.push((dev, at)),
        }
    }
    let mut v: Vec<(String, String)> = found
        .into_iter()
        .map(|(_, at)| {
            let name = match at.as_str() {
                "/" | "/sysroot" | "/usr" | "/var" | "/etc" => "Sistema".to_string(),
                m => m.trim_end_matches('/').rsplit('/').next().unwrap_or(m).to_string(),
            };
            (name, at)
        })
        .collect();
    v.sort_by_key(|(n, _)| n != "Sistema");
    v
}

#[cfg(target_os = "linux")]
pub fn disks() -> Vec<crate::data::Disk> {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    drives(&mounts)
        .into_iter()
        .filter_map(|(name, at)| {
            let c = std::ffi::CString::new(at).ok()?;
            let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
                return None;
            }
            let unit = s.f_frsize as f32 / GB;
            let (total, free) = (s.f_blocks as f32 * unit, s.f_bfree as f32 * unit);
            (total >= 1.0).then(|| crate::data::Disk { name, used: total - free, total })
        })
        .collect()
}

pub fn cpu_name() -> String {
    let s = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix("model name")?.split_once(':')).map(|(_, v)| v.trim().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pc(PathBuf);
    impl Pc {
        fn new(name: &str) -> Pc {
            let p = std::env::temp_dir().join(format!("vitrina-pc-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            Pc(p)
        }
        fn put(&self, f: &str, s: &str) -> &Pc {
            let p = self.0.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
            self
        }
        fn card(&self, n: u32, uevent: &str, render: bool) -> &Pc {
            self.put(&format!("sys/class/drm/card{n}/device/uevent"), uevent);
            // connectors sit next to the cards
            self.put(&format!("sys/class/drm/card{n}-DP-1/status"), "connected");
            if render {
                self.put(&format!("sys/class/drm/card{n}/device/drm/renderD{}/dev", 128 + n), "");
            }
            self
        }
    }
    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const IDS: &str = "# list\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t73bf  Navi 21 [Radeon RX 6800/6800 XT / 6900 XT]\n\t\t1002 0e3a  Radeon RX 6900 XT\n\t164e  Raphael\n8086  Intel Corporation\n\t73bf  Otra\n";

    #[test]
    fn two_amd_gpus_and_a_virtual_screen() {
        let pc = Pc::new("amd");
        pc.put("usr/share/hwdata/pci.ids", IDS)
            .card(0, "DRIVER=amdgpu\nPCI_ID=1002:164E\nPCI_SLOT_NAME=0000:10:00.0", true)
            .card(1, "DRIVER=amdgpu\nPCI_ID=1002:73BF\nPCI_SLOT_NAME=0000:03:00.0", true)
            .card(2, "DRIVER=simple-framebuffer", false)
            .put("sys/class/drm/card0/device/gpu_busy_percent", "3\n")
            .put("sys/class/drm/card0/device/mem_info_vram_total", "536870912\n")
            .put("sys/class/drm/card1/device/gpu_busy_percent", "87\n")
            .put("sys/class/drm/card1/device/mem_info_vram_total", "17163091968\n")
            .put("sys/class/drm/card1/device/mem_info_vram_used", "8589934592\n")
            .put("sys/class/drm/card1/device/hwmon/hwmon4/temp1_input", "61000\n");
        let g = Gpus::at(&pc.0).sample();
        assert_eq!(g.len(), 2);
        // the big one first, whatever the kernel's order
        assert_eq!((g[0].name.as_str(), g[0].load, g[0].temp), ("Radeon RX 6800/6800 XT / 6900 XT", Some(0.87), Some(61.0)));
        assert_eq!((g[0].vram_total.round(), g[0].vram_used), (16.0, 8.0));
        assert_eq!((g[1].name.as_str(), g[1].load, g[1].temp), ("Raphael", Some(0.03), None));
    }

    #[test]
    fn sleeping_laptop_gpu_is_listed_but_not_woken() {
        let pc = Pc::new("laptop");
        pc.card(0, "DRIVER=i915\nPCI_ID=8086:A7A0\nPCI_SLOT_NAME=0000:00:02.0", true)
            .card(1, "DRIVER=nvidia\nPCI_ID=10DE:2D04\nPCI_SLOT_NAME=0000:01:00.0", true)
            .put("sys/class/drm/card1/device/power/runtime_status", "suspended\n");
        let mut s = Gpus::at(&pc.0);
        let g = s.sample();
        assert_eq!(g.iter().map(|g| (g.name.as_str(), g.load)).collect::<Vec<_>>(), [("Intel Graphics", Some(0.0)), ("NVIDIA", Some(0.0))]);
        assert!(s.nvml.is_none());
        // an external GPU is plugged in
        pc.card(2, "DRIVER=amdgpu\nPCI_ID=1002:73BF\nPCI_SLOT_NAME=0000:05:00.0", true);
        s.rescan();
        assert_eq!(s.sample().len(), 3);
    }

    #[test]
    fn load_from_fdinfo() {
        let read = |a: u64, b: u64, x: (u64, u64)| -> Clients {
            [
                format!("pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t7\ndrm-pdev:\t0000:03:00.0\ndrm-engine-gfx:\t{a} ns\ndrm-engine-enc:\t5 ns\n"),
                format!("drm-driver:\tamdgpu\ndrm-client-id:\t8\ndrm-pdev:\t0000:03:00.0\ndrm-engine-gfx:\t{b} ns\ndrm-engine-capacity-gfx:\t1\n"),
                format!("drm-driver:\txe\ndrm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\ndrm-cycles-rcs:\t{}\ndrm-total-cycles-rcs:\t{}\n", x.0, x.1),
                "drm-driver:\tv3d\ndrm-client-id:\t1\ndrm-engine-render:\t9 ns\n".into(),
            ]
            .iter()
            .filter_map(|s| fdinfo(s))
            .map(|(g, c, u)| ((g, c), u))
            .collect()
        };
        let l = loads(&read(1000, 5000, (10, 1000)), &read(1300, 5200, (260, 2000)), 1000.0);
        assert!((l["0000:03:00.0"] - 0.5).abs() < 1e-5);
        assert!((l["0000:00:02.0"] - 0.25).abs() < 1e-5);
        assert_eq!(l["v3d"], 0.0);
        assert!(fdinfo("pos:\t0\nflags:\t02\n").is_none());
    }

    #[test]
    fn drives_once_each() {
        let m = "sysfs /sys sysfs rw 0 0\n/dev/nvme0n1p3 /sysroot btrfs ro 0 0\n/dev/nvme0n1p3 /var btrfs rw 0 0\n/dev/nvme0n1p3 /var/home btrfs rw 0 0\n/dev/nvme0n1p2 /boot ext4 rw 0 0\n/dev/nvme0n1p1 /boot/efi vfat rw 0 0\n/dev/loop3 /snap/core/1 squashfs ro 0 0\n/dev/sda1 /run/media/ana/Mis\\040juegos ext4 rw 0 0\ntank/home /tank/home zfs rw 0 0\ntank /tank zfs rw 0 0\n/dev/sdb1 /mnt/datos ext4 rw 0 0\n";
        let v = drives(m);
        assert_eq!(v.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Sistema", "Mis juegos", "tank", "datos"]);
        assert_eq!(v[0].1, "/sysroot");
    }
}
