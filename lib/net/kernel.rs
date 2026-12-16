//! Kernel glue (feature `kernel`): the C API (cbindgen-generated netrs.h)
//! over one static [`NetStack`]. kernel/net.cc is the only caller and holds
//! the scheduler lock around every call, so the static is safe; every entry
//! point is non-blocking (frames go through the embedder ops).

use smoltcp::wire::Ipv4Address;

use crate::stack::{EngineStorage, NetOps, NetStack};

/// Version of the [`MoosNetOps`] table layout.
pub const MOOS_NET_OPS_VERSION: u32 = 2;

/// Embedder ops table filled in by kernel/net.cc: frame rx/tx + clock.
#[repr(C)]
pub struct MoosNetOps {
    pub version: u32,
    /// Pop one frame (loopback first, then the virtio-net ring) into `buf`;
    /// returns the length, 0 when nothing is pending.
    pub rx_pop: extern "C" fn(buf: *mut u8, cap: u32) -> u32,
    /// The stack wants to transmit one frame (the kernel decides loopback
    /// vs. device send).
    pub tx_emit: extern "C" fn(frame: *const u8, len: u32),
    /// Monotonic clock in milliseconds.
    pub now_ms: extern "C" fn() -> u64,
    /// TCP socket timeout in ms (connect give-up / retransmit deadline,
    /// 0 = never).
    pub tcp_timeout_ms: extern "C" fn() -> u32,
    /// TCP keep-alive interval in ms (0 = off).
    pub tcp_keepalive_ms: extern "C" fn() -> u32,
}

struct COps {
    ops: *const MoosNetOps,
}

impl NetOps for COps {
    fn rx_pop(&mut self, buf: &mut [u8]) -> usize {
        unsafe { ((*self.ops).rx_pop)(buf.as_mut_ptr(), buf.len() as u32) as usize }
    }
    fn tx_emit(&mut self, frame: &[u8]) {
        unsafe { ((*self.ops).tx_emit)(frame.as_ptr(), frame.len() as u32) }
    }
    fn now_ms(&mut self) -> u64 {
        unsafe { ((*self.ops).now_ms)() }
    }
    fn tcp_timeout_ms(&mut self) -> u32 {
        unsafe { ((*self.ops).tcp_timeout_ms)() }
    }
    fn tcp_keepalive_ms(&mut self) -> u32 {
        unsafe { ((*self.ops).tcp_keepalive_ms)() }
    }
}

static mut STORAGE: EngineStorage = EngineStorage::new();
static mut ENGINE: Option<NetStack<COps>> = None;

// A staticlib needs a panic handler of its own; the kernel link resolves the
// real one from the wasm crate (lib/net's copy is weakened in lib/net/duild.dhall,
// same pattern as lib/fs). This one formats into a fixed buffer and hands the
// message to the C++ shim, which panics loudly through the earlycon.
#[cfg(not(test))]
mod imp {
    use core::fmt::Write;
    use core::panic::PanicInfo;

    unsafe extern "C" {
        fn moos_net_kpanic(msg: *const u8, len: usize) -> !;
    }

    struct PanicBuf<'a> {
        buf: &'a mut [u8],
        len: usize,
    }

    impl Write for PanicBuf<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let n = s.len().min(self.buf.len() - self.len);
            self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
            self.len += n;
            Ok(())
        }
    }

    #[panic_handler]
    fn on_panic(info: &PanicInfo) -> ! {
        let mut buf = [0u8; 256];
        let mut w = PanicBuf {
            buf: &mut buf,
            len: 0,
        };
        match info.location() {
            Some(loc) => {
                let _ = write!(w, "moos-net panic at {}:{}: ", loc.file(), loc.line());
            }
            None => {
                let _ = write!(w, "moos-net panic: ");
            }
        }
        let _ = write!(w, "{}", info.message());
        let _ = write!(w, "\n");
        unsafe { moos_net_kpanic(w.buf.as_ptr(), w.len) }
    }
}

