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

use crate::p9fs::{File, Fs};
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

fn err_reply(req_tag: u16, msg: impl Into<String>) -> Msg {
    Msg::RError {
        tag: req_tag,
        ename: msg.into(),
    }
}

/// One message dispatch: `raw` is the full wire frame (size[4] included).
fn handle(st: &mut State, raw: &[u8]) -> Vec<u8> {
    let size = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    // the declared size is untrusted: it must fit the descriptor we were given
    let body = match proto::check_msg_size(size as u32) {
        Ok(()) if size <= raw.len() => &raw[proto::SIZE_LEN..size],
        _ => {
            return proto::encode(&err_reply(
                request_tag(raw),
                format!("bad frame size {size}"),
            ))
        }
    };
    match proto::decode(body) {
        Ok(req) => proto::encode(&dispatch(st, req)),
        Err(e) => proto::encode(&err_reply(request_tag(raw), e.to_string())),
    }
}

/// The tag of a request frame, for error replies (best effort).
fn request_tag(raw: &[u8]) -> u16 {
    match raw.get(5..7) {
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
                return err_reply(t, "version already negotiated");
            }
            if version != PROTOCOL_VERSION {
                return err_reply(t, format!("unsupported protocol version {version}"));
            }
            st.versioned = true;
            st.msize = req_msize.min(SERVER_MSIZE);
            Msg::RVersion {
                tag: t,
                msize: st.msize,
                version: PROTOCOL_VERSION.into(),
            }
        }
        Msg::TAuth { .. } => err_reply(t, "authentication not supported; attach with afid = NOFID"),
        Msg::TAttach { fid, afid, .. } => {
            if afid != proto::NOFID {
                return err_reply(t, "authentication not supported; use afid = NOFID");
            }
            let qid = fs.root();
            st.fids.insert(fid, Fid { qid, file: None });
            Msg::RAttach { tag: t, qid }
        }
        Msg::TWalk {
            fid, newfid, names, ..
        } => {
            let Some(start) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, "unknown fid");
            };
            let mut cur = start;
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
            if qids.is_empty() && !names.is_empty() {
                // spec: a walk that visits nothing leaves newfid unattached
                return err_reply(t, "no such file or directory");
            }
            let entry = Fid {
                qid: cur,
                file: None,
            };
            if newfid == fid {
                st.fids.insert(fid, entry);
            } else {
                st.fids.insert(newfid, entry);
            }
            Msg::RWalk { tag: t, qids }
        }
        Msg::TLOpen { fid, flags, .. } => {
            let Some(entry) = st.fids.get_mut(&fid) else {
                return err_reply(t, "unknown fid");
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
                Err(e) => err_reply(t, e.msg),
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
                return err_reply(t, "unknown fid");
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
                Err(e) => err_reply(t, e.msg),
            }
        }
        Msg::TMkdir {
            fid, name, mode, ..
        } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, "unknown fid");
            };
            match fs.mkdir(&qid, &name, mode) {
                Ok(qid) => Msg::RMkdir { tag: t, qid },
                Err(e) => err_reply(t, e.msg),
            }
        }
        Msg::TGetattr { fid, .. } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, "unknown fid");
            };
            match fs.getattr(&qid) {
                Ok(attr) => Msg::RGetattr {
                    tag: t,
                    attr: Box::new(attr),
                },
                Err(e) => err_reply(t, e.msg),
            }
        }
        Msg::TSetattr { fid, attr, .. } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, "unknown fid");
            };
            match fs.setattr(&qid, &attr) {
                Ok(()) => Msg::RSetattr { tag: t },
                Err(e) => err_reply(t, e.msg),
            }
        }
        Msg::TRead {
            fid, offset, count, ..
        } => {
            let count = count.min(st.msize.saturating_sub(proto::REPLY_DATA_HEADER_LEN));
            let Some(entry) = st.fids.get_mut(&fid) else {
                return err_reply(t, "unknown fid");
            };
            match &mut entry.file {
                Some(file) => {
                    let mut buf = vec![0u8; count as usize];
                    match file.read(offset, &mut buf) {
                        Ok(n) => {
                            buf.truncate(n);
                            Msg::RRead { tag: t, data: buf }
                        }
                        Err(e) => err_reply(t, e.msg),
                    }
                }
                None => err_reply(
                    t,
                    "fid is not open for reading (use Treaddir on directories)",
                ),
            }
        }
        Msg::TReaddir {
            fid, offset, count, ..
        } => {
            let count = count.min(st.msize.saturating_sub(proto::REPLY_DATA_HEADER_LEN));
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, "unknown fid");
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
                Err(e) => err_reply(t, e.msg),
            }
        }
        Msg::TWrite {
            fid, offset, data, ..
        } => {
            let Some(entry) = st.fids.get_mut(&fid) else {
                return err_reply(t, "unknown fid");
            };
            match &mut entry.file {
                Some(file) => match file.write(offset, &data) {
                    Ok(n) => Msg::RWrite {
                        tag: t,
                        count: n as u32,
                    },
                    Err(e) => err_reply(t, e.msg),
                },
                None => err_reply(t, "fid is not open for writing"),
            }
        }
        Msg::TClunk { fid, .. } => {
            st.fids.remove(&fid);
            Msg::RClunk { tag: t }
        }
        Msg::TRemove { fid, .. } => {
            let Some(qid) = st.fids.get(&fid).map(|f| f.qid) else {
                return err_reply(t, "unknown fid");
            };
            match fs.remove(&qid) {
                Ok(()) => {
                    st.fids.remove(&fid);
                    Msg::RRemove { tag: t }
                }
                Err(e) => err_reply(t, e.msg),
            }
        }
        Msg::TFlush { .. } => Msg::RFlush { tag: t },
        other => err_reply(t, format!("unexpected message type {}", other.type_byte())),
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
