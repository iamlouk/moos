//! dtb.rs — the synthesized FDT blob for the emulated machine. This is the
//! ONLY thing that differs from a QEMU boot of the same kernel binary:
//! QEMU supplies its virt DTB (pl011 uart, virtio-mmio transports); the
//! host runner supplies this one (host-console on stdin/stdout + hostfs,
//! or a virtio-mmio 9p transport with --9p). RAM sits at the host-mappable
//! base (macOS arm64: MAP_FIXED only >= 1 TiB); device MMIO stays at the low
//! QEMU-virt addresses, unmapped on the host, so guest accesses fault into
//! the emulated devices.

/// The machine geometry, mirroring host-bm.hh (queried via FFI so the two
/// sides cannot drift).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Machine {
    pub ram_base: u64,
    pub ram_size: u64,
    pub gicd_base: u64,
    pub gicr_base: u64,
    pub console_base: u64,
    pub hostfs_base: u64,
    pub virtio_base: u64,
    pub console_irq: u32,
    pub virtio_irq: u32,
    pub ram_link_base: u64,
}

extern "C" {
    fn moos_host_bm_machine() -> Machine;
    fn moos_host_bm_user_window(base: *mut u64, size: *mut u64) -> i32;
}

pub fn machine() -> Machine {
    unsafe { moos_host_bm_machine() }
}

/// The user VA window the runner reserved for guest user pages (probed above
/// macOS's 4 GiB __PAGEZERO by host-user.cc). Fails when no candidate range
/// was mappable, which is a hard error: user ELFs could not run at all.
pub fn user_window() -> Result<(u64, u64), String> {
    let (mut base, mut size) = (0u64, 0u64);
    if unsafe { moos_host_bm_user_window(&mut base, &mut size) } == 0 {
        return Err("no mapable user VA window".into());
    }
    Ok((base, size))
}

const FDT_MAGIC: u32 = 0xd00dfeed;
const FDT_BEGIN_NODE: u32 = 1;
const FDT_END_NODE: u32 = 2;
const FDT_PROP: u32 = 3;
const FDT_END: u32 = 9;
const FDT_VERSION: u32 = 17;
const FDT_LAST_COMP_VERSION: u32 = 16;
/// Fixed header size then one 16-byte empty memory-reservation entry.
const FDT_HEADER_LEN: u32 = 40;
const FDT_MEM_RSV_ENTRY_LEN: u32 = 16;

/// GIC interrupt specifier: <type, number, flags> with SPI numbers after the
/// 32 PPIs and level-high triggering.
const GIC_SPI_BASE: u32 = 32;
const GIC_LEVEL_HIGH: u32 = 4;

/// Emulated device MMIO window sizes; mirrors host-bm.hh, which dispatches
/// on them (they cannot be shared across the two languages).
const GICD_SIZE: u64 = 0x10000;
const GICR_STRIDE: u64 = 0x20000; // per-hart redistributor frame
const HARTS: u64 = 8; // HOSTBM_MAX_HARTS
const GICR_SIZE: u64 = GICR_STRIDE * HARTS;
const HOSTDEV_REG_SIZE: u64 = 0x1000; // host-console / hostfs
const VIRTIO_MMIO_REG_SIZE: u64 = 0x200;
const CONSOLE_CLOCK_HZ: u32 = 24_000_000;

/// One `interrupts` specifier for an SPI line.
fn gic_spi(irq: u32) -> [u32; 3] {
    [0, irq - GIC_SPI_BASE, GIC_LEVEL_HIGH]
}

/// Minimal FDT builder (big-endian), same shape the hosted runner used.
pub struct DtbBuilder {
    strings: Vec<u8>,
    string_off: Vec<(String, u32)>,
    strukt: Vec<u8>,
}

impl Default for DtbBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl DtbBuilder {
    pub fn new() -> Self {
        DtbBuilder {
            strings: Vec::new(),
            string_off: Vec::new(),
            strukt: Vec::new(),
        }
    }

    fn string_off(&mut self, s: &str) -> u32 {
        if let Some((_, off)) = self.string_off.iter().find(|(n, _)| n == s) {
            return *off;
        }
        let off = self.strings.len() as u32;
        self.strings.extend_from_slice(s.as_bytes());
        self.strings.push(0);
        self.string_off.push((s.to_string(), off));
        off
    }

    fn tok(&mut self, t: u32) {
        self.strukt.extend_from_slice(&t.to_be_bytes());
    }

    fn pad4(&mut self) {
        while !self.strukt.len().is_multiple_of(4) {
            self.strukt.push(0);
        }
    }

    pub fn begin_node(&mut self, name: &str) {
        self.tok(FDT_BEGIN_NODE);
        self.strukt.extend_from_slice(name.as_bytes());
        self.strukt.push(0);
        self.pad4();
    }

    pub fn end_node(&mut self) {
        self.tok(FDT_END_NODE);
    }

    pub fn prop(&mut self, name: &str, data: &[u8]) {
        let name_off = self.string_off(name);
        self.tok(FDT_PROP);
        self.strukt
            .extend_from_slice(&(data.len() as u32).to_be_bytes());
        self.strukt.extend_from_slice(&name_off.to_be_bytes());
        self.strukt.extend_from_slice(data);
        self.pad4();
    }

    pub fn prop_str(&mut self, name: &str, value: &str) {
        let mut v = value.as_bytes().to_vec();
        v.push(0);
        self.prop(name, &v);
    }

    pub fn prop_u32(&mut self, name: &str, v: u32) {
        self.prop(name, &v.to_be_bytes());
    }

