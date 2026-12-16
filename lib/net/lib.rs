//! moos-net — moos(k) network stack crate: a thin `no_std`, no-heap wrapper
//! over smoltcp 0.14 (Ethernet/ARP/IPv4/ICMP/UDP/TCP). The kernel side
//! (kernel/net.cc) stays the ops/dispatch layer and drives this crate through
//! the C API in kernel.rs (cbindgen header netrs.h): the embedder supplies
//! frame rx/tx + a clock through an ops table. All buffers are fixed-size
//! statics — smoltcp is built without its `alloc` feature and this crate
//! never allocates.

#![cfg_attr(not(any(feature = "std", test)), no_std)]
// project style: acronyms fully capitalized (TCP, UDP, ICMP, ARP, IP), not
// clippy default
#![allow(clippy::upper_case_acronyms)]

#[cfg(feature = "kernel")]
pub mod kernel;
/* first: its cfg_usize! macro must be in scope for the modules below */
#[macro_use]
pub mod cfg;
pub mod stack;

use core::fmt;

/// Stack error type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// No free socket slot of the requested kind.
    NoSocket,
    /// No interface address configured yet (the `net addr` shell op).
    NoAddress,
    /// The peer did not answer / the connection attempt failed.
    Timeout,
    /// Socket closed or in a state that forbids the operation.
    InvalidState,
    /// Buffer too small / packet truncated.
    Truncated,
    /// Malformed packet.
    Malformed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Error::NoSocket => "no free socket slot",
            Error::NoAddress => "no interface address configured",
            Error::Timeout => "peer timeout",
            Error::InvalidState => "invalid socket state",
            Error::Truncated => "buffer too small",
            Error::Malformed => "malformed packet",
        };
        f.write_str(s)
    }
}

#[cfg(test)]
mod tests {
    use super::stack::{EngineStorage, MAX_TCP_SOCKETS, NetOps, NetStack, TcpState};
    use smoltcp::wire::Ipv4Address;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    type Frames = Rc<RefCell<VecDeque<Vec<u8>>>>;

    struct MockNet {
        mac: [u8; 6],
        inbox: Frames,
        outbox: Frames,
        now: Rc<RefCell<u64>>,
    }

    impl NetOps for MockNet {
        fn rx_pop(&mut self, buf: &mut [u8]) -> usize {
            match self.inbox.borrow_mut().pop_front() {
                Some(f) => {
                    let n = f.len().min(buf.len());
                    buf[..n].copy_from_slice(&f[..n]);
                    n
                }
                None => 0,
            }
        }
        fn tx_emit(&mut self, frame: &[u8]) {
            // frames addressed to our own mac loop back, like the kernel's
            // embedder does
            if frame.len() >= 6 && frame[..6] == self.mac {
                self.inbox.borrow_mut().push_back(frame.to_vec());
            } else {
                self.outbox.borrow_mut().push_back(frame.to_vec());
            }
        }
        fn now_ms(&mut self) -> u64 {
            *self.now.borrow()
        }
    }

    struct Rig {
        a: NetStack<MockNet>,
        b: NetStack<MockNet>,
        now: Rc<RefCell<u64>>,
    }

    fn rig() -> Rig {
        let ab: Frames = Rc::new(RefCell::new(VecDeque::new()));
        let ba: Frames = Rc::new(RefCell::new(VecDeque::new()));
        let now = Rc::new(RefCell::new(0u64));
        let a = NetStack::new(
            MockNet {
                mac: [0x52, 0x54, 0, 0, 0, 1],
                inbox: ba.clone(),
                outbox: ab.clone(),
                now: now.clone(),
            },
            [0x52, 0x54, 0, 0, 0, 1],
            Box::leak(Box::new(EngineStorage::new())),
            0,
        );
        let b = NetStack::new(
            MockNet {
                mac: [0x52, 0x54, 0, 0, 0, 2],
                inbox: ab.clone(),
                outbox: ba.clone(),
                now: now.clone(),
            },
            [0x52, 0x54, 0, 0, 0, 2],
            Box::leak(Box::new(EngineStorage::new())),
            0,
        );
        Rig { a, b, now }
    }

    impl Rig {
        /// Move frames between the stacks and poll both until quiet,
        /// advancing the clock 1 ms per round so timers fire.
        fn pump(&mut self, rounds: usize) {
            for _ in 0..rounds {
                *self.now.borrow_mut() += 1;
                let fa = self.a.poll();
                let fb = self.b.poll();
                if fa | fb == 0 {
                    break;
                }
            }
        }
    }

