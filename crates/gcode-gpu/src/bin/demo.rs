//! The dead simple test app's server: serves the built page (`demo/dist`) and turns
//! an uploaded G-code file into the binary toolpath. Standard library only.
//!
//!   gcode-gpu-demo [--port 9300]      serve http://127.0.0.1:9300
//!   gcode-gpu-demo --bench FILE...    time parse + encode, print one line per file

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Instant;

const DIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/demo/dist");
/// Largest upload taken.
const MAX_BODY: usize = 1 << 30;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--bench") {
        for file in &args[1..] {
            bench(Path::new(file));
        }
        return;
    }
    let port = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(9300);
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("can't listen on 127.0.0.1:{port}: {e}");
            std::process::exit(1);
        }
    };
    println!("gcode-gpu demo on http://127.0.0.1:{port}");
    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || {
            if let Err(e) = serve(stream) {
                eprintln!("request failed: {e}");
            }
        });
    }
}

fn bench(path: &Path) {
    let read = Instant::now();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return;
        }
    };
    let read_ms = read.elapsed().as_secs_f64() * 1e3;
    let t0 = Instant::now();
    let toolpath = gcode_gpu::parse(&bytes);
    let parse_ms = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = Instant::now();
    let out = gcode_gpu::encode(&toolpath);
    let encode_ms = t1.elapsed().as_secs_f64() * 1e3;
    println!(
        "{}: {:.1} MB, read {read_ms:.0} ms, parse {parse_ms:.0} ms, encode {encode_ms:.0} ms; {} moves ({} arc lines), {} layers, {:.1} MB out",
        path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
        bytes.len() as f64 / 1e6,
        toolpath.moves.len(),
        toolpath.arc_lines,
        toolpath.layers.len(),
        out.len() as f64 / 1e6,
    );
}

fn serve(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut out = stream;
    match (method, target) {
        ("POST", "/parse") => {
            if length > MAX_BODY {
                return reply(
                    &mut out,
                    "413 Payload Too Large",
                    "text/plain",
                    &[],
                    b"too big",
                );
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body)?;
            let t0 = Instant::now();
            let toolpath = gcode_gpu::parse(&body);
            let parse_ms = t0.elapsed().as_secs_f64() * 1e3;
            let bytes = gcode_gpu::encode(&toolpath);
            let total_ms = t0.elapsed().as_secs_f64() * 1e3;
            let timing = format!("parse;dur={parse_ms:.1}, total;dur={total_ms:.1}");
            reply(
                &mut out,
                "200 OK",
                "application/octet-stream",
                &[("Server-Timing", &timing)],
                &bytes,
            )
        }
        ("GET", path) => {
            let path = path.split('?').next().unwrap_or("/");
            let rel = if path == "/" {
                "index.html"
            } else {
                path.trim_start_matches('/')
            };
            match static_file(rel) {
                Some((bytes, kind)) => reply(&mut out, "200 OK", kind, &[], &bytes),
                None => reply(
                    &mut out,
                    "404 Not Found",
                    "text/plain",
                    &[],
                    b"not found (built the page? see README)",
                ),
            }
        }
        _ => reply(&mut out, "405 Method Not Allowed", "text/plain", &[], b""),
    }
}

/// A file under `demo/dist`, never outside it.
fn static_file(rel: &str) -> Option<(Vec<u8>, &'static str)> {
    if rel.split('/').any(|p| p == ".." || p.is_empty()) {
        return None;
    }
    let path: PathBuf = Path::new(DIST).join(rel);
    let bytes = std::fs::read(&path).ok()?;
    let kind = match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    };
    Some((bytes, kind))
}

fn reply(
    out: &mut TcpStream,
    status: &str,
    kind: &str,
    extra: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(body)?;
    out.flush()
}
