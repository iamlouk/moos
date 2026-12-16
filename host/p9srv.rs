//! p9srv.rs — the in-process 9P2000.L server for the host runner's emulated
//! virtio-9p device (--9p). Vendored from ~/dev/projects/050-9p-fs
//! (proto.rs -> p9proto.rs, fs.rs -> p9fs.rs, passthrough.rs -> p9pass.rs,
//! and the dispatch half of server.rs below, made synchronous). The
//! virtio-mmio device model in kernel/arch/host/host-virtio.cc calls
//! `moos_host_p9_rpc` per queue notification; there is no transport, just one
//! "connection" (the guest's virtqueue) with its own fid table.
//!
//! FFI (called from the C++ device model, which runs in a guest trap
//! handler): all pointers are guest-physical == host addresses.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::p9fs::{errno, File, Fs};
use crate::p9pass::Passthrough;
use crate::p9proto::{self as proto, Msg};

/// The 9P2000.L protocol version string (was client.rs::PROTOCOL_VERSION).
pub const PROTOCOL_VERSION: &str = "9P2000.L";
/// Default msize the server offers before/without negotiation.
pub const SERVER_MSIZE: u32 = 64 * 1024;
/// -EIO: returned to the device model when no reply can be produced.
const EIO: i64 = -5;

struct Fid {
    qid: proto::Qid,
    /// Some for open files, None for directories / not-yet-open fids.
    file: Option<Box<dyn File>>,
}

struct State {
    fs: Passthrough,
    fids: HashMap<u32, Fid>,
    msize: u32,
    versioned: bool,
    tag: String,
}

impl State {
    /// Forget the backend's qid state once no fid references it: the qid ->
    /// path map is only needed while a fid can still reach the qid.
    fn release(&mut self, qid: &proto::Qid) {
        if !self.fids.values().any(|f| f.qid.path == qid.path) {
            self.fs.forget(qid);
        }
    }
}

static STATE: OnceLock<Mutex<Option<State>>> = OnceLock::new();

fn state() -> &'static Mutex<Option<State>> {
    STATE.get_or_init(|| Mutex::new(None))
}

/// Initialize the server over `share` (idempotent; called by the CLI when
/// --9p is given, before boot).
pub fn init(share: &Path) -> Result<(), String> {
    let fs = Passthrough::new(share).map_err(|e| format!("{}: {}", share.display(), e))?;
    let tag = share
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "share".into());
    let mut g = state().lock().unwrap_or_else(|e| e.into_inner());
    *g = Some(State {
        fs,
        fids: HashMap::new(),
        msize: SERVER_MSIZE,
        versioned: false,
        tag,
    });
    Ok(())
}

/// An error reply: `Rlerror` carries only the errno, so the reason goes to the
/// runner's stderr where a developer debugging a host test sees it.
fn err_reply(req_tag: u16, errno: u32, msg: impl Into<String>) -> Msg {
    let msg = msg.into();
    eprintln!("moos-host 9p: {msg}");
    Msg::RLerror {
        tag: req_tag,
        errno,
    }
}

/// One message dispatch: `raw` is the full wire frame (size[4] included).
fn handle(st: &mut State, raw: &[u8]) -> Vec<u8> {
    let size = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    // the declared size is untrusted: it must fit the descriptor we were given
    if proto::check_msg_size(size as u32).is_err() || size > raw.len() {
        return proto::encode(&err_reply(
            request_tag(raw),
            errno::EPROTO,
            format!("bad frame size {size}"),
        ));
    }
    let body = &raw[proto::SIZE_LEN..size];
    match proto::decode(body) {
        Ok(req) => proto::encode(&dispatch(st, req)),
        Err(e) => proto::encode(&err_reply(request_tag(raw), errno::EPROTO, e.to_string())),
    }
}

/// The tag of a request frame, for error replies (best effort).
fn request_tag(raw: &[u8]) -> u16 {
    // frame layout: size[4] type[1] tag[2]
    const TAG_OFF: usize = proto::SIZE_LEN + 1;
    match raw.get(TAG_OFF..TAG_OFF + 2) {
        Some(t) => u16::from_le_bytes([t[0], t[1]]),
        None => proto::NOTAG,
    }
}

