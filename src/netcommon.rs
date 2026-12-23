//! Client-side networking: a background thread that owns a tokio runtime,
//! holds the WebSocket connection to the game server and bridges messages to
//! the render thread through plain channels.
//!
//! The render thread never blocks: `recv_all()` drains whatever arrived.
//! Commands go out through an unbounded tokio channel; events come back
//! through an unbounded std channel (send never blocks).

use std::sync::mpsc::{Receiver, Sender};

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use crate::netmap::{cmd_to_c2s, first_to_c2s, s2c_to_event, NetBackend};
use crate::protocol::{C2S, S2C};

type WsSink = futures_util::stream::SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, WsMsg>;

pub use crate::netmap::{parse_server_addr, FirstCmd, NetCmd, NetEvent};

pub struct NetClient {
    cmd_tx: tokio::sync::mpsc::UnboundedSender<NetCmd>,
    evt_rx: Receiver<NetEvent>,
}

impl NetClient {
    /// Spawn the network thread and connect. Errors here are only about the
    /// thread/runtime itself; socket errors arrive as ConnectFailed events.
    pub fn spawn(host: &str, port: u16, first: FirstCmd) -> std::io::Result<NetClient> {
        let (evt_tx, evt_rx) = std::sync::mpsc::channel::<NetEvent>();
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<NetCmd>();
        let host = host.to_string();
        std::thread::Builder::new()
            .name("monopoly-net".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build();
                let rt = match rt {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = evt_tx.send(NetEvent::ConnectFailed(format!("runtime: {}", e)));
                        return;
                    }
                };
                rt.block_on(run(host, port, first, evt_tx, &mut cmd_rx));
            })
            .map(|_| NetClient { cmd_tx, evt_rx })
    }

}

impl NetBackend for NetClient {
    fn send(&self, cmd: NetCmd) {
        let _ = self.cmd_tx.send(cmd);
    }

    fn recv_all(&self) -> Vec<NetEvent> {
        let mut out = Vec::new();
        loop {
            match self.evt_rx.try_recv() {
                Ok(e) => out.push(e),
                Err(_) => break,
            }
        }
        out
    }
}

async fn send_json(sink: &mut WsSink, m: &C2S) -> Result<(), ()> {
    let txt = serde_json::to_string(m).map_err(|_| ())?;
    sink.send(WsMsg::Text(txt.into())).await.map_err(|_| ())
}

async fn run(
    host: String,
    port: u16,
    first: FirstCmd,
    evt_tx: Sender<NetEvent>,
    cmd_rx: &mut tokio::sync::mpsc::UnboundedReceiver<NetCmd>,
) {
    let url = format!("ws://{}:{}", host, port);
    let ws = match connect_async(&url).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            let _ = evt_tx.send(NetEvent::ConnectFailed(e.to_string()));
            return;
        }
    };
    let _ = evt_tx.send(NetEvent::Connected);

    let (mut sink, mut stream) = ws.split();
    // every string is sanitised before it goes on the wire; the server
    // re-validates, but a modified client should still meet clean inputs
    let c2s = first_to_c2s(first);
    if send_json(&mut sink, &c2s).await.is_err() {
        let _ = evt_tx.send(NetEvent::Disconnected);
        return;
    }

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let c = match cmd {
                    None => break,
                    Some(c) => c,
                };
                if matches!(c, NetCmd::Disconnect) {
                    // proper closing handshake so the server never sees
                    // a "connection reset without closing handshake"
                    let _ = sink.send(WsMsg::Close(None)).await;
                    break;
                }
                let out = cmd_to_c2s(c).unwrap();
                if send_json(&mut sink, &out).await.is_err() { break; }
            }
            msg = stream.next() => {
                match msg {
                    None => break,
                    Some(Err(_)) => break,
                    Some(Ok(WsMsg::Text(t))) => {
                        if let Ok(s2c) = serde_json::from_str::<S2C>(&t) {
                            if let Some(evt) = s2c_to_event(s2c) {
                                let _ = evt_tx.send(evt);
                            }
                        }
                    }
                    Some(Ok(_)) => {}
                }
            }
        }
    }
    let _ = evt_tx.send(NetEvent::Disconnected);
}
