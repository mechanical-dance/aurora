//! Tiny HTTP/1.1 server serving Prometheus text on /metrics. Bound to
//! 127.0.0.1 only. Never panics playback: any bind failure is logged once.

use std::io::{Read, Write};
use std::net::TcpListener;

pub fn serve(port: u16) {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("metrics: failed to bind 127.0.0.1:{}: {}", port, e);
            return;
        }
    };
    if let Ok(addr) = listener.local_addr() {
        eprintln!("metrics: serving on http://{}/metrics", addr);
    }
    for stream in listener.incoming() {
        let Ok(mut s) = stream else { continue };
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let path = String::from_utf8_lossy(&buf)
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();
            let ok = path == "/metrics";
            let body = if ok { crate::metrics::render() } else { String::new() };
            let status = if ok { "200 OK" } else { "404 Not Found" };
            let ctype = if ok { "text/plain; version=0.0.4" } else { "text/plain" };
            let resp = format!(
                "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status, ctype, body.len(), body
            );
            let _ = s.write_all(resp.as_bytes());
        });
    }
}
