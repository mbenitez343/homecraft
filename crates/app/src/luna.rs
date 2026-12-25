//! Luna (LS2) calls from the TV build, after `src/luna.rs` in Luma (MIT,
//! <https://github.com/ecklf/lg-luma>): an anonymous registration on a private GLib context
//! that the calling thread drives, so a service that never answers cannot
//! block anything but that thread, and only until its deadline.

use libc::{c_char, c_int, c_ulong, c_void};
use serde_json::Value;
use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

const MAX_REPLY: usize = 2 * 1024 * 1024;

// Layout from the NDK's luna-service2/lunaservice.h.
#[repr(C)]
struct LsError {
    code: c_int,
    message: *mut c_char,
    file: *const c_char,
    line: c_int,
    function: *const c_char,
    padding: *mut c_void,
    magic: c_ulong,
}

type Callback = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> bool;

#[link(name = "luna-service2")]
unsafe extern "C" {
    fn LSErrorInit(error: *mut LsError) -> bool;
    fn LSErrorFree(error: *mut LsError);
    fn LSRegister(name: *const c_char, handle: *mut *mut c_void, error: *mut LsError) -> bool;
    fn LSUnregister(handle: *mut c_void, error: *mut LsError) -> bool;
    fn LSGmainContextAttach(handle: *mut c_void, ctx: *mut c_void, error: *mut LsError) -> bool;
    fn LSCall(
        handle: *mut c_void,
        uri: *const c_char,
        payload: *const c_char,
        callback: Callback,
        userdata: *mut c_void,
        token: *mut c_ulong,
        error: *mut LsError,
    ) -> bool;
    fn LSCallCancel(handle: *mut c_void, token: c_ulong, error: *mut LsError) -> bool;
    fn LSMessageGetPayload(message: *mut c_void) -> *const c_char;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_main_context_new() -> *mut c_void;
    fn g_main_context_iteration(ctx: *mut c_void, may_block: c_int) -> c_int;
    fn g_main_context_unref(ctx: *mut c_void);
}

impl LsError {
    fn new() -> Self {
        // SAFETY: zero is a valid start; LSErrorInit then sets its cookie.
        unsafe {
            let mut e = std::mem::zeroed();
            LSErrorInit(&mut e);
            e
        }
    }

    fn describe(&self, stage: &str) -> String {
        let detail = if self.message.is_null() {
            String::new()
        } else {
            // SAFETY: LS2 owns this NUL-terminated string until LSErrorFree.
            unsafe { CStr::from_ptr(self.message) }
                .to_string_lossy()
                .chars()
                .take(240)
                .collect()
        };
        format!("LS2 {stage} failed ({}): {detail}", self.code)
    }
}

impl Drop for LsError {
    fn drop(&mut self) {
        // SAFETY: initialised in new(), freed once.
        unsafe { LSErrorFree(self) };
    }
}

type Replies = VecDeque<Result<Value, String>>;

extern "C" fn receive(_: *mut c_void, message: *mut c_void, userdata: *mut c_void) -> bool {
    if message.is_null() || userdata.is_null() {
        return true;
    }
    // SAFETY: LS2 calls this only while the owning thread iterates the
    // connection's context, and the queue outlives the connection.
    unsafe {
        let replies = &mut *userdata.cast::<Replies>();
        let payload = LSMessageGetPayload(message);
        replies.push_back(if payload.is_null() {
            Err("Luna reply has no payload".into())
        } else {
            let size = libc::strnlen(payload, MAX_REPLY + 1);
            if size > MAX_REPLY {
                Err("Luna reply is too large".into())
            } else {
                let bytes = std::slice::from_raw_parts(payload.cast::<u8>(), size);
                serde_json::from_slice(bytes).map_err(|e| format!("invalid Luna JSON: {e}"))
            }
        });
    }
    true
}

struct Connection {
    handle: *mut c_void,
    ctx: *mut c_void,
    replies: Option<Box<Replies>>,
}