    /// `reg`-style prop: each u64 value becomes two big-endian u32 cells
    /// (hi, lo) — #address-cells = 2
    fn prop_reg(&mut self, name: &str, cells: &[u64]) {
        let mut v = Vec::with_capacity(cells.len() * 8);
        for c in cells {
            v.extend_from_slice(&((c >> 32) as u32).to_be_bytes());
            v.extend_from_slice(&(*c as u32).to_be_bytes());
        }
        self.prop(name, &v);
    }

    /// plain u32 cell list (e.g. `interrupts` = <type num flags>)
    fn prop_cells(&mut self, name: &str, cells: &[u32]) {
        let mut v = Vec::with_capacity(cells.len() * 4);
        for c in cells {
            v.extend_from_slice(&c.to_be_bytes());
        }
        self.prop(name, &v);
    }

    /// Finish into a complete FDT blob for the emulated machine.
    /// `cpus` = emulated hart count, `use_9p` selects the virtio-9p transport
    /// instead of the direct hostfs device, `bootargs` optional, `user` the
    /// user VA window (base, size) the runner can actually map.
    pub fn build(
        mut self,
        m: &Machine,
        cpus: u32,
        use_9p: bool,
        bootargs: Option<&str>,
        user: (u64, u64),
    ) -> Vec<u8> {
        let hex = |v: u64| format!("{v:x}");
        self.begin_node("");
        self.prop_str("model", "moos,virt");
        self.prop_str("compatible", "moos,moosk");
        self.prop_u32("#address-cells", 2);
        self.prop_u32("#size-cells", 2);
        self.begin_node("chosen");
        self.prop_str("moos,earlycon", "host-console");
        // the guest kernel places user images and the user stack/mmap area
        // inside this window instead of its 0x50000000 default
        self.prop_reg("moos,user-base", &[user.0]);
        self.prop_reg("moos,user-size", &[user.1]);
        if use_9p {
            // the kernel auto-mounts the 9p share named by this property;
            // the direct hostfs device is found through its own node
            self.prop_str("moos,default-mount", "share");
        }
        if let Some(ba) = bootargs {
            self.prop_str("bootargs", ba);
        }
        self.prop_str(
            "stdout-path",
            &format!("/host-console@{}", hex(m.console_base)),
        );
        self.end_node();
        self.begin_node(&format!("memory@{}", hex(m.ram_base)));
        self.prop_str("device_type", "memory");
        self.prop_reg("reg", &[m.ram_base, m.ram_size]);
        self.end_node();
        self.begin_node("cpus");
        self.prop_u32("#address-cells", 1);
        self.prop_u32("#size-cells", 0);
        for c in 0..cpus {
            self.begin_node(&format!("cpu@{}", c));
            self.prop_str("device_type", "cpu");
            self.prop_str("compatible", "arm,armv8");
            self.prop_u32("reg", c);
            self.prop_str("status", "okay");
            self.end_node();
        }
        self.end_node();
        self.begin_node(&format!("interrupt-controller@{}", hex(m.gicd_base)));
        self.prop_str("compatible", "arm,gic-v3");
        self.prop_u32("#interrupt-cells", 3);
        self.prop_reg("reg", &[m.gicd_base, GICD_SIZE, m.gicr_base, GICR_SIZE]);
        self.end_node();
        // console on stdin/stdout (host userspace only)
        self.begin_node(&format!("host-console@{}", hex(m.console_base)));
        self.prop_str("compatible", "moos,host-console");
        self.prop_reg("reg", &[m.console_base, HOSTDEV_REG_SIZE]);
        self.prop_cells("interrupts", &gic_spi(m.console_irq));
        self.prop_u32("clock-frequency", CONSOLE_CLOCK_HZ);
        self.end_node();
        if use_9p {
            // the virtio-9p option: the kernel's EXISTING virtio-mmio + 9p
            // client driver picks this up (same as QEMU's transport slot 0)
            self.begin_node(&format!("virtio_mmio@{}", hex(m.virtio_base)));
            self.prop_str("compatible", "virtio,mmio");
            self.prop_reg("reg", &[m.virtio_base, VIRTIO_MMIO_REG_SIZE]);
            self.prop_cells("interrupts", &gic_spi(m.virtio_irq));
            self.end_node();
        } else {
            // default: the direct hosted vfs backend
            self.begin_node(&format!("hostfs@{}", hex(m.hostfs_base)));
            self.prop_str("compatible", "moos,hostfs");
            self.prop_reg("reg", &[m.hostfs_base, HOSTDEV_REG_SIZE]);
            self.end_node();
        }
        self.end_node();
        self.tok(FDT_END);

        let off_mem_rsv = FDT_HEADER_LEN;
        let off_struct = off_mem_rsv + FDT_MEM_RSV_ENTRY_LEN;
        let off_strings = off_struct + self.strukt.len() as u32;
        let totalsize = off_strings + self.strings.len() as u32;

        let mut blob = Vec::with_capacity(totalsize as usize);
        let hdr: [u32; 10] = [
            FDT_MAGIC,
            totalsize,
            off_struct,
            off_strings,
            off_mem_rsv,
            FDT_VERSION,
            FDT_LAST_COMP_VERSION,
            0,
            self.strings.len() as u32,
            self.strukt.len() as u32,
        ];
        for f in hdr {
            blob.extend_from_slice(&f.to_be_bytes());
        }
        blob.extend_from_slice(&[0u8; FDT_MEM_RSV_ENTRY_LEN as usize]);
        blob.extend_from_slice(&self.strukt);
        blob.extend_from_slice(&self.strings);
        blob
    }
}