/// Run `f` on the static engine. Returns `None` when moos_net_init was not
/// called yet.
fn with<R>(f: impl FnOnce(&mut NetStack<COps>) -> R) -> Option<R> {
    // SAFETY: kernel/net.cc holds the scheduler lock around every moos_net_*
    // call, so no two callers can be inside the engine at once.
    let e = unsafe { (*core::ptr::addr_of_mut!(ENGINE)).as_mut() }?;
    Some(f(e))
}

fn ipv4(host_order: u32) -> Ipv4Address {
    Ipv4Address::new(
        (host_order >> 24) as u8,
        (host_order >> 16) as u8,
        (host_order >> 8) as u8,
        host_order as u8,
    )
}

/// Initialize the static engine with the embedder ops and our MAC.
/// Returns 0 on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_init(ops: *const MoosNetOps, mac: *const u8) -> i32 {
    if ops.is_null() || mac.is_null() || unsafe { (*ops).version } != MOOS_NET_OPS_VERSION {
        return -1;
    }
    let mut mac6 = [0u8; 6];
    unsafe { core::ptr::copy_nonoverlapping(mac, mac6.as_mut_ptr(), 6) };
    let now = unsafe { ((*ops).now_ms)() };
    // SAFETY: STORAGE is a static written exactly once here, before ENGINE
    // (which borrows it) is created.
    let storage: &'static mut EngineStorage = unsafe { &mut *core::ptr::addr_of_mut!(STORAGE) };
    let engine = NetStack::new(COps { ops }, mac6, storage, now);
    unsafe { ENGINE = Some(engine) };
    0
}

/// Set the IPv4 address (host byte order), default gateway and prefix len.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_set_addr(ip: u32, gw: u32, prefix_len: u8) -> i32 {
    match with(|e| e.set_addr(ipv4(ip), ipv4(gw), prefix_len)) {
        Some(()) => 0,
        None => -1,
    }
}

/// Run one stack cycle (ingress + egress + housekeeping).
/// Returns POLL_* activity flags (MOOS_NET_POLL_*).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_poll() -> u32 {
    with(|e| e.poll()).unwrap_or(0)
}

/// Milliseconds until the stack next wants a poll, u32::MAX when idle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_poll_delay_ms() -> u32 {
    with(|e| e.poll_delay_ms()).unwrap_or(u32::MAX)
}

