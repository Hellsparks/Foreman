//! The dead simple test app's server: serves the built page (`demo/dist`) and turns
//! an uploaded G-code file into the binary toolpath. Standard library only.
//!
//!   gcode-gpu-demo [--port 9300]      serve http://127.0.0.1:9300
//!   gcode-gpu-demo --lan              the same on every interface (other machines)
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
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
    };
    let port = value("--port")
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(9300);
    // `--lan` listens on every interface, for a browser on another machine.
    let host = if args.iter().any(|a| a == "--lan") {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let listener = match TcpListener::bind((host, port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("can't listen on {host}:{port}: {e}");
            std::process::exit(1);
        }
    };
    println!("gcode-gpu demo on http://{host}:{port}");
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
    let mut gzipped_body = false;
    let mut takes_gzip = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if k.eq_ignore_ascii_case("content-length") {
                length = v.parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("content-encoding") {
                gzipped_body = v.eq_ignore_ascii_case("gzip");
            } else if k.eq_ignore_ascii_case("accept-encoding") {
                takes_gzip = v.to_ascii_lowercase().contains("gzip");
            }
        }
    }
    let mut out = stream;
    let (route, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, route) {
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
            // The page gzips plain G-code before sending it (5–6× smaller).
            if gzipped_body {
                let mut plain = Vec::with_capacity(body.len() * 6);
                flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut plain)?;
                body = plain;
            }
            // A sliced 3MF (`.gcode.3mf`) holds one G-code file per plate.
            let mut plates = String::new();
            if body.starts_with(b"PK\x03\x04") {
                let want = query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("plate="))
                    .and_then(|v| v.parse::<usize>().ok());
                match unzip_plate(&body, want) {
                    Ok((gcode, names)) => {
                        body = gcode;
                        plates = names.join(",");
                    }
                    Err(e) => {
                        return reply(
                            &mut out,
                            "422 Unprocessable Entity",
                            "text/plain",
                            &[],
                            e.as_bytes(),
                        )
                    }
                }
            }
            let unzip_ms = t0.elapsed().as_secs_f64() * 1e3;
            let toolpath = gcode_gpu::parse(&body);
            let parse_ms = t0.elapsed().as_secs_f64() * 1e3 - unzip_ms;
            let mut bytes = gcode_gpu::encode(&toolpath);
            let raw = bytes.len();
            let mut headers = vec![("X-Plates", plates), ("X-Raw-Bytes", raw.to_string())];
            // Over a LAN the transfer is the slow part: gzip it, fastest level.
            if takes_gzip {
                let mut gz = flate2::write::GzEncoder::new(
                    Vec::with_capacity(raw / 3),
                    flate2::Compression::fast(),
                );
                gz.write_all(&bytes)?;
                bytes = gz.finish()?;
                headers.push(("Content-Encoding", "gzip".into()));
            }
            let total_ms = t0.elapsed().as_secs_f64() * 1e3;
            headers.push((
                "Server-Timing",
                format!(
                    "unzip;dur={unzip_ms:.1}, parse;dur={parse_ms:.1}, total;dur={total_ms:.1}"
                ),
            ));
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            reply(
                &mut out,
                "200 OK",
                "application/octet-stream",
                &headers,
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

/// The G-code of one plate of a sliced 3MF (`Metadata/plate_N.gcode`): plate
/// `want`, else the first. Also every plate's number, in order.
fn unzip_plate(bytes: &[u8], want: Option<usize>) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a readable 3MF: {e}"))?;
    let mut plates: Vec<(usize, String)> = zip
        .file_names()
        .filter_map(|n| {
            let n = n.ok()?;
            let num = n
                .strip_prefix("Metadata/plate_")?
                .strip_suffix(".gcode")?
                .parse::<usize>()
                .ok()?;
            Some((num, n.to_string()))
        })
        .collect();
    plates.sort();
    let names = plates.iter().map(|(n, _)| n.to_string()).collect();
    let chosen = want
        .and_then(|w| plates.iter().find(|(n, _)| *n == w))
        .or(plates.first())
        .ok_or("this 3MF has no sliced G-code in it (Metadata/plate_N.gcode): slice and export it as .gcode.3mf")?;
    let mut file = zip.by_name(&chosen.1).map_err(|e| e.to_string())?;
    let mut gcode = Vec::with_capacity(usize::try_from(file.size()).unwrap_or(0));
    file.read_to_end(&mut gcode).map_err(|e| e.to_string())?;
    // The chosen plate goes first in the list.
    let mut names: Vec<String> = names;
    if let Some(i) = names.iter().position(|n| *n == chosen.0.to_string()) {
        let first = names.remove(i);
        names.insert(0, first);
    }
    Ok((gcode, names))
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