fn dispatch(st: &mut State, req: Msg) -> Msg {
    let t = req.tag();
    let fs = &st.fs;
    match req {
        Msg::TVersion {
            msize: req_msize,
            version,
            ..
        } => {
            if st.versioned {
                return err_reply(t, errno::EPROTO, "version already negotiated");
            }
            if version != PROTOCOL_VERSION {
                return err_reply(
                    t,
                    errno::EPROTO,
                    format!("unsupported protocol version {version}"),
                );
            }
            st.versioned = true;
            st.msize = req_msize.min(SERVER_MSIZE);
            Msg::RVersion {
                tag: t,
                msize: st.msize,
                version: PROTOCOL_VERSION.into(),
            }
        }
        Msg::TAuth { .. } => err_reply(
            t,
            errno::EPROTO,
            "authentication not supported; attach with afid = NOFID",
        ),
        Msg::TAttach { fid, afid, .. } => {
            if afid != proto::NOFID {
                return err_reply(
                    t,
                    errno::EPROTO,
                    "authentication not supported; use afid = NOFID",
                );
            }
            let qid = fs.root();
            st.fids.insert(fid, Fid { qid, file: None });
            Msg::RAttach { tag: t, qid }
        }
        Msg::TWalk {
            fid, newfid, names, ..
        } => {
            let Some(src) = st.fids.get(&fid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            if newfid != fid && st.fids.contains_key(&newfid) {
                return err_reply(t, errno::EINVAL, "fid already in use");
            }
            if names.is_empty() {
                // 0-name walk clones the fid; an open handle cannot be cloned
                // (the File trait has no try_clone) and nothing in-tree asks
                if newfid != fid {
                    if src.file.is_some() {
                        return err_reply(t, errno::EINVAL, "cannot 0-name walk an open fid");
                    }
                    let qid = src.qid;
                    st.fids.insert(newfid, Fid { qid, file: None });
                }
                return Msg::RWalk {
                    tag: t,
                    qids: Vec::new(),
                };
            }
            let mut cur = src.qid;
            let mut qids = Vec::new();
            for name in &names {
                match fs.walk(&cur, name) {
                    Ok(qid) => {
                        cur = qid;
                        qids.push(qid);
                    }
                    Err(_) => break, // partial walk: report how far we got
                }
            }
            if qids.is_empty() {
                // spec: a walk that visits nothing leaves newfid unattached
                return err_reply(t, errno::ENOENT, "no such file or directory");
            }
            st.fids.insert(
                newfid,
                Fid {
                    qid: cur,
                    file: None,
                },
            );
            Msg::RWalk { tag: t, qids }
        }
        Msg::TLOpen { fid, flags, .. } => {
            let Some(entry) = st.fids.get_mut(&fid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.lopen(&entry.qid, flags) {
                Ok(file) => {
                    entry.file = Some(file);
                    Msg::RLOpen {
                        tag: t,
                        qid: entry.qid,
                        iounit: st.msize.saturating_sub(proto::IOUNIT_SLACK),
                    }
                }
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TLCreate {
            fid,
            name,
            flags,
            mode,
            ..
        } => {
            let Some(dir_qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.lcreate(&dir_qid, &name, flags, mode) {
                Ok((qid, file)) => {
                    if let Some(f) = st.fids.get_mut(&fid) {
                        f.qid = qid;
                        f.file = Some(file);
                    }
                    Msg::RLCreate {
                        tag: t,
                        qid,
                        iounit: st.msize.saturating_sub(proto::IOUNIT_SLACK),
                    }
                }
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TMkdir {
            fid, name, mode, ..
        } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.mkdir(&qid, &name, mode) {
                Ok(qid) => Msg::RMkdir { tag: t, qid },
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TGetattr { fid, .. } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.getattr(&qid) {
                Ok(attr) => Msg::RGetattr {
                    tag: t,
                    attr: Box::new(attr),
                },
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TSetattr { fid, attr, .. } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.setattr(&qid, &attr) {
                Ok(()) => Msg::RSetattr { tag: t },
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TRead {
            fid, offset, count, ..
        } => {
            let count = count.min(st.msize.saturating_sub(proto::REPLY_DATA_HEADER_LEN));
            let Some(entry) = st.fids.get_mut(&fid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match &mut entry.file {
                Some(file) => {
                    let mut buf = vec![0u8; count as usize];
                    match file.read(offset, &mut buf) {
                        Ok(n) => {
                            buf.truncate(n);
                            Msg::RRead { tag: t, data: buf }
                        }
                        Err(e) => err_reply(t, e.errno, e.msg),
                    }
                }
                None => err_reply(
                    t,
                    errno::EINVAL,
                    "fid is not open for reading (use Treaddir on directories)",
                ),
            }
        }
        Msg::TReaddir {
            fid, offset, count, ..
        } => {
            let count = count.min(st.msize.saturating_sub(proto::REPLY_DATA_HEADER_LEN));
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.read_dir(&qid) {
                Ok(entries) => {
                    let mut buf = Vec::new();
                    for e in entries.iter().filter(|e| e.offset > offset) {
                        let start = buf.len();
                        proto::encode_dir_entry_into(&mut buf, e);
                        if buf.len() > count as usize {
                            buf.truncate(start);
                            break;
                        }
                    }
                    Msg::RReaddir { tag: t, data: buf }
                }
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TWrite {
            fid, offset, data, ..
        } => {
            let Some(entry) = st.fids.get_mut(&fid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match &mut entry.file {
                Some(file) => match file.write(offset, &data) {
                    Ok(n) => Msg::RWrite {
                        tag: t,
                        count: n as u32,
                    },
                    Err(e) => err_reply(t, e.errno, e.msg),
                },
                None => err_reply(t, errno::EINVAL, "fid is not open for writing"),
            }
        }
        Msg::TClunk { fid, .. } => {
            if let Some(entry) = st.fids.remove(&fid) {
                st.release(&entry.qid);
            }
            Msg::RClunk { tag: t }
        }
        Msg::TRemove { fid, .. } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, errno::EBADF, "unknown fid");
            };
            match fs.remove(&qid) {
                Ok(()) => {
                    st.fids.remove(&fid);
                    st.release(&qid);
                    Msg::RRemove { tag: t }
                }
                Err(e) => err_reply(t, e.errno, e.msg),
            }
        }
        Msg::TFlush { .. } => Msg::RFlush { tag: t },
        other => err_reply(
            t,
            errno::EPROTO,
            format!("unexpected message type {}", other.type_byte()),
        ),
    }
}

/// FFI: run one 9P message. `req`/`req_len` = the request descriptor bytes
/// (full frame incl. the 4-byte size), `resp`/`resp_cap` = the writeable
/// response descriptor. Returns the reply length, or a negative errno-style
/// code on a hard failure (no state to return).
///
/// # Safety
/// All pointers are guest-physical == host addresses valid for the call.
#[no_mangle]
pub unsafe extern "C" fn moos_host_p9_rpc(
    req: *const u8,
    req_len: u32,
    resp: *mut u8,
    resp_cap: u32,
) -> i64 {
    if req.is_null() || resp.is_null() || req_len < proto::MSG_HEADER_LEN as u32 {
        return EIO;
    }
    let raw = std::slice::from_raw_parts(req, req_len as usize);
    let reply = {
        let mut g = state().lock().unwrap_or_else(|e| e.into_inner());
        match g.as_mut() {
            Some(st) => handle(st, raw),
            None => return EIO, // server not initialized (--9p not given)
        }
    };
    if reply.len() as u32 > resp_cap {
        return EIO; // reply does not fit the descriptor
    }
    std::ptr::copy_nonoverlapping(reply.as_ptr(), resp, reply.len());
    reply.len() as i64
}

/// FFI: copy the mount tag (config space) into `buf`, return its length.
///
/// # Safety
/// `buf` must be valid for `cap` bytes when non-null.
#[no_mangle]
pub unsafe extern "C" fn moos_host_p9_tag(buf: *mut u8, cap: u32) -> u32 {
    let g = state().lock().unwrap_or_else(|e| e.into_inner());
    let tag = g.as_ref().map(|s| s.tag.as_str()).unwrap_or("share");
    let bytes = tag.as_bytes();
    let n = bytes.len().min(cap as usize).min(u16::MAX as usize);
    if !buf.is_null() && n > 0 {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, n);
    }
    n as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A temp share directory holding regular files, removed on drop.
    struct Share(PathBuf);

    impl Share {
        fn new(names: &[&str]) -> Share {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "moos-p9srv-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            for name in names {
                std::fs::write(dir.join(name), name.as_bytes()).unwrap();
            }
            Share(dir)
        }
    }

    impl Drop for Share {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Root fid of a fresh connection over `share`.
    const ROOT_FID: u32 = 1;

    fn state(share: &Share) -> State {
        State {
            fs: Passthrough::new(&share.0).unwrap(),
            fids: HashMap::new(),
            msize: SERVER_MSIZE,
            versioned: true,
            tag: String::new(),
        }
    }

    /// One request/reply round trip through the real dispatcher.
    fn rpc(st: &mut State, req: proto::Msg) -> proto::Msg {
        let wire = proto::encode(&req);
        let reply = handle(st, &wire);
        proto::decode(&reply[proto::SIZE_LEN..]).unwrap()
    }

    fn attach(st: &mut State, fid: u32) {
        let r = rpc(
            st,
            proto::Msg::TAttach {
                tag: 1,
                fid,
                afid: proto::NOFID,
                uname: String::new(),
                aname: String::new(),
                n_uname: 0,
            },
        );
        assert!(matches!(r, proto::Msg::RAttach { .. }), "{r:?}");
    }

    fn walk(st: &mut State, fid: u32, newfid: u32, names: &[&str]) -> proto::Msg {
        let names = names.iter().map(|n| n.to_string()).collect();
        rpc(
            st,
            proto::Msg::TWalk {
                tag: 1,
                fid,
                newfid,
                names,
            },
        )
    }

    fn clunk(st: &mut State, fid: u32) -> proto::Msg {
        rpc(st, proto::Msg::TClunk { tag: 1, fid })
    }

    /// The errno of an error reply (the only field `Rlerror` carries).
    fn rerror(msg: proto::Msg) -> u32 {
        match msg {
            proto::Msg::RLerror { errno, .. } => errno,
            other => panic!("expected Rlerror, got {other:?}"),
        }
    }

    #[test]
    fn clunk_evicts_the_qid_path_cache() {
        let files = ["a", "b", "c", "d", "e"];
        let share = Share::new(&files);
        let mut st = state(&share);
        attach(&mut st, ROOT_FID);
        for (i, name) in files.iter().enumerate() {
            let fid = ROOT_FID + 1 + i as u32;
            walk(&mut st, ROOT_FID, fid, &[name]);
            assert_eq!(st.fs.cached_paths(), 1 + i + 1, "one entry per walked file");
        }
        for i in 0..files.len() {
            clunk(&mut st, ROOT_FID + 1 + i as u32);
        }
        assert_eq!(st.fs.cached_paths(), 1, "clunked qids must not stay cached");
    }

    #[test]
    fn clunk_keeps_qids_another_fid_reaches() {
        let share = Share::new(&["a"]);
        let mut st = state(&share);
        attach(&mut st, ROOT_FID);
        walk(&mut st, ROOT_FID, 2, &["a"]);
        walk(&mut st, ROOT_FID, 3, &["a"]);
        assert_eq!(st.fs.cached_paths(), 2);
        clunk(&mut st, 2);
        assert_eq!(st.fs.cached_paths(), 2, "fid 3 still reaches the qid");
        clunk(&mut st, 3);
        assert_eq!(st.fs.cached_paths(), 1);
    }

    #[test]
    fn walk_rejects_a_used_newfid() {
        let share = Share::new(&["a"]);
        let mut st = state(&share);
        attach(&mut st, ROOT_FID);
        assert!(matches!(
            walk(&mut st, ROOT_FID, 2, &["a"]),
            proto::Msg::RWalk { .. }
        ));
        assert_eq!(rerror(walk(&mut st, ROOT_FID, 2, &["a"])), errno::EINVAL);
        // moving a fid onto itself is not an "already in use" newfid
        assert!(matches!(
            walk(&mut st, ROOT_FID, ROOT_FID, &["a"]),
            proto::Msg::RWalk { .. }
        ));
    }

    #[test]
    fn zero_name_walk_clones_an_unopened_fid_only() {
        let share = Share::new(&["a"]);
        let mut st = state(&share);
        attach(&mut st, ROOT_FID);
        let walked = match walk(&mut st, ROOT_FID, 2, &["a"]) {
            proto::Msg::RWalk { qids, .. } => qids,
            other => panic!("expected Rwalk, got {other:?}"),
        };
        match walk(&mut st, 2, 3, &[]) {
            proto::Msg::RWalk { qids, .. } => assert!(qids.is_empty(), "clone reports no qids"),
            other => panic!("expected Rwalk, got {other:?}"),
        }
        assert_eq!(st.fids[&3].qid.path, walked[0].path);
        let opened = rpc(
            &mut st,
            proto::Msg::TLOpen {
                tag: 1,
                fid: 2,
                flags: proto::oflag::O_RDONLY,
            },
        );
        assert!(matches!(opened, proto::Msg::RLOpen { .. }), "{opened:?}");
        // the clone would need File::try_clone (host fd dup), so it is refused
        assert_eq!(rerror(walk(&mut st, 2, 4, &[])), errno::EINVAL);
        assert!(!st.fids.contains_key(&4), "a refused walk attaches nothing");
        // a 0-name walk onto the fid itself is a no-op and keeps the handle
        walk(&mut st, 2, 2, &[]);
        assert!(st.fids[&2].file.is_some());
    }
}
