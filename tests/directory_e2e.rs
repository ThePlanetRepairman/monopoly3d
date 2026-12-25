//! End-to-end test for the PUBLIC SERVER DIRECTORY feature: a mock HTTP
//! directory (real socket, real HTTP) serves a list containing one live
//! entry (the test server itself) and one dead entry; the real server
//! binary runs its directory agent and must report exactly the live one.
//! Also verifies the loopback-only SERVER info message.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMsg};

use monopoly3d_lib::protocol::{C2S, S2C};

fn text(m: &C2S) -> WsMsg {
    WsMsg::Text(serde_json::to_string(m).unwrap().into())
}

/// Kills the test server even when the test panics - no orphans.
struct ServerGuard(std::process::Child);
impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

async fn read_s2c<S>(stream: &mut S) -> Option<S2C>
where
    S: StreamExt<Item = Result<WsMsg, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        match stream.next().await {
            Some(Ok(WsMsg::Text(t))) => {
                if let Ok(m) = serde_json::from_str::<S2C>(&t) {
                    return Some(m);
                }
            }
            Some(Ok(WsMsg::Close(_))) | None => return None,
            _ => {}
        }
    }
}

/// Tiny one-shot HTTP server on an OS-assigned port: every GET answers
/// 200 with `content`. Returns its base URL. The thread blocks on accept
/// for the life of the process - harmless in a test binary.
fn spawn_mock_directory(content: String) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf); // request head; we never parse it
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                content.len(), content);
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{}/raw/e2etest", port)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn directory_lists_live_servers_and_drops_dead_ones() {
    // port range 45000+ is deliberately outside e2e.rs's 20000-39999 band
    let port = 45000 + (std::process::id() % 10000);
    let live = format!("127.0.0.1:{}", port);
    let dead = "127.0.0.1:1";
    let dir_url = spawn_mock_directory(format!("// e2e test directory\n{}\n{}\n", live, dead));

    let cfg_path = std::env::temp_dir().join(format!("monopoly3d_dir_e2e_{}.conf", std::process::id()));
    std::fs::write(&cfg_path, format!(
        "directory = true\nadvertise = false\ndirectory_url = {}\ninterval_secs = 30\n",
        dir_url)).unwrap();

    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port), "--config", cfg_path.to_str().unwrap()])
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_dir_e2e.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (mut ws, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    // 1) SERVER info answers immediately on a loopback connection
    ws.send(text(&C2S::ServerInfo)).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for ServerInfo")
        .expect("server closed the connection");
    match info {
        S2C::ServerInfo { advertising, has_key, external_ip, external_port, .. } => {
            assert!(!advertising, "advertising must default to OFF (consent)");
            assert!(!has_key, "no edit key configured in this test");
            assert_eq!(external_ip, "", "external address must start unset");
            assert!(external_port >= 1, "port must default to a usable number");
        }
        other => {
            let _ = other; // S2C has no Debug; just report the mismatch
            panic!("expected ServerInfo from loopback connection");
        }
    }

    // 2) the directory agent's first cycle runs ~3s after server start;
    //    poll C2S::Directory until the status goes LIVE
    let mut got: Option<Vec<String>> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    while tokio::time::Instant::now() < deadline && got.is_none() {
        ws.send(text(&C2S::Directory)).await.unwrap();
        loop {
            match tokio::time::timeout(Duration::from_secs(3), read_s2c(&mut ws)).await {
                Ok(Some(S2C::Directory { servers, status })) => {
                    if status == "LIVE" {
                        got = Some(servers.iter().map(|d| d.addr.clone()).collect());
                        break;
                    }
                }
                Ok(Some(_)) => continue, // other traffic: ignore
                Ok(None) => panic!("server closed the connection during polling"),
                Err(_) => break, // read timeout: ask again
            }
        }
        if got.is_none() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    let addrs = got.expect("directory never went LIVE within 40s");
    assert!(addrs.contains(&live), "live server missing from directory: {:?}", addrs);
    assert!(!addrs.iter().any(|a| a == dead), "dead entry was not removed: {:?}", addrs);

    let _ = std::fs::remove_file(&cfg_path);
    let _ = std::fs::remove_file(std::env::temp_dir().join(format!("monopoly3d-dir-cache.txt")));
}

/// SERVER-overlay admin round trip (v0.8.1): the info reply carries the
/// split address fields + LAN hint, SetExternal validates and persists,
/// SetAdvertise persists the toggle. The test server binds 127.0.0.1 and
/// the config has directory=false, so nothing here touches the network.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_menu_admin_roundtrip() {
    // 47000+ stays clear of the 45000+ directory test above (same pid ->
    // same offset base) and of e2e.rs's 20000-39999 band
    let port = 47000 + (std::process::id() % 1000);
    let cfg_path = std::env::temp_dir().join(format!("monopoly3d_srvmenu_e2e_{}.conf", std::process::id()));
    std::fs::write(&cfg_path, "directory = false\nadvertise = false\n").unwrap();
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port), "--config", cfg_path.to_str().unwrap()])
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_srvmenu_e2e.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (mut ws, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    // 1) info: the external address starts unset, the LAN hint is populated
    ws.send(text(&C2S::ServerInfo)).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for ServerInfo")
        .expect("server closed the connection");
    match info {
        S2C::ServerInfo { advertising, external_ip, lan_ip, has_key, .. } => {
            assert!(!advertising);
            assert_eq!(external_ip, "", "external address must start unset");
            assert!(!lan_ip.is_empty(), "LAN hint must be present");
            assert!(!has_key);
        }
        other => { let _ = other; panic!("expected ServerInfo"); }
    }

    // 2) a valid SetExternal is persisted and echoed back in the reply
    ws.send(text(&C2S::SetExternal { ip: "203.0.113.7".into(), port: "7777".into() })).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for ServerInfo after SetExternal")
        .expect("server closed the connection");
    match info {
        S2C::ServerInfo { external_ip, external_port, .. } => {
            assert_eq!(external_ip, "203.0.113.7");
            assert_eq!(external_port, 7777);
        }
        other => { let _ = other; panic!("expected ServerInfo"); }
    }
    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("203.0.113.7"), "config not persisted: {}", saved);

    // 3) a garbage address is rejected with a validation error
    ws.send(text(&C2S::SetExternal { ip: "bad ip;rm -rf".into(), port: "7777".into() })).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for rejection")
        .expect("server closed the connection");
    match ev {
        S2C::Err { m } => assert!(m.contains("EXTERNAL IP"), "wrong error: {}", m),
        other => { let _ = other; panic!("expected Err for bad ip"); }
    }

    // 4) port 0 is rejected (it is not an endpoint)
    ws.send(text(&C2S::SetExternal { ip: "203.0.113.7".into(), port: "0".into() })).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for rejection")
        .expect("server closed the connection");
    match ev {
        S2C::Err { m } => assert!(m.contains("PORT"), "wrong error: {}", m),
        other => { let _ = other; panic!("expected Err for port 0"); }
    }

    // 5) an empty ip clears the stored address
    ws.send(text(&C2S::SetExternal { ip: String::new(), port: "7777".into() })).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for ServerInfo after clear")
        .expect("server closed the connection");
    match info {
        S2C::ServerInfo { external_ip, .. } => assert_eq!(external_ip, ""),
        other => { let _ = other; panic!("expected ServerInfo"); }
    }

    // 6) SetAdvertise ON flips the answer AND the config file
    ws.send(text(&C2S::SetAdvertise { on: true })).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for ServerInfo after SetAdvertise")
        .expect("server closed the connection");
    match info {
        S2C::ServerInfo { advertising, .. } => assert!(advertising),
        other => { let _ = other; panic!("expected ServerInfo"); }
    }
    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("advertise = true"), "advertise not persisted: {}", saved);

    // 7) ...and back OFF again
    ws.send(text(&C2S::SetAdvertise { on: false })).await.unwrap();
    let info = tokio::time::timeout(Duration::from_secs(5), read_s2c(&mut ws)).await
        .expect("timeout waiting for ServerInfo after SetAdvertise(false)")
        .expect("server closed the connection");
    match info {
        S2C::ServerInfo { advertising, .. } => assert!(!advertising),
        other => { let _ = other; panic!("expected ServerInfo"); }
    }

    let _ = std::fs::remove_file(&cfg_path);
}
