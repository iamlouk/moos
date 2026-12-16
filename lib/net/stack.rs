//! The smoltcp-backed stack: [`NetStack`] owns the smoltcp interface, socket
//! set and the embedder ops (frame rx/tx + clock). All storage lives in
//! [`EngineStorage`], which the caller provides as a `&'static mut` (a static
//! in the kernel, a leaked box in host unit tests) — no heap anywhere.

use smoltcp::iface::{
    Config, Interface, PollResult, Route, SocketHandle, SocketSet, SocketStorage,
};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, PacketMeta, RxToken, TxToken};
use smoltcp::socket::{icmp, tcp, udp};
use smoltcp::storage::{PacketBuffer, RingBuffer};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{
    EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpListenEndpoint, Ipv4Address,
    Ipv4Cidr,
};

use crate::Error;

pub const FRAME_MAX: usize = 1514; // ethernet frame excl. FCS
pub const MAX_TCP_SOCKETS: usize = 4;
pub const MAX_UDP_SOCKETS: usize = 4;
pub const TCP_BUF_SIZE: usize = 4096;
pub const UDP_PAYLOAD_SIZE: usize = 1500;
pub const UDP_PACKETS: usize = 4;
pub const ICMP_PACKETS: usize = 4;
pub const ICMP_PAYLOAD_SIZE: usize = 1500;
// from the dhall `limits.net.arp_cache` knob (default = configs/base.dhall)
pub const ARP_CACHE_ENTRIES: usize = cfg_usize!("MOOSK_CFG_NET_ARP_CACHE", 8);
pub const LB_QUEUE_FRAMES: usize = 4; // frames queued for local delivery
pub const ICMP_ECHO_ID: u16 = 0x6d6f; // 'mo'
pub const EPHEMERAL_PORT_BASE: u16 = 49152;

/// poll() activity flags (returned by [`NetStack::poll`]).
pub const POLL_RX: u32 = 1; // at least one frame was received
pub const POLL_TX: u32 = 2; // at least one frame was emitted
pub const POLL_STATE: u32 = 4; // socket state changed

/// TCP connection states (mirrors smoltcp's `tcp::State`, exported to C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum TcpState {
    Closed = 0,
    Listen = 1,
    SynSent = 2,
    SynReceived = 3,
    Established = 4,
    FinWait1 = 5,
    FinWait2 = 6,
    CloseWait = 7,
    Closing = 8,
    LastAck = 9,
    TimeWait = 10,
}

/// Embedder ops: frame rx/tx + clock. All calls are non-blocking; the
/// kernel calls them with its scheduler lock held.
pub trait NetOps {
    /// Pop one frame (loopback first, then the device) into `buf`;
    /// returns the length, 0 when nothing is pending.
    fn rx_pop(&mut self, buf: &mut [u8]) -> usize;
    /// The stack wants to transmit one frame. Frames addressed to our own MAC
    /// are the embedder's cue to loop them back through `rx_pop`.
    fn tx_emit(&mut self, frame: &[u8]);
    /// Monotonic clock in milliseconds.
    fn now_ms(&mut self) -> u64;
    /// TCP socket timeout in ms (0 = never give up); the kernel supplies the
    /// `net.tcp_timeout_ms` runtime knob here.
    fn tcp_timeout_ms(&mut self) -> u32 {
        0
    }
    /// TCP keep-alive interval in ms (0 = off), i.e. `net.tcp_keepalive_ms`.
    fn tcp_keepalive_ms(&mut self) -> u32 {
        0
    }
}

