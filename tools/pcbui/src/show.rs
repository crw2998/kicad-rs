//! `pcbui show <command…>` — the agent's side of the presenter.
//!
//! A std-only HTTP client for a running `pcbui serve`: it POSTs the command
//! line to `/api/cmd` and prints the reply. The server runs it through the
//! same `present::Presenter::exec` the browser's buttons use, so an agent
//! "showing" a design and a human clicking around drive one shared view.
//!
//! Exit codes: 0 ok, 1 the server rejected the command, 2 usage / connection.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub fn cmd_show(args: &[String]) -> Result<(), String> {
    let (mut host, mut port) = ("127.0.0.1".to_string(), 8321u16);
    if let Ok(v) = std::env::var("PCBUI_SERVE") {
        match v.rsplit_once(':') {
            Some((h, p)) => {
                host = h.to_string();
                port = p.parse().map_err(|_| format!("bad PCBUI_SERVE port in '{v}'"))?;
            }
            None => host = v,
        }
    }
    let mut json = false;
    let mut words: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if words.is_empty() => {
                i += 1;
                host = args.get(i).ok_or("--host requires a value")?.clone();
            }
            "--port" if words.is_empty() => {
                i += 1;
                port = args.get(i).ok_or("--port requires a value")?.parse().map_err(|_| "bad --port")?;
            }
            "--json" if words.is_empty() => json = true,
            w => words.push(w),
        }
        i += 1;
    }
    if words.is_empty() {
        return Err("no command (try: pcbui show status)".into());
    }
    let line = words.join(" ");

    let body = serde_json::json!({ "cmd": line }).to_string();
    let reply = post(&host, port, "/api/cmd", &body)?;
    let v: serde_json::Value =
        serde_json::from_str(&reply).map_err(|e| format!("bad reply from server: {e}: {reply}"))?;

    if json {
        println!("{v:#}");
    } else if v.get("pages").is_some() {
        print_status(&v);
    } else if let Some(m) = v.get("message").and_then(|m| m.as_str()) {
        println!("{m}");
    }
    if v.get("ok").and_then(|o| o.as_bool()) != Some(true) {
        let e = v.get("error").and_then(|e| e.as_str()).unwrap_or("command failed");
        eprintln!("pcbui show: {e}");
        std::process::exit(1);
    }
    Ok(())
}

fn print_status(v: &serde_json::Value) {
    let p = &v["present"];
    println!("project {}  ·  {} viewer(s)", v["project"].as_str().unwrap_or("?"), v["viewers"]);
    print!("showing {}", p["title"].as_str().unwrap_or("?"));
    if let Some(f) = p["focus"].as_str() {
        print!("  (focus {f})");
    }
    println!("  [last change by {}]", p["by"].as_str().unwrap_or("?"));
    if let Some(n) = p["note"].as_str() {
        println!("caption: {n}");
    }
    if let Some(pages) = v["pages"].as_array() {
        if !pages.is_empty() {
            println!("pages:");
        }
        for pg in pages {
            let refs: Vec<&str> = pg["symbols"]
                .as_array()
                .map(|a| a.iter().filter_map(|r| r.as_str()).collect())
                .unwrap_or_default();
            let shown = if refs.len() > 12 { format!("{} … (+{})", refs[..12].join(" "), refs.len() - 12) } else { refs.join(" ") };
            println!(
                "  {:>3}  {:<24} {:<28} {}",
                pg["page"].as_str().unwrap_or(""),
                pg["path"].as_str().unwrap_or(""),
                pg["file"].as_str().unwrap_or(""),
                shown
            );
        }
    }
    if let Some(b) = v["board"].as_object() {
        let n = b.get("footprints").and_then(|f| f.as_array()).map_or(0, Vec::len);
        println!("board: {} ({n} footprints)", b.get("name").and_then(|n| n.as_str()).unwrap_or("?"));
    }
}

/// Minimal HTTP/1.1 POST; the server always answers `Connection: close`.
fn post(host: &str, port: u16, path: &str, body: &str) -> Result<String, String> {
    let mut s = TcpStream::connect((host, port))
        .map_err(|e| format!("cannot reach pcbui serve at {host}:{port}: {e} (is it running? --port / PCBUI_SERVE)"))?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&resp);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("malformed HTTP reply")?;
    if !head.starts_with("HTTP/1.1 200") {
        return Err(format!("server: {}", head.lines().next().unwrap_or(head)));
    }
    Ok(body.to_string())
}
