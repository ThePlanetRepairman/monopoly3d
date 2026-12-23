//! Browser WebSocket backend (wasm32 only).
//!
//! Same NetBackend contract as the desktop NetClient, but the transport is
//! a web-sys WebSocket on the page's main thread. Events land in a queue
//! the render loop drains every frame; commands sent before the handshake
//! completes are buffered and flushed the moment it opens.

use std::cell::RefCell;
use std::io;
use std::sync::Arc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CloseEvent, ErrorEvent, MessageEvent, WebSocket};

use crate::netmap::{cmd_to_c2s, s2c_to_event, FirstCmd, NetBackend, NetCmd, NetEvent};
use crate::protocol::S2C;

pub struct WsClient {
    ws: WebSocket,
    open: Arc<RefCell<bool>>,
    flushed: Arc<RefCell<bool>>,
    queue: Arc<RefCell<Vec<NetEvent>>>,
    pending: Arc<RefCell<Vec<NetCmd>>>,
    // The closures must outlive the calls that register them; holding the
    // JsValues keeps the JS-side function (and its captured state) alive.
    #[allow(dead_code)]
    cb_open: JsValue,
    #[allow(dead_code)]
    cb_msg: JsValue,
    #[allow(dead_code)]
    cb_err: JsValue,
    #[allow(dead_code)]
    cb_close: JsValue,
}

fn to_string(v: &JsValue) -> String {
    v.dyn_ref::<js_sys::JsString>().map(|s| s.as_string().unwrap_or_default()).unwrap_or_default()
}

impl WsClient {
    pub fn new(host: &str, port: u16, first: FirstCmd) -> io::Result<WsClient> {
        // the first command is buffered like any pre-handshake send; the
        // flush-on-open path maps it through the shared pure mapping
        let url = format!("ws://{}:{}", host, port);
        let ws = WebSocket::new(&url)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("websocket: {}", to_string(&e))))?;

        let open = Arc::new(RefCell::new(false));
        let flushed = Arc::new(RefCell::new(false));
        let queue = Arc::new(RefCell::new(Vec::new()));
        let pending = Arc::new(RefCell::new(vec![first.to_cmd()]));

        let o = open.clone();
        let cb_open = Closure::wrap(Box::new(move || {
            web_sys::console::log_1(&"BC ws:open".into());
            *o.borrow_mut() = true;
        }) as Box<dyn FnMut()>);

        let q = queue.clone();
        let cb_msg = Closure::wrap(Box::new(move |ev: MessageEvent| {
            web_sys::console::log_1(&"BC ws:msg".into());
            let txt = match ev.data().dyn_into::<js_sys::JsString>() {
                Ok(s) => s.as_string().unwrap_or_default(),
                Err(_) => String::new(), // binary frames: server never sends any
            };
            if txt.is_empty() {
                return;
            }
            if let Ok(s2c) = serde_json::from_str::<S2C>(&txt) {
                if let Some(evt) = s2c_to_event(s2c) {
                    q.borrow_mut().push(evt);
                }
            }
        }) as Box<dyn FnMut(MessageEvent)>);

        let q = queue.clone();
        let o = open.clone();
        let cb_err = Closure::wrap(Box::new(move |_e: ErrorEvent| {
            web_sys::console::log_1(&"BC ws:err".into());
            if !*o.borrow() {
                q.borrow_mut().push(NetEvent::ConnectFailed("could not connect".into()));
            }
        }) as Box<dyn FnMut(ErrorEvent)>);

        let q = queue.clone();
        let o = open.clone();
        let cb_close = Closure::wrap(Box::new(move |_e: CloseEvent| {
            web_sys::console::log_1(&"BC ws:close".into());
            if *o.borrow() {
                q.borrow_mut().push(NetEvent::Disconnected);
            } else {
                q.borrow_mut().push(NetEvent::ConnectFailed("could not connect".into()));
            }
            *o.borrow_mut() = false;
        }) as Box<dyn FnMut(CloseEvent)>);

        let (vo, vm, ve, vc) = (
            cb_open.into_js_value(), cb_msg.into_js_value(), cb_err.into_js_value(), cb_close.into_js_value(),
        );
        let f = |v: &JsValue| v.dyn_ref::<js_sys::Function>().cloned();
        ws.set_onopen(f(&vo).as_ref());
        ws.set_onmessage(f(&vm).as_ref());
        ws.set_onerror(f(&ve).as_ref());
        ws.set_onclose(f(&vc).as_ref());

        Ok(WsClient { ws, open, flushed, queue, pending, cb_open: vo, cb_msg: vm, cb_err: ve, cb_close: vc })
    }

    /// Send everything queued before the handshake, once, when it opens.
    fn flush_pending(&self) {
        if !*self.open.borrow() || *self.flushed.borrow() {
            return;
        }
        *self.flushed.borrow_mut() = true;
        let pend: Vec<NetCmd> = std::mem::take(&mut *self.pending.borrow_mut());
        for cmd in pend {
            if let Some(c2s) = cmd_to_c2s(cmd) {
                let txt = serde_json::to_string(&c2s).unwrap_or_default();
                let _ = self.ws.send_with_str(&txt);
            }
        }
    }
}

impl NetBackend for WsClient {
    fn send(&self, cmd: NetCmd) {
        if matches!(cmd, NetCmd::Disconnect) {
            // proper closing handshake, same contract as the desktop client
            self.pending.borrow_mut().clear();
            let _ = self.ws.close();
            return;
        }
        if *self.open.borrow() {
            if let Some(c2s) = cmd_to_c2s(cmd) {
                let txt = serde_json::to_string(&c2s).unwrap_or_default();
                let _ = self.ws.send_with_str(&txt);
            }
        } else {
            self.pending.borrow_mut().push(cmd);
        }
    }

    fn recv_all(&self) -> Vec<NetEvent> {
        self.flush_pending();
        std::mem::take(&mut *self.queue.borrow_mut())
    }
}