/// Fixed-size storage for the whole engine (socket set + per-socket buffers).
pub struct EngineStorage {
    pub socket_storage: [SocketStorage<'static>; MAX_TCP_SOCKETS + MAX_UDP_SOCKETS + 1],
    pub tcp_rx: [[u8; TCP_BUF_SIZE]; MAX_TCP_SOCKETS],
    pub tcp_tx: [[u8; TCP_BUF_SIZE]; MAX_TCP_SOCKETS],
    pub udp_rx_meta: [udp::PacketMetadata; MAX_UDP_SOCKETS * UDP_PACKETS],
    pub udp_rx_payload: [u8; MAX_UDP_SOCKETS * UDP_PACKETS * UDP_PAYLOAD_SIZE],
    pub udp_tx_meta: [udp::PacketMetadata; MAX_UDP_SOCKETS * UDP_PACKETS],
    pub udp_tx_payload: [u8; MAX_UDP_SOCKETS * UDP_PACKETS * UDP_PAYLOAD_SIZE],
    pub icmp_rx_meta: [icmp::PacketMetadata; ICMP_PACKETS],
    pub icmp_rx_payload: [u8; ICMP_PACKETS * ICMP_PAYLOAD_SIZE],
    pub icmp_tx_meta: [icmp::PacketMetadata; ICMP_PACKETS],
    pub icmp_tx_payload: [u8; ICMP_PACKETS * ICMP_PAYLOAD_SIZE],
}

impl Default for EngineStorage {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineStorage {
    pub const fn new() -> Self {
        EngineStorage {
            socket_storage: [SocketStorage::EMPTY; MAX_TCP_SOCKETS + MAX_UDP_SOCKETS + 1],
            tcp_rx: [[0; TCP_BUF_SIZE]; MAX_TCP_SOCKETS],
            tcp_tx: [[0; TCP_BUF_SIZE]; MAX_TCP_SOCKETS],
            udp_rx_meta: [udp::PacketMetadata::EMPTY; MAX_UDP_SOCKETS * UDP_PACKETS],
            udp_rx_payload: [0; MAX_UDP_SOCKETS * UDP_PACKETS * UDP_PAYLOAD_SIZE],
            udp_tx_meta: [udp::PacketMetadata::EMPTY; MAX_UDP_SOCKETS * UDP_PACKETS],
            udp_tx_payload: [0; MAX_UDP_SOCKETS * UDP_PACKETS * UDP_PAYLOAD_SIZE],
            icmp_rx_meta: [icmp::PacketMetadata::EMPTY; ICMP_PACKETS],
            icmp_rx_payload: [0; ICMP_PACKETS * ICMP_PAYLOAD_SIZE],
            icmp_tx_meta: [icmp::PacketMetadata::EMPTY; ICMP_PACKETS],
            icmp_tx_payload: [0; ICMP_PACKETS * ICMP_PAYLOAD_SIZE],
        }
    }
}

#[derive(Clone, Copy)]
struct ArpEnt {
    ip: Ipv4Address,
    mac: [u8; 6],
    used: bool,
}

/// Fixed-size queue of frames to deliver locally (synthetic ARP seed).
struct FrameQueue {
    frames: [[u8; FRAME_MAX]; LB_QUEUE_FRAMES],
    lens: [u16; LB_QUEUE_FRAMES],
    head: usize,
    tail: usize,
}

impl FrameQueue {
    const fn new() -> Self {
        FrameQueue {
            frames: [[0; FRAME_MAX]; LB_QUEUE_FRAMES],
            lens: [0; LB_QUEUE_FRAMES],
            head: 0,
            tail: 0,
        }
    }
    fn push(&mut self, frame: &[u8]) -> bool {
        let next = (self.head + 1) % LB_QUEUE_FRAMES;
        if next == self.tail || frame.len() > FRAME_MAX {
            return false;
        }
        self.frames[self.head][..frame.len()].copy_from_slice(frame);
        self.lens[self.head] = frame.len() as u16;
        self.head = next;
        true
    }
    fn pop_into(&mut self, buf: &mut [u8]) -> usize {
        if self.head == self.tail {
            return 0;
        }
        let n = self.lens[self.tail] as usize;
        let n = n.min(buf.len());
        buf[..n].copy_from_slice(&self.frames[self.tail][..n]);
        self.tail = (self.tail + 1) % LB_QUEUE_FRAMES;
        n
    }
}

struct OpsRxToken<'a> {
    buf: &'a mut [u8],
}

impl RxToken for OpsRxToken<'_> {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(self.buf)
    }
    fn meta(&self) -> PacketMeta {
        PacketMeta::default()
    }
}

struct OpsTxToken<'a> {
    ops: &'a mut dyn NetOps,
    tx_count: &'a mut u32,
}

impl TxToken for OpsTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        // smoltcp fills a device-provided buffer; forward it to the embedder
        let mut buf = [0u8; FRAME_MAX];
        let n = len.min(buf.len());
        let r = f(&mut buf[..n]);
        self.ops.tx_emit(&buf[..n]);
        *self.tx_count += 1;
        r
    }
}

/// smoltcp `Device` over the embedder ops. Also keeps a small ARP cache of
/// its own (smoltcp exposes no neighbor getter) for the `net arp` shell op,
/// and a frame queue for locally-injected frames (the self-ARP seed).
struct OpsDevice<O: NetOps> {
    ops: O,
    rx_buf: [u8; FRAME_MAX],
    inject: FrameQueue,
    arp_cache: [ArpEnt; ARP_CACHE_ENTRIES],
    rx_count: u32,
    tx_count: u32,
}

impl<O: NetOps> OpsDevice<O> {
    fn new(ops: O) -> Self {
        OpsDevice {
            ops,
            rx_buf: [0; FRAME_MAX],
            inject: FrameQueue::new(),
            arp_cache: [ArpEnt {
                ip: Ipv4Address::UNSPECIFIED,
                mac: [0; 6],
                used: false,
            }; ARP_CACHE_ENTRIES],
            rx_count: 0,
            tx_count: 0,
        }
    }