    const A_IP: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
    const B_IP: Ipv4Address = Ipv4Address::new(10, 0, 2, 16);
    const GW: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);

    #[test]
    fn tcp_loopback_echo() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        let listener = r.a.tcp_listen(9999, true).unwrap();
        let h = r.a.tcp_open(A_IP, 9999).unwrap();
        assert!(h < MAX_TCP_SOCKETS);
        r.pump(200);
        assert_eq!(
            r.a.tcp_state(h),
            TcpState::Established as i32,
            "loopback connect must establish"
        );
        assert_eq!(r.a.tcp_state(listener), TcpState::Established as i32);
        let n = r.a.tcp_send(h, b"hello tcp").unwrap();
        assert_eq!(n, 9);
        r.pump(200);
        let mut buf = [0u8; 64];
        let n = r.a.tcp_recv(h, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"hello tcp");
        r.a.tcp_close(h).unwrap();
        r.a.tcp_close(listener).unwrap(); // both FINs -> TimeWait -> swept
        r.pump(500);
        assert_eq!(r.a.tcp_state(h), -1);
        assert_eq!(r.a.tcp_state(listener), -1);
    }

    #[test]
    fn tcp_close_still_emits_queued_data() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        r.b.set_addr(B_IP, GW, 24);
        let listener = r.b.tcp_listen(9996, false).unwrap();
        let h = r.a.tcp_open(B_IP, 9996).unwrap();
        r.pump(500);
        assert_eq!(r.a.tcp_state(h), TcpState::Established as i32);
        r.a.tcp_send(h, b"bye").unwrap();
        // close right after queueing: the data segment and the FIN must both
        // still be emitted (the socket is swept only once drained)
        r.a.tcp_close(h).unwrap();
        r.pump(500);
        let mut buf = [0u8; 64];
        let n = r.b.tcp_recv(listener, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"bye");
        r.b.tcp_close(listener).unwrap();
        r.pump(500);
        assert_eq!(r.a.tcp_state(h), -1);
    }

    #[test]
    fn tcp_pair_handshake_and_data() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        r.b.set_addr(B_IP, GW, 24);
        let listener = r.b.tcp_listen(9998, false).unwrap();
        let h = r.a.tcp_open(B_IP, 9998).unwrap();
        r.pump(500);
        assert_eq!(r.a.tcp_state(h), TcpState::Established as i32);
        assert_eq!(r.b.tcp_state(listener), TcpState::Established as i32);
        r.a.tcp_send(h, b"ping").unwrap();
        r.pump(100);
        let mut buf = [0u8; 64];
        let n = r.b.tcp_recv(listener, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"ping");
        r.b.tcp_send(listener, b"pong").unwrap();
        r.pump(100);
        let n = r.a.tcp_recv(h, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"pong");
    }

    #[test]
    fn tcp_accept_handoff() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        r.b.set_addr(B_IP, GW, 24);
        let listener = r.b.tcp_listen(9997, false).unwrap();
        // still listening: accept refuses
        assert!(r.b.tcp_accept(listener).is_err());
        let h = r.a.tcp_open(B_IP, 9997).unwrap();
        r.pump(500);
        assert_eq!(r.a.tcp_state(h), TcpState::Established as i32);
        assert_eq!(r.b.tcp_state(listener), TcpState::Established as i32);
        // the listener itself became the connection
        let acc = r.b.tcp_accept(listener).unwrap();
        assert_eq!(acc, listener);
        // a consumed listener cannot accept again
        assert!(r.b.tcp_accept(listener).is_err());
        // data flows both ways on the accepted handle
        r.a.tcp_send(h, b"ping").unwrap();
        r.pump(100);
        let mut buf = [0u8; 64];
        let n = r.b.tcp_recv(acc, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"ping");
        r.b.tcp_send(acc, b"pong").unwrap();
        r.pump(100);
        let n = r.a.tcp_recv(h, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"pong");
        // a non-listener handle is not acceptable
        let h2 = r.b.tcp_open(A_IP, 9996).unwrap();
        assert!(r.b.tcp_accept(h2).is_err());
        assert!(r.b.tcp_accept(MAX_TCP_SOCKETS).is_err());
    }

    #[test]
    fn arp_ping_udp_echo() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        r.b.set_addr(B_IP, GW, 24);
        r.a.arp_request(B_IP).unwrap();
        r.pump(50);
        let mut mac = [0u8; 6];
        assert!(r.a.arp_lookup(B_IP, &mut mac));
        assert_eq!(mac, [0x52, 0x54, 0, 0, 0, 2]);

        r.a.ping_clear();
        r.a.ping(B_IP, 7).unwrap();
        r.pump(50);
        assert_eq!(r.a.ping_got(), Some(7));

        r.a.udp_open(9999, true).unwrap();
        r.a.udp_send(A_IP, 9999, b"udp hello").unwrap(); // loopback echo
        r.pump(100);
        let mut buf = [0u8; 64];
        let (n, ep) = r.a.udp_recv(&mut buf).expect("echo reply");
        assert_eq!(&buf[..n], b"udp hello");
        assert_eq!(ep.addr, smoltcp::wire::IpAddress::Ipv4(A_IP));
    }

    #[test]
    fn poll_with_synsent_does_not_hang() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        let h = r.a.tcp_open(B_IP, 9999).unwrap();
        for i in 0..200 {
            *r.now.borrow_mut() += 1;
            let f = r.a.poll();
            if i > 150 && f == 0 {
                break;
            }
        }
        assert_eq!(r.a.tcp_state(h), TcpState::SynSent as i32);
    }

    #[test]
    fn loopback_echo_frozen_clock_no_hang() {
        let mut r = rig();
        r.a.set_addr(A_IP, GW, 24);
        let _l = r.a.tcp_listen(9999, true).unwrap();
        let h = r.a.tcp_open(A_IP, 9999).unwrap();
        // frozen clock, many polls — like the kernel polling within 1 ms
        for _ in 0..5000 {
            r.a.poll();
        }
        assert_eq!(r.a.tcp_state(h), TcpState::Established as i32);
        r.a.tcp_send(h, b"hi").unwrap();
        for _ in 0..5000 {
            r.a.poll();
        }
        let mut buf = [0u8; 64];
        let n = r.a.tcp_recv(h, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"hi");
    }
}