/// Send a raw ARP request for `ip` (host byte order).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_arp_request(ip: u32) -> i32 {
    match with(|e| e.arp_request(ipv4(ip))) {
        Some(Ok(())) => 0,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Look up an ARP entry observed so far; writes the MAC to `out_mac`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_arp_lookup(ip: u32, out_mac: *mut u8) -> bool {
    let mut mac = [0u8; 6];
    let ok = with(|e| e.arp_lookup(ipv4(ip), &mut mac)).unwrap_or(false);
    if ok && !out_mac.is_null() {
        unsafe { core::ptr::copy_nonoverlapping(mac.as_ptr(), out_mac, 6) };
    }
    ok
}

/// Send an ICMP echo request to `dst` (host byte order) with sequence `seq`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_ping(dst: u32, seq: u16) -> i32 {
    match with(|e| e.ping(ipv4(dst), seq)) {
        Some(Ok(())) => 0,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Whether an echo reply arrived since the last `moos_net_ping_clear`;
/// writes its sequence number to `seq_out` when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_ping_got(seq_out: *mut u16) -> bool {
    let got = with(|e| e.ping_got()).unwrap_or(None);
    if let Some(seq) = got {
        if !seq_out.is_null() {
            unsafe { *seq_out = seq };
        }
        true
    } else {
        false
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_ping_clear() {
    with(|e| e.ping_clear());
}

/// Open a TCP connection to `dst:dst_port`; returns the socket handle
/// (>= 0) or a negative error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_open(dst: u32, dst_port: u16) -> i32 {
    match with(|e| e.tcp_open(ipv4(dst), dst_port)) {
        Some(Ok(h)) => h as i32,
        Some(Err(e)) => -1 - e as i32,
        None => -1,
    }
}

/// Accept on a listening socket: once the listener has transitioned to
/// Established, returns its (same) handle as the accepted connection.
/// -1 = bad handle / engine not initialized, -2 = not an established
/// listener (still listening or dead).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_accept(handle: i32) -> i32 {
    if handle < 0 {
        return -1;
    }
    match with(|e| e.tcp_accept(handle as usize)) {
        Some(Ok(h)) => h as i32,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Listen on `port` (echo mode sends received data back); returns the handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_listen(port: u16, echo: bool) -> i32 {
    match with(|e| e.tcp_listen(port, echo)) {
        Some(Ok(h)) => h as i32,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// TCP state of `handle` (MOOS_NET_TCP_* / TcpState values), -1 = bad handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_state(handle: i32) -> i32 {
    if handle < 0 {
        return -1;
    }
    with(|e| e.tcp_state(handle as usize)).unwrap_or(-1)
}

/// Queue `len` bytes for sending on `handle`; returns bytes queued or negative.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_send(handle: i32, data: *const u8, len: u32) -> i32 {
    if handle < 0 || (len > 0 && data.is_null()) {
        return -1;
    }
    let slice = unsafe { core::slice::from_raw_parts(data, len as usize) };
    match with(|e| e.tcp_send(handle as usize, slice)) {
        Some(Ok(n)) => n as i32,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Receive up to `cap` bytes from `handle` into `buf`: >0 = bytes, 0 = no data
/// right now, negative = closed/errored or bad handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_recv(handle: i32, buf: *mut u8, cap: u32) -> i32 {
    if handle < 0 || (cap > 0 && buf.is_null()) {
        return -1;
    }
    let out = unsafe { core::slice::from_raw_parts_mut(buf, cap as usize) };
    match with(|e| e.tcp_recv(handle as usize, out)) {
        Some(Ok(n)) => n as i32,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Bytes waiting in `handle`'s receive queue (>= 0), -1 = bad handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_recv_pending(handle: i32) -> i32 {
    if handle < 0 {
        return -1;
    }
    with(|e| e.tcp_recv_pending(handle as usize)).unwrap_or(-1)
}

/// Remote endpoint of `handle`: writes the host byte order ip/port to the
/// out-params (either may be null). Returns 0 on success, -1 for a bad
/// handle or a socket without a remote endpoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_peer(handle: i32, ip: *mut u32, port: *mut u16) -> i32 {
    if handle < 0 {
        return -1;
    }
    match with(|e| e.tcp_peer(handle as usize)).flatten() {
        Some((ip_v, port_v)) => {
            if !ip.is_null() {
                unsafe { *ip = ip_v };
            }
            if !port.is_null() {
                unsafe { *port = port_v };
            }
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_close(handle: i32) -> i32 {
    if handle < 0 {
        return -1;
    }
    match with(|e| e.tcp_close(handle as usize)) {
        Some(Ok(())) => 0,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Number of open TCP sockets.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_tcp_count() -> u32 {
    with(|e| e.tcp_count()).unwrap_or(0)
}

/// Bind a UDP socket on `port` (echo mode sends datagrams back); handle >= 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_udp_open(port: u16, echo: bool) -> i32 {
    match with(|e| e.udp_open(port, echo)) {
        Some(Ok(h)) => h as i32,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Send one UDP datagram from the client socket to `dst:dst_port`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_udp_send(
    dst: u32,
    dst_port: u16,
    data: *const u8,
    len: u32,
) -> i32 {
    if len > 0 && data.is_null() {
        return -1;
    }
    let slice = unsafe { core::slice::from_raw_parts(data, len as usize) };
    match with(|e| e.udp_send(ipv4(dst), dst_port, slice)) {
        Some(Ok(())) => 0,
        Some(Err(_)) => -2,
        None => -1,
    }
}

/// Receive one datagram on the client socket into `buf`; returns the length
/// (> 0), 0 when nothing is pending, -1 on bad arguments.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moos_net_udp_recv(buf: *mut u8, cap: u32) -> i32 {
    if cap > 0 && buf.is_null() {
        return -1;
    }
    let out = unsafe { core::slice::from_raw_parts_mut(buf, cap as usize) };
    match with(|e| e.udp_recv(out)) {
        Some(Some((n, _ep))) => n as i32,
        Some(None) => 0,
        None => -1,
    }
}