    /// Parse just enough of an ethernet frame to keep the ARP cache warm.
    fn note_arp(cache: &mut [ArpEnt; ARP_CACHE_ENTRIES], frame: &[u8]) {
        const ETH_HDR: usize = 14;
        const ARP_BODY: usize = 28;
        if frame.len() < ETH_HDR + ARP_BODY {
            return;
        }
        if u16::from_be_bytes([frame[12], frame[13]]) != 0x0806 {
            return; // not ARP
        }
        let body = &frame[ETH_HDR..ETH_HDR + ARP_BODY];
        // htype(2) ptype(2) hlen(1) plen(1) op(2) sha(6) spa(4) tha(6) tpa(4)
        if u16::from_be_bytes([body[0], body[1]]) != 1
            || u16::from_be_bytes([body[2], body[3]]) != 0x0800
            || body[4] != 6
            || body[5] != 4
        {
            return;
        }
        let op = u16::from_be_bytes([body[6], body[7]]);
        if op != 1 && op != 2 {
            return;
        }
        let sha: [u8; 6] = body[8..14].try_into().unwrap();
        let spa = Ipv4Address::new(body[14], body[15], body[16], body[17]);
        let mut slot = ARP_CACHE_ENTRIES;
        for (i, e) in cache.iter_mut().enumerate() {
            if e.used && e.ip == spa {
                e.mac = sha;
                return;
            }
            if !e.used && slot == ARP_CACHE_ENTRIES {
                slot = i;
            }
        }
        if slot == ARP_CACHE_ENTRIES {
            slot = 0;
        }
        cache[slot] = ArpEnt {
            ip: spa,
            mac: sha,
            used: true,
        };
    }
}

impl<O: NetOps> Device for OpsDevice<O> {
    type RxToken<'a>
        = OpsRxToken<'a>
    where
        Self: 'a;
    type TxToken<'a>
        = OpsTxToken<'a>
    where
        Self: 'a;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        // one frame per receive(): locally-injected frames first, then the
        // embedder's rx path
        let mut n = self.inject.pop_into(&mut self.rx_buf);
        if n == 0 {
            n = self.ops.rx_pop(&mut self.rx_buf);
        }
        if n == 0 {
            return None;
        }
        self.rx_count += 1;
        Self::note_arp(&mut self.arp_cache, &self.rx_buf[..n]);
        Some((
            OpsRxToken {
                buf: &mut self.rx_buf[..n],
            },
            OpsTxToken {
                ops: &mut self.ops,
                tx_count: &mut self.tx_count,
            },
        ))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        Some(OpsTxToken {
            ops: &mut self.ops,
            tx_count: &mut self.tx_count,
        })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1500;
        // checksums stay at the default (verify rx / compute tx) — the
        // virtio-net device negotiates no checksum offload
        caps
    }
}

#[derive(Clone, Copy)]
struct TcpSlot {
    handle: Option<SocketHandle>,
    echo: bool,
    /// Created via [`NetStack::tcp_listen`]; cleared by `tcp_accept` once
    /// the listener became the accepted connection.
    listening: bool,
    /// close() was called: the socket stays in the set until it drained
    /// (Closed/TimeWait, swept in poll) so queued data + the FIN are still
    /// emitted — removing it right away would drop them.
    closing: bool,
}

#[derive(Clone, Copy)]
struct UdpSlot {
    handle: Option<SocketHandle>,
    echo: bool,
}

/// The stack: smoltcp interface + socket set over embedder ops.
pub struct NetStack<O: NetOps> {
    device: OpsDevice<O>,
    iface: Interface,
    sockets: SocketSet<'static>,
    storage: &'static mut EngineStorage,
    tcp_slots: [TcpSlot; MAX_TCP_SOCKETS],
    udp_slots: [UdpSlot; MAX_UDP_SOCKETS],
    udp_client: Option<SocketHandle>,
    icmp: Option<SocketHandle>,
    ping_got: Option<u16>,
    addr: Option<Ipv4Address>,
    ephemeral: u16,
}

