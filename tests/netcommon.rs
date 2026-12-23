//! Unit tests for the client-side network helpers.

use std::time::{Duration, Instant};
use monopoly3d_lib::netmap::NetBackend;
use monopoly3d_lib::netcommon::{parse_server_addr, FirstCmd, NetClient, NetEvent};

#[test]
fn addr_plain_host() {
    let (h, p) = parse_server_addr("192.168.1.50").unwrap();
    assert_eq!(h, "192.168.1.50");
    assert_eq!(p, None);
}

#[test]
fn addr_hostname_and_case() {
    let (h, p) = parse_server_addr("  Play.Example.COM  ").unwrap();
    assert_eq!(h, "Play.Example.COM");
    assert_eq!(p, None);
}

#[test]
fn addr_strips_schemes() {
    for raw in ["ws://example.com", "wss://example.com", "http://example.com", "https://example.com"] {
        let (h, p) = parse_server_addr(raw).unwrap();
        assert_eq!(h, "example.com", "for {}", raw);
        assert_eq!(p, None);
    }
}

#[test]
fn addr_explicit_port() {
    let (h, p) = parse_server_addr("1.2.3.4:8888").unwrap();
    assert_eq!(h, "1.2.3.4");
    assert_eq!(p, Some(8888));
}

#[test]
fn addr_url_with_port_and_path() {
    let (h, p) = parse_server_addr("http://mono.example.com:7777/lobby").unwrap();
    assert_eq!(h, "mono.example.com");
    assert_eq!(p, Some(7777));
}

#[test]
fn addr_ipv6_brackets() {
    let (h, p) = parse_server_addr("[::1]:7777").unwrap();
    assert_eq!(h, "[::1]");
    assert_eq!(p, Some(7777));
    let (h2, p2) = parse_server_addr("ws://[fe80::1]").unwrap();
    assert_eq!(h2, "[fe80::1]");
    assert_eq!(p2, None);
}

#[test]
fn addr_bad_inputs() {
    assert!(parse_server_addr("").is_none());
    assert!(parse_server_addr("   ").is_none());
    assert!(parse_server_addr("ws://").is_none());
    assert!(parse_server_addr("host:notaport").is_none());
}

#[test]
fn connect_to_dead_port_reports_failure() {
    // port 1 on loopback: nothing listens there -> connect must fail fast
    let c = NetClient::spawn("127.0.0.1", 1, FirstCmd::Browse).expect("spawn");
    let start = Instant::now();
    loop {
        for ev in c.recv_all() {
            match ev {
                NetEvent::ConnectFailed(m) => {
                    assert!(!m.is_empty());
                    return;
                }
                NetEvent::Disconnected => return, // also an acceptable end-state
                _ => {}
            }
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no failure event within 10s");
        std::thread::sleep(Duration::from_millis(50));
    }
}