impl Connection {
    fn open() -> Result<Self, String> {
        let mut c = Connection {
            handle: ptr::null_mut(),
            // SAFETY: a new context, owned by this connection.
            ctx: unsafe { g_main_context_new() },
            replies: Some(Box::default()),
        };
        if c.ctx.is_null() {
            return Err("no GLib context".into());
        }
        let mut error = LsError::new();
        // Anonymous: the hub still knows the executable and its role, and the
        // name does not collide with the one SDL registers for the app.
        // SAFETY: valid out-pointers.
        if !unsafe { LSRegister(ptr::null(), &mut c.handle, &mut error) } {
            return Err(error.describe("registration"));
        }
        // SAFETY: handle and context stay alive together until drop.
        if !unsafe { LSGmainContextAttach(c.handle, c.ctx, &mut error) } {
            return Err(error.describe("context attachment"));
        }
        Ok(c)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            let mut error = LsError::new();
            // SAFETY: unregister before the context and the queue go away.
            if !unsafe { LSUnregister(self.handle, &mut error) } {
                eprintln!("{}", error.describe("unregistration"));
                // LS2 may still call back: leak rather than leave it dangling.
                std::mem::forget(self.replies.take());
                return;
            }
        }
        if !self.ctx.is_null() {
            // SAFETY: nothing can dispatch on it any more.
            unsafe { g_main_context_unref(self.ctx) };
        }
    }
}

/// Call `uri` and hand each reply to `on_reply` until it returns false (the
/// call is over) or `timeout` passes without a reply. Blocks the calling thread.
pub fn subscribe(
    uri: &str,
    payload: &Value,
    timeout: Duration,
    mut on_reply: impl FnMut(Value) -> Result<bool, String>,
) -> Result<(), String> {
    let c_uri = CString::new(uri).map_err(|_| "invalid Luna URI")?;
    let c_payload = CString::new(payload.to_string()).map_err(|_| "invalid Luna payload")?;
    let mut conn = Connection::open()?;
    let replies: *mut Replies = conn.replies.as_deref_mut().ok_or("no reply queue")?;
    let mut token = 0;
    let mut error = LsError::new();
    // SAFETY: the strings outlive the call, the queue outlives the connection.
    if !unsafe {
        LSCall(
            conn.handle,
            c_uri.as_ptr(),
            c_payload.as_ptr(),
            receive,
            replies.cast(),
            &mut token,
            &mut error,
        )
    } {
        return Err(error.describe("call"));
    }
    let mut deadline = Instant::now() + timeout;
    let result = loop {
        // SAFETY: only this thread drives this context; never blocks.
        unsafe { g_main_context_iteration(conn.ctx, 0) };
        // SAFETY: the callback runs inside the iteration above, not now.
        let next = unsafe { (*replies).pop_front() };
        match next {
            Some(reply) => match reply.and_then(&mut on_reply) {
                Ok(true) => deadline = Instant::now() + timeout,
                Ok(false) => break Ok(()),
                Err(e) => break Err(e),
            },
            None if Instant::now() >= deadline => break Err(format!("{uri}: no answer")),
            None => thread::sleep(Duration::from_millis(10)),
        }
    };
    let mut error = LsError::new();
    // SAFETY: this connection's token. A refused cancel is harmless: the
    // connection is unregistered next.
    unsafe { LSCallCancel(conn.handle, token, &mut error) };
    result
}

/// One reply, which must say `returnValue: true`.
pub fn call(uri: &str, payload: &Value, timeout: Duration) -> Result<Value, String> {
    let mut answer = None;
    subscribe(uri, payload, timeout, |reply| {
        answer = Some(reply);
        Ok(false)
    })?;
    let reply = answer.ok_or("no reply")?;
    match reply["returnValue"].as_bool() {
        Some(true) => Ok(reply),
        _ => Err(error_text(&reply)),
    }
}

/// What a failed reply says went wrong.
pub fn error_text(reply: &Value) -> String {
    reply["errorText"]
        .as_str()
        .unwrap_or("the TV refused")
        .chars()
        .take(240)
        .collect()
}