impl<O: NetOps> NetStack<O> {
    pub fn new(ops: O, mac: [u8; 6], storage: &'static mut EngineStorage, now_ms: u64) -> Self {
        let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
        config.random_seed = 0x6d6f_6f73; // fixed seed: deterministic TCP ISNs
        let mut device = OpsDevice::new(ops);
        let iface = Interface::new(config, &mut device, Instant::from_millis(now_ms as i64));
        // SAFETY: `storage` is `&'static mut`, and socket_storage is never
        // touched directly again — the SocketSet owns it from here.
        let sockets = SocketSet::new(unsafe {
            &mut *(&mut storage.socket_storage[..] as *mut [SocketStorage<'static>])
        });
        NetStack {
            device,
            iface,
            sockets,
            storage,
            tcp_slots: [TcpSlot {
                handle: None,
                echo: false,
                listening: false,
                closing: false,
            }; MAX_TCP_SOCKETS],
            udp_slots: [UdpSlot {
                handle: None,
                echo: false,
            }; MAX_UDP_SOCKETS],
            udp_client: None,
            icmp: None,
            ping_got: None,
            addr: None,
            ephemeral: EPHEMERAL_PORT_BASE,
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        match self.iface.hardware_addr() {
            HardwareAddress::Ethernet(a) => a.0,
        }
    }

    /// Configure the IPv4 address/prefix and default gateway, and seed the
    /// neighbor cache with our own address (via a synthetic ARP reply
    /// injected below the embedder's frame path) plus a host route to
    /// ourselves, so traffic to our own address is emitted with our own MAC
    /// and the embedder loops those frames back.
    pub fn set_addr(&mut self, ip: Ipv4Address, gw: Ipv4Address, prefix: u8) {
        self.iface.update_ip_addrs(|addrs| {
            addrs.clear();
            let _ = addrs.push(IpCidr::Ipv4(Ipv4Cidr::new(ip, prefix)));
        });
        self.iface.routes_mut().update(|routes| {
            routes.clear();
            let _ = routes.push(Route::new_ipv4_gateway(gw));
            let _ = routes.push(Route {
                cidr: IpCidr::Ipv4(Ipv4Cidr::new(ip, 32)),
                via_router: ip.into(),
                preferred_until: None,
                expires_at: None,
            });
        });
        self.addr = Some(ip);
        let mac = self.mac();
        // synthetic ARP reply: own ip -> own mac, so the neighbor cache
        // resolves our own address without any frame on the wire
        let mut frame = [0u8; 14 + 28];
        frame[0..6].copy_from_slice(&mac);
        frame[6..12].copy_from_slice(&mac);
        frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        let b = &mut frame[14..];
        b[0..2].copy_from_slice(&1u16.to_be_bytes()); // htype ethernet
        b[2..4].copy_from_slice(&0x0800u16.to_be_bytes()); // ptype ipv4
        b[4] = 6;
        b[5] = 4;
        b[6..8].copy_from_slice(&2u16.to_be_bytes()); // op reply
        b[8..14].copy_from_slice(&mac); // sha
        b[14..18].copy_from_slice(&ip.octets()); // spa
        b[18..24].copy_from_slice(&mac); // tha
        b[24..28].copy_from_slice(&ip.octets()); // tpa
        self.device.inject.push(&frame);
    }

    pub fn addr(&self) -> Option<Ipv4Address> {
        self.addr
    }

    /// Run one bounded stack cycle: ingress + egress + socket housekeeping.
    /// Returns POLL_* activity flags. The loops are capped (smoltcp's plain
    /// poll() has an unbounded ingress loop; with a loopback device a
    /// frame/response ping-pong must not be able to spin one poll forever
    /// — leftover work is picked up by the next poll).
    pub fn poll(&mut self) -> u32 {
        const MAX_PER_POLL: u32 = 16;
        let now = Instant::from_millis(self.device.ops.now_ms() as i64);
        self.iface.poll_maintenance(now);
        let mut state_changed = false;
        for _ in 0..MAX_PER_POLL {
            use smoltcp::iface::PollIngressSingleResult;
            match self
                .iface
                .poll_ingress_single(now, &mut self.device, &mut self.sockets)
            {
                PollIngressSingleResult::None => break,
                PollIngressSingleResult::PacketProcessed => {}
                PollIngressSingleResult::SocketStateChanged => state_changed = true,
            }
        }
        for _ in 0..MAX_PER_POLL {
            // 0.14 PollResult has no PacketSent variant: SocketStateChanged
            // also covers "a packet was sent", so loop until None.
            if matches!(
                self.iface
                    .poll_egress(now, &mut self.device, &mut self.sockets),
                PollResult::SocketStateChanged
            ) {
                state_changed = true;
            } else {
                break;
            }
        }
        let mut flags = 0;
        if self.device.rx_count > 0 {
            flags |= POLL_RX;
            self.device.rx_count = 0;
        }
        if self.device.tx_count > 0 {
            flags |= POLL_TX;
            self.device.tx_count = 0;
        }
        if state_changed {
            flags |= POLL_STATE;
        }
        self.drain_icmp();
        self.echo_sockets();
        self.sweep_closed();
        flags
    }

    /// Milliseconds until the stack wants to be polled again,
    /// u32::MAX when nothing is scheduled.
    pub fn poll_delay_ms(&mut self) -> u32 {
        let now = Instant::from_millis(self.device.ops.now_ms() as i64);
        match self.iface.poll_delay(now, &self.sockets) {
            Some(d) => d.total_millis().min(u32::MAX as u64) as u32,
            None => u32::MAX,
        }
    }

    fn drain_icmp(&mut self) {
        let Some(h) = self.icmp else { return };
        let sock = self.sockets.get_mut::<icmp::Socket>(h);
        let mut buf = [0u8; ICMP_PAYLOAD_SIZE];
        while let Ok((n, _src)) = sock.recv_slice(&mut buf) {
            use smoltcp::wire::{Icmpv4Packet, Icmpv4Repr};
            if let Ok(repr) = Icmpv4Repr::parse(
                &Icmpv4Packet::new_unchecked(&buf[..n]),
                &smoltcp::phy::ChecksumCapabilities::default(),
            ) && let Icmpv4Repr::EchoReply { ident, seq_no, .. } = repr
                && ident == ICMP_ECHO_ID
            {
                self.ping_got = Some(seq_no);
            }
        }
    }

    /// Echo back everything pending on echo-flagged UDP/TCP sockets.
    fn echo_sockets(&mut self) {
        for i in 0..MAX_UDP_SOCKETS {
            if self.udp_slots[i].echo && self.udp_slots[i].handle.is_some() {
                let h = self.udp_slots[i].handle.unwrap();
                let sock = self.sockets.get_mut::<udp::Socket>(h);
                let mut buf = [0u8; UDP_PAYLOAD_SIZE];
                while let Ok((n, meta)) = sock.recv_slice(&mut buf) {
                    let _ = sock.send_slice(&buf[..n], meta.endpoint);
                }
            }
        }
        for i in 0..MAX_TCP_SOCKETS {
            if self.tcp_slots[i].echo && self.tcp_slots[i].handle.is_some() {
                let h = self.tcp_slots[i].handle.unwrap();
                let sock = self.sockets.get_mut::<tcp::Socket>(h);
                if sock.state() != tcp::State::Established {
                    continue;
                }
                let mut buf = [0u8; TCP_BUF_SIZE];
                while let Ok(n) = sock.recv_slice(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let _ = sock.send_slice(&buf[..n]);
                }
            }
        }
    }

    /// Send an ARP request for `ip` as a raw frame through the embedder.
    pub fn arp_request(&mut self, ip: Ipv4Address) -> Result<(), Error> {
        let mac = self.mac();
        let mut frame = [0u8; 14 + 28];
        frame[0..6].copy_from_slice(&[0xff; 6]); // broadcast
        frame[6..12].copy_from_slice(&mac);
        frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        let b = &mut frame[14..];
        b[0..2].copy_from_slice(&1u16.to_be_bytes());
        b[2..4].copy_from_slice(&0x0800u16.to_be_bytes());
        b[4] = 6;
        b[5] = 4;
        b[6..8].copy_from_slice(&1u16.to_be_bytes()); // op request
        b[8..14].copy_from_slice(&mac);
        b[14..18].copy_from_slice(&self.addr.ok_or(Error::NoAddress)?.octets());
        b[18..24].copy_from_slice(&[0; 6]);
        b[24..28].copy_from_slice(&ip.octets());
        self.device.ops.tx_emit(&frame);
        self.device.tx_count += 1;
        Ok(())
    }

    /// Look up an ARP cache entry filled from observed replies.
    pub fn arp_lookup(&self, ip: Ipv4Address, out: &mut [u8; 6]) -> bool {
        for e in &self.device.arp_cache {
            if e.used && e.ip == ip {
                *out = e.mac;
                return true;
            }
        }
        false
    }

    /// Open (lazy-create) the ICMP echo socket bound to our echo id.
    fn icmp_socket(&mut self) -> Result<SocketHandle, Error> {
        if let Some(h) = self.icmp {
            return Ok(h);
        }
        let st = &mut *self.storage;
        // SAFETY: storage is 'static and each slice is used by at most one socket
        let rx_meta: &'static mut [icmp::PacketMetadata] =
            unsafe { &mut *(&mut st.icmp_rx_meta[..] as *mut [icmp::PacketMetadata]) };
        let rx_payload: &'static mut [u8] =
            unsafe { &mut *(&mut st.icmp_rx_payload[..] as *mut [u8]) };
        let tx_meta: &'static mut [icmp::PacketMetadata] =
            unsafe { &mut *(&mut st.icmp_tx_meta[..] as *mut [icmp::PacketMetadata]) };
        let tx_payload: &'static mut [u8] =
            unsafe { &mut *(&mut st.icmp_tx_payload[..] as *mut [u8]) };
        let mut sock = icmp::Socket::new(
            PacketBuffer::new(rx_meta, rx_payload),
            PacketBuffer::new(tx_meta, tx_payload),
        );
        sock.bind(icmp::Endpoint::Ident(ICMP_ECHO_ID))
            .map_err(|_| Error::InvalidState)?;
        let h = self.sockets.add(sock);
        self.icmp = Some(h);
        Ok(h)
    }

    /// Send an ICMP echo request (`ping`) to `dst` with sequence `seq`.
    pub fn ping(&mut self, dst: Ipv4Address, seq: u16) -> Result<(), Error> {
        let h = self.icmp_socket()?;
        let sock = self.sockets.get_mut::<icmp::Socket>(h);
        use smoltcp::wire::{Icmpv4Packet, Icmpv4Repr};
        let payload = [0x40u8, 0x6f, 0x6f, 0x73, 0x6b, 0x00, 0x00, 0x00]; // 'moosk'
        let repr = Icmpv4Repr::EchoRequest {
            ident: ICMP_ECHO_ID,
            seq_no: seq,
            data: &payload,
        };
        let mut buf = [0u8; 8 + 8];
        repr.emit(
            &mut Icmpv4Packet::new_unchecked(&mut buf),
            &smoltcp::phy::ChecksumCapabilities::default(),
        );
        sock.send_slice(&buf[..repr.buffer_len()], IpAddress::Ipv4(dst))
            .map_err(|_| Error::InvalidState)?;
        Ok(())
    }

    pub fn ping_got(&self) -> Option<u16> {
        self.ping_got
    }

    pub fn ping_clear(&mut self) {
        self.ping_got = None;
    }

    fn free_tcp_slot(&self) -> Result<usize, Error> {
        (0..MAX_TCP_SOCKETS)
            .find(|&i| self.tcp_slots[i].handle.is_none())
            .ok_or(Error::NoSocket)
    }

    fn next_ephemeral(&mut self) -> u16 {
        let p = self.ephemeral;
        self.ephemeral = self.ephemeral.wrapping_add(1);
        if self.ephemeral < EPHEMERAL_PORT_BASE {
            self.ephemeral = EPHEMERAL_PORT_BASE;
        }
        p
    }

    /// Fresh socket over slot `i`'s buffers with the embedder's TCP timeouts
    /// (the runtime knobs) applied.
    fn tcp_socket(&mut self, i: usize) -> tcp::Socket<'static> {
        let timeout = self.device.ops.tcp_timeout_ms();
        let keepalive = self.device.ops.tcp_keepalive_ms();
        let st = &mut *self.storage;
        // SAFETY: storage is 'static; slot i's buffers are used by one socket only
        let rx: &'static mut [u8] = unsafe { &mut *(&mut st.tcp_rx[i][..] as *mut [u8]) };
        let tx: &'static mut [u8] = unsafe { &mut *(&mut st.tcp_tx[i][..] as *mut [u8]) };
        let mut sock = tcp::Socket::new(RingBuffer::new(rx), RingBuffer::new(tx));
        if timeout > 0 {
            sock.set_timeout(Some(Duration::from_millis(u64::from(timeout))));
        }
        if keepalive > 0 {
            sock.set_keep_alive(Some(Duration::from_millis(u64::from(keepalive))));
        }
        sock
    }

    /// Open a TCP connection to `dst:dst_port`; returns the socket slot
    /// (handle). The SYN goes out on the next [`NetStack::poll`].
    pub fn tcp_open(&mut self, dst: Ipv4Address, dst_port: u16) -> Result<usize, Error> {
        let i = self.free_tcp_slot()?;
        let mut sock = self.tcp_socket(i);
        let local = IpListenEndpoint {
            addr: None,
            port: self.next_ephemeral(),
        };
        sock.connect(
            self.iface.context(),
            IpEndpoint::new(IpAddress::Ipv4(dst), dst_port),
            local,
        )
        .map_err(|_| Error::InvalidState)?;
        let h = self.sockets.add(sock);
        self.tcp_slots[i] = TcpSlot {
            handle: Some(h),
            echo: false,
            listening: false,
            closing: false,
        };
        Ok(i)
    }

    /// Listen on `port` (optionally echoing received data back — used by the
    /// loopback test leg); returns the socket slot.
    pub fn tcp_listen(&mut self, port: u16, echo: bool) -> Result<usize, Error> {
        let i = self.free_tcp_slot()?;
        let mut sock = self.tcp_socket(i);
        sock.listen(port).map_err(|_| Error::InvalidState)?;
        let h = self.sockets.add(sock);
        self.tcp_slots[i] = TcpSlot {
            handle: Some(h),
            echo,
            listening: true,
            closing: false,
        };
        Ok(i)
    }

    /// Accept a connection on a listening socket. smoltcp turns the
    /// listening socket itself into the connection (one connection per
    /// socket), so once the slot left the Listen state the slot IS the
    /// accepted connection: returns its handle and clears the listening
    /// flag (a second accept on the same slot fails — re-listen on a fresh
    /// socket for the next connection). Any post-Listen live state counts
    /// (Established, but also CloseWait etc. — the peer's FIN can arrive in
    /// the same poll batch as the handshake, making Established transient).
    /// Err while still listening, on a dead socket, a non-listener, or a
    /// bad handle; the caller distinguishes "still listening" from "dead"
    /// via [`NetStack::tcp_state`].
    pub fn tcp_accept(&mut self, handle: usize) -> Result<usize, Error> {
        let Some(s) = self.tcp_slots.get_mut(handle) else {
            return Err(Error::InvalidState);
        };
        if !s.listening || s.handle.is_none() {
            return Err(Error::InvalidState);
        }
        let h = s.handle.unwrap();
        match self.sockets.get::<tcp::Socket>(h).state() {
            tcp::State::Listen | tcp::State::Closed | tcp::State::TimeWait => {
                Err(Error::InvalidState)
            }
            _ => {
                s.listening = false;
                Ok(handle)
            }
        }
    }

    pub fn tcp_state(&self, handle: usize) -> i32 {
        let Some(h) = self.tcp_slots.get(handle).and_then(|s| s.handle) else {
            return -1;
        };
        match self.sockets.get::<tcp::Socket>(h).state() {
            tcp::State::Closed => TcpState::Closed as i32,
            tcp::State::Listen => TcpState::Listen as i32,
            tcp::State::SynSent => TcpState::SynSent as i32,
            tcp::State::SynReceived => TcpState::SynReceived as i32,
            tcp::State::Established => TcpState::Established as i32,
            tcp::State::FinWait1 => TcpState::FinWait1 as i32,
            tcp::State::FinWait2 => TcpState::FinWait2 as i32,
            tcp::State::CloseWait => TcpState::CloseWait as i32,
            tcp::State::Closing => TcpState::Closing as i32,
            tcp::State::LastAck => TcpState::LastAck as i32,
            tcp::State::TimeWait => TcpState::TimeWait as i32,
        }
    }

    /// Bytes waiting in the socket's receive queue (>= 0), -1 = bad handle.
    pub fn tcp_recv_pending(&self, handle: usize) -> i32 {
        let Some(h) = self.tcp_slots.get(handle).and_then(|s| s.handle) else {
            return -1;
        };
        self.sockets.get::<tcp::Socket>(h).recv_queue() as i32
    }

    /// The remote endpoint as (host byte order IPv4, port); None when the
    /// handle is bad or the socket has no remote endpoint.
    pub fn tcp_peer(&self, handle: usize) -> Option<(u32, u16)> {
        let h = self.tcp_slots.get(handle).and_then(|s| s.handle)?;
        let ep = self.sockets.get::<tcp::Socket>(h).remote_endpoint()?;
        let IpAddress::Ipv4(a) = ep.addr; // only proto-ipv4 is enabled
        let o = a.octets();
        let ip = (o[0] as u32) << 24 | (o[1] as u32) << 16 | (o[2] as u32) << 8 | o[3] as u32;
        Some((ip, ep.port))
    }

    /// Queue `data` for sending; returns the number of bytes queued.
    pub fn tcp_send(&mut self, handle: usize, data: &[u8]) -> Result<usize, Error> {
        let Some(h) = self.tcp_slots.get(handle).and_then(|s| s.handle) else {
            return Err(Error::InvalidState);
        };
        self.sockets
            .get_mut::<tcp::Socket>(h)
            .send_slice(data)
            .map_err(|_| Error::InvalidState)
    }

    /// Receive up to `buf.len()` bytes: Ok(n>0) data, Ok(0) = nothing
    /// available right now, Err = closed/errored.
    pub fn tcp_recv(&mut self, handle: usize, buf: &mut [u8]) -> Result<usize, Error> {
        let Some(h) = self.tcp_slots.get(handle).and_then(|s| s.handle) else {
            return Err(Error::InvalidState);
        };
        let sock = self.sockets.get_mut::<tcp::Socket>(h);
        if !sock.may_recv() {
            return match sock.state() {
                tcp::State::Closed | tcp::State::TimeWait => Err(Error::InvalidState),
                _ => Ok(0),
            };
        }
        sock.recv_slice(buf).map_err(|_| Error::Truncated)
    }

    /// Close: queue the FIN but keep the socket in the set until it drained
    /// (the poll sweep below removes it at Closed/TimeWait) — removing it
    /// immediately would drop still-queued tx data and the FIN itself.
    pub fn tcp_close(&mut self, handle: usize) -> Result<(), Error> {
        let Some(s) = self.tcp_slots.get_mut(handle) else {
            return Err(Error::InvalidState);
        };
        let Some(h) = s.handle else {
            return Err(Error::InvalidState);
        };
        self.sockets.get_mut::<tcp::Socket>(h).close();
        s.closing = true;
        Ok(())
    }

    /// Remove closed sockets that finished draining; frees their slot.
    fn sweep_closed(&mut self) {
        for i in 0..MAX_TCP_SOCKETS {
            let s = &mut self.tcp_slots[i];
            if !s.closing {
                continue;
            }
            let Some(h) = s.handle else { continue };
            if matches!(
                self.sockets.get::<tcp::Socket>(h).state(),
                tcp::State::Closed | tcp::State::TimeWait
            ) {
                self.sockets.remove(h);
                s.handle = None;
                s.closing = false;
                s.listening = false;
            }
        }
    }

    pub fn tcp_count(&self) -> u32 {
        self.tcp_slots.iter().filter(|s| s.handle.is_some()).count() as u32
    }

    /// Bind a UDP socket on `port` (echo mode sends datagrams back);
    /// returns the slot index (handle).
    pub fn udp_open(&mut self, port: u16, echo: bool) -> Result<usize, Error> {
        // the last slot is reserved for the udp client socket (udp_send)
        let i = (0..MAX_UDP_SOCKETS - 1)
            .find(|&i| self.udp_slots[i].handle.is_none())
            .ok_or(Error::NoSocket)?;
        self.udp_open_slot(i, port, echo)?;
        Ok(i)
    }

    fn udp_open_slot(&mut self, i: usize, port: u16, echo: bool) -> Result<SocketHandle, Error> {
        let st = &mut *self.storage;
        let off = i * UDP_PACKETS;
        // SAFETY: storage is 'static; slot i's slices are used by one socket only
        let rx_meta: &'static mut [udp::PacketMetadata] = unsafe {
            &mut *(&mut st.udp_rx_meta[off..off + UDP_PACKETS] as *mut [udp::PacketMetadata])
        };
        let rx_payload: &'static mut [u8] = unsafe {
            &mut *(&mut st.udp_rx_payload
                [off * UDP_PAYLOAD_SIZE..(off + UDP_PACKETS) * UDP_PAYLOAD_SIZE]
                as *mut [u8])
        };
        let tx_meta: &'static mut [udp::PacketMetadata] = unsafe {
            &mut *(&mut st.udp_tx_meta[off..off + UDP_PACKETS] as *mut [udp::PacketMetadata])
        };
        let tx_payload: &'static mut [u8] = unsafe {
            &mut *(&mut st.udp_tx_payload
                [off * UDP_PAYLOAD_SIZE..(off + UDP_PACKETS) * UDP_PAYLOAD_SIZE]
                as *mut [u8])
        };
        let mut sock = udp::Socket::new(
            PacketBuffer::new(rx_meta, rx_payload),
            PacketBuffer::new(tx_meta, tx_payload),
        );
        sock.bind(IpListenEndpoint { addr: None, port })
            .map_err(|_| Error::InvalidState)?;
        let h = self.sockets.add(sock);
        self.udp_slots[i] = UdpSlot {
            handle: Some(h),
            echo,
        };
        Ok(h)
    }

    /// Send one UDP datagram from the client socket (lazily bound to an
    /// ephemeral port) to `dst:dst_port`.
    pub fn udp_send(&mut self, dst: Ipv4Address, dst_port: u16, data: &[u8]) -> Result<(), Error> {
        if data.len() > UDP_PAYLOAD_SIZE {
            return Err(Error::Truncated);
        }
        if self.udp_client.is_none() {
            let port = self.next_ephemeral();
            let h = self.udp_open_slot(MAX_UDP_SOCKETS - 1, port, false)?;
            self.udp_client = Some(h);
        }
        let h = self.udp_client.ok_or(Error::NoSocket)?;
        let sock = self.sockets.get_mut::<udp::Socket>(h);
        sock.send_slice(data, IpEndpoint::new(IpAddress::Ipv4(dst), dst_port))
            .map_err(|_| Error::InvalidState)?;
        Ok(())
    }

    /// Receive one datagram on the client socket; None when nothing is pending.
    pub fn udp_recv(&mut self, buf: &mut [u8]) -> Option<(usize, IpEndpoint)> {
        let h = self.udp_client?;
        let sock = self.sockets.get_mut::<udp::Socket>(h);
        sock.recv_slice(buf)
            .ok()
            .map(|(n, meta)| (n, meta.endpoint))
    }
}
