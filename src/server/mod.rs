// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Pure-Rust multi-threaded HTTP/1.1 studio server bound strictly to 127.0.0.1.

pub mod routes;

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::history::HistoryStore;
use crate::json_obj;
use crate::ops::backends::{self, Engines};
use crate::util::{parse_query, safe_filename, sha256_hex, unique_id, AppError, AppResult, Json};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PORT: u16 = 7331;
pub const MAX_BODY_BYTES: usize = 500 * 1024 * 1024;
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
pub const RENDER_CACHE_CAP: usize = 120;

const READ_TIMEOUT: Duration = Duration::from_secs(60);
const WRITE_TIMEOUT: Duration = Duration::from_secs(120);

/// Bounded LRU-style cache of rendered PNG pages keyed by `(short_hash, page, dpi)`.
#[derive(Debug)]
pub struct RenderCache {
    map: HashMap<(String, usize, u32), (u64, Vec<u8>)>,
    seq: u64,
    cap: usize,
}

impl RenderCache {
    pub fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            seq: 0,
            cap: cap.max(1),
        }
    }

    pub fn get(&mut self, short_hash: &str, page: usize, dpi: u32) -> Option<Vec<u8>> {
        let key = (short_hash.to_string(), page, dpi);
        let next_seq = self.seq.wrapping_add(1);
        if let Some((last_used, bytes)) = self.map.get_mut(&key) {
            self.seq = next_seq;
            *last_used = next_seq;
            return Some(bytes.clone());
        }
        None
    }

    pub fn insert(&mut self, short_hash: String, page: usize, dpi: u32, png: Vec<u8>) {
        self.seq = self.seq.wrapping_add(1);
        let key = (short_hash, page, dpi);
        self.map.insert(key, (self.seq, png));
        while self.map.len() > self.cap {
            if let Some(oldest_key) = self
                .map
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            {
                self.map.remove(&oldest_key);
            } else {
                break;
            }
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Shared studio state protected by a `Mutex`.
/// Heavy PDF/rendering operations clone bytes out and drop the lock before running.
pub struct AppState {
    pub doc_bytes: Option<Vec<u8>>,
    pub doc_name: String,
    pub source_path: Option<String>,
    pub dirty: bool,
    pub history: HistoryStore,
    pub render_cache: RenderCache,
    pub last_diff: Option<(Vec<u8>, Vec<u8>)>,
    pub engines: Engines,
    pub token: String,
}

impl AppState {
    pub fn new(token: String) -> Self {
        Self {
            doc_bytes: None,
            doc_name: String::new(),
            source_path: None,
            dirty: false,
            history: HistoryStore::new(),
            render_cache: RenderCache::new(RENDER_CACHE_CAP),
            last_diff: None,
            engines: Engines::detect(),
            token,
        }
    }

    pub fn set_new_doc(
        &mut self,
        bytes: Vec<u8>,
        name: String,
        source_path: Option<String>,
        label: &str,
        page_count: usize,
    ) {
        self.history.reset(bytes.clone(), label, page_count);
        self.doc_bytes = Some(bytes);
        self.doc_name = name;
        self.source_path = source_path;
        self.dirty = false;
        self.last_diff = None;
        self.render_cache.clear();
    }

    pub fn push_revision(&mut self, bytes: Vec<u8>, label: &str, page_count: usize) {
        self.history.push(bytes.clone(), label, page_count);
        self.doc_bytes = Some(bytes);
        self.dirty = true;
    }

    pub fn current_short_hash(&self) -> Option<String> {
        self.history
            .current_entry()
            .map(|e| e.short_hash.clone())
    }
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub raw_target: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(|s| s.as_str())
    }

    pub fn query_param(&self, key: &str) -> Option<&str> {
        self.query.get(key).map(|s| s.as_str())
    }

    pub fn json_body(&self) -> AppResult<Json> {
        if self.body.is_empty() {
            return Ok(Json::obj());
        }
        let s = std::str::from_utf8(&self.body)
            .map_err(|_| AppError::parse("request body is not valid UTF-8"))?;
        if s.trim().is_empty() {
            return Ok(Json::obj());
        }
        Json::parse(s)
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub extra_headers: Vec<(String, String)>,
}

impl HttpResponse {
    pub fn json_ok(val: Json) -> Self {
        Self {
            status: 200,
            content_type: "application/json; charset=utf-8",
            body: val.to_json_string().into_bytes(),
            extra_headers: vec![("Cache-Control".to_string(), "no-store".to_string())],
        }
    }

    pub fn json_err(status: u16, code: &str, message: &str) -> Self {
        let payload = json_obj! {
            "ok" => Json::b(false),
            "error" => json_obj! {
                "code" => Json::s(code),
                "message" => Json::s(message),
            },
        };
        Self {
            status,
            content_type: "application/json; charset=utf-8",
            body: payload.to_json_string().into_bytes(),
            extra_headers: vec![("Cache-Control".to_string(), "no-store".to_string())],
        }
    }

    pub fn from_err(err: AppError) -> Self {
        Self::json_err(err.status_code(), err.code(), &err.to_string())
    }

    pub fn bytes(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body,
            extra_headers: vec![("Cache-Control".to_string(), "no-store".to_string())],
        }
    }

    pub fn download(content_type: &'static str, filename: &str, body: Vec<u8>) -> Self {
        let safe = safe_filename(filename, "document.pdf");
        Self {
            status: 200,
            content_type,
            body,
            extra_headers: vec![
                ("Cache-Control".to_string(), "no-store".to_string()),
                (
                    "Content-Disposition".to_string(),
                    format!("attachment; filename=\"{safe}\""),
                ),
            ],
        }
    }

    pub fn html(body: String) -> Self {
        Self {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: body.into_bytes(),
            extra_headers: vec![("Cache-Control".to_string(), "no-store".to_string())],
        }
    }

    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.into().into_bytes(),
            extra_headers: vec![("Cache-Control".to_string(), "no-store".to_string())],
        }
    }

    pub fn empty(status: u16) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: Vec::new(),
            extra_headers: vec![("Cache-Control".to_string(), "no-store".to_string())],
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> io::Result<()> {
        let reason = status_reason(self.status);
        write!(
            writer,
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n",
            self.status,
            reason,
            self.content_type,
            self.body.len()
        )?;
        for (k, v) in &self.extra_headers {
            write!(writer, "{k}: {v}\r\n")?;
        }
        write!(writer, "\r\n")?;
        if !self.body.is_empty() {
            writer.write_all(&self.body)?;
        }
        writer.flush()
    }
}

fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        _ => "Response",
    }
}

/// Generate a random ephemeral session token from `/dev/urandom` with pid/nanos SHA-256 fallback.
pub fn generate_token() -> String {
    let mut seed = [0u8; 32];
    let got_urandom = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .is_ok();
    if got_urandom {
        let hex = sha256_hex(&seed);
        return hex[..32].to_string();
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stack_marker = &seed as *const _ as usize;
    let entropy = format!(
        "{}:{}:{}:{}",
        std::process::id(),
        nanos,
        stack_marker,
        unique_id("rusty")
    );
    sha256_hex(entropy.as_bytes())[..32].to_string()
}

/// Constant-time string comparison for session token verification.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Parse an HTTP/1.1 request from a buffered stream, supporting `Content-Length`,
/// `Expect: 100-continue`, and basic `Transfer-Encoding: chunked`.
pub fn read_http_request<R: Read, W: Write>(
    reader: &mut BufReader<R>,
    writer: &mut W,
) -> Result<Option<HttpRequest>, HttpResponse> {
    let mut req_line = String::new();
    let n = read_bounded_line(reader, &mut req_line, 8192)?;
    if n == 0 {
        return Ok(None);
    }
    let trimmed = req_line.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut parts = trimmed.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpResponse::json_err(400, "bad_request", "missing HTTP method"))?
        .to_ascii_uppercase();
    let raw_target = parts
        .next()
        .ok_or_else(|| HttpResponse::json_err(400, "bad_request", "missing request target"))?
        .to_string();
    let version = parts
        .next()
        .ok_or_else(|| HttpResponse::json_err(400, "bad_request", "missing HTTP version"))?;
    if !version.starts_with("HTTP/1.") {
        return Err(HttpResponse::json_err(
            400,
            "bad_request",
            "unsupported HTTP version",
        ));
    }

    let (path, query) = match raw_target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query(q)),
        None => (raw_target.clone(), BTreeMap::new()),
    };

    let mut headers = BTreeMap::new();
    let mut header_bytes = req_line.len();
    loop {
        let mut line = String::new();
        let read = read_bounded_line(reader, &mut line, 16 * 1024)?;
        if read == 0 {
            return Err(HttpResponse::json_err(
                400,
                "bad_request",
                "unexpected EOF in headers",
            ));
        }
        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(HttpResponse::json_err(
                431,
                "headers_too_large",
                "request headers exceed limit",
            ));
        }
        let h = line.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        let (k, v) = h
            .split_once(':')
            .ok_or_else(|| HttpResponse::json_err(400, "bad_request", "malformed header line"))?;
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().to_string();
        headers
            .entry(key)
            .and_modify(|existing: &mut String| {
                existing.push_str(", ");
                existing.push_str(&val);
            })
            .or_insert(val);
    }

    let expect_continue = headers
        .get("expect")
        .map(|v| v.to_ascii_lowercase().contains("100-continue"))
        .unwrap_or(false);
    let is_chunked = headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);

    let content_length = if let Some(cl) = headers.get("content-length") {
        let parsed = cl.trim().parse::<usize>().map_err(|_| {
            HttpResponse::json_err(400, "bad_request", "invalid Content-Length header")
        })?;
        if parsed > MAX_BODY_BYTES {
            return Err(HttpResponse::json_err(
                413,
                "payload_too_large",
                "request body exceeds 500 MB limit",
            ));
        }
        Some(parsed)
    } else {
        None
    };

    if expect_continue && (is_chunked || content_length.unwrap_or(0) > 0) {
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }

    let body = if is_chunked {
        read_chunked_body(reader)?
    } else if let Some(len) = content_length {
        read_fixed_body(reader, len)?
    } else {
        Vec::new()
    };

    Ok(Some(HttpRequest {
        method,
        raw_target,
        path,
        query,
        headers,
        body,
    }))
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    out: &mut String,
    max_len: usize,
) -> Result<usize, HttpResponse> {
    let mut bytes = Vec::new();
    loop {
        let avail = reader
            .fill_buf()
            .map_err(|e| HttpResponse::json_err(400, "io_error", &format!("read error: {e}")))?;
        if avail.is_empty() {
            break;
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            if bytes.len() + pos + 1 > max_len {
                return Err(HttpResponse::json_err(
                    431,
                    "line_too_long",
                    "HTTP line exceeds limit",
                ));
            }
            bytes.extend_from_slice(&avail[..=pos]);
            reader.consume(pos + 1);
            break;
        } else {
            if bytes.len() + avail.len() > max_len {
                return Err(HttpResponse::json_err(
                    431,
                    "line_too_long",
                    "HTTP line exceeds limit",
                ));
            }
            let len = avail.len();
            bytes.extend_from_slice(avail);
            reader.consume(len);
        }
    }
    let count = bytes.len();
    *out = String::from_utf8(bytes)
        .map_err(|_| HttpResponse::json_err(400, "bad_request", "non-UTF-8 HTTP header"))?;
    Ok(count)
}

fn read_fixed_body<R: Read>(reader: &mut R, len: usize) -> Result<Vec<u8>, HttpResponse> {
    let mut body = Vec::new();
    let mut remaining = len;
    let mut chunk = [0u8; 64 * 1024];
    while remaining > 0 {
        let to_read = remaining.min(chunk.len());
        let n = reader
            .read(&mut chunk[..to_read])
            .map_err(|e| HttpResponse::json_err(400, "io_error", &format!("body read error: {e}")))?;
        if n == 0 {
            return Err(HttpResponse::json_err(
                400,
                "bad_request",
                "unexpected EOF reading request body",
            ));
        }
        body.extend_from_slice(&chunk[..n]);
        remaining -= n;
    }
    Ok(body)
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, HttpResponse> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = read_bounded_line(reader, &mut size_line, 4096)?;
        if n == 0 {
            return Err(HttpResponse::json_err(
                400,
                "bad_request",
                "unexpected EOF in chunked body",
            ));
        }
        let hex_part = size_line
            .trim_end_matches(['\r', '\n'])
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_size = usize::from_str_radix(hex_part, 16).map_err(|_| {
            HttpResponse::json_err(400, "bad_request", "invalid chunk size in transfer-encoding")
        })?;
        if chunk_size == 0 {
            // Drain optional trailer lines until blank line.
            loop {
                let mut trailer = String::new();
                let r = read_bounded_line(reader, &mut trailer, 8192)?;
                if r == 0 || trailer.trim_end_matches(['\r', '\n']).is_empty() {
                    break;
                }
            }
            break;
        }
        if out.len().saturating_add(chunk_size) > MAX_BODY_BYTES {
            return Err(HttpResponse::json_err(
                413,
                "payload_too_large",
                "chunked body exceeds 500 MB limit",
            ));
        }
        let piece = read_fixed_body(reader, chunk_size)?;
        out.extend_from_slice(&piece);
        // Consume trailing CRLF after chunk payload.
        let mut crlf = String::new();
        let _ = read_bounded_line(reader, &mut crlf, 16)?;
    }
    Ok(out)
}

fn bind_listener(port: u16, fallback_ephemeral: bool) -> AppResult<TcpListener> {
    let addr = format!("127.0.0.1:{port}");
    match TcpListener::bind(&addr) {
        Ok(listener) => Ok(listener),
        Err(e) if fallback_ephemeral && port != 0 => {
            TcpListener::bind("127.0.0.1:0").map_err(|e2| {
                AppError::io(format!("failed binding {addr} ({e}) and ephemeral port ({e2})"))
            })
        }
        Err(e) => Err(AppError::io(format!("failed to bind {addr}: {e}"))),
    }
}

fn inject_token_html(raw: &str, token: &str) -> String {
    if raw.contains("__RUSTY_TOKEN__") {
        return raw.replace("__RUSTY_TOKEN__", token);
    }
    let meta = format!("<meta name=\"rusty-token\" content=\"{token}\">");
    if let Some(pos) = raw.find("</head>") {
        let mut out = String::with_capacity(raw.len() + meta.len() + 1);
        out.push_str(&raw[..pos]);
        out.push_str(&meta);
        out.push('\n');
        out.push_str(&raw[pos..]);
        out
    } else if let Some(pos) = raw.find("</HEAD>") {
        let mut out = String::with_capacity(raw.len() + meta.len() + 1);
        out.push_str(&raw[..pos]);
        out.push_str(&meta);
        out.push('\n');
        out.push_str(&raw[pos..]);
        out
    } else {
        format!("{meta}\n{raw}")
    }
}

fn serve_static(path: &str, token: &str) -> Option<HttpResponse> {
    match path {
        "/" | "/index.html" => {
            let html = inject_token_html(include_str!("../../ui/index.html"), token);
            Some(HttpResponse::html(html))
        }
        "/styles.css" => Some(HttpResponse::bytes(
            200,
            "text/css; charset=utf-8",
            include_str!("../../ui/styles.css").as_bytes().to_vec(),
        )),
        "/core.js" => Some(HttpResponse::bytes(
            200,
            "application/javascript; charset=utf-8",
            include_str!("../../ui/core.js").as_bytes().to_vec(),
        )),
        "/canvas.js" => Some(HttpResponse::bytes(
            200,
            "application/javascript; charset=utf-8",
            include_str!("../../ui/canvas.js").as_bytes().to_vec(),
        )),
        "/panels.js" => Some(HttpResponse::bytes(
            200,
            "application/javascript; charset=utf-8",
            include_str!("../../ui/panels.js").as_bytes().to_vec(),
        )),
        "/palette.js" => Some(HttpResponse::bytes(
            200,
            "application/javascript; charset=utf-8",
            include_str!("../../ui/palette.js").as_bytes().to_vec(),
        )),
        "/xray.js" => Some(HttpResponse::bytes(
            200,
            "application/javascript; charset=utf-8",
            include_str!("../../ui/xray.js").as_bytes().to_vec(),
        )),
        "/diff.js" => Some(HttpResponse::bytes(
            200,
            "application/javascript; charset=utf-8",
            include_str!("../../ui/diff.js").as_bytes().to_vec(),
        )),
        "/favicon.ico" => Some(HttpResponse::empty(204)),
        _ => None,
    }
}

fn verify_api_token(req: &HttpRequest, expected: &str) -> bool {
    if let Some(hdr) = req.header("x-rusty-token") {
        if constant_time_eq(hdr.trim(), expected) {
            return true;
        }
    }
    if let Some(q) = req.query_param("t") {
        if constant_time_eq(q.trim(), expected) {
            return true;
        }
    }
    false
}

pub fn dispatch_request(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> HttpResponse {
    if req.path.starts_with("/api/") || req.path == "/api" {
        let token = match state.lock() {
            Ok(s) => s.token.clone(),
            Err(_) => {
                return HttpResponse::json_err(500, "state_error", "application state lock poisoned")
            }
        };
        if !verify_api_token(req, &token) {
            return HttpResponse::json_err(
                401,
                "unauthorized",
                "Invalid or missing session token",
            );
        }
        return routes::handle(req, state);
    }

    if req.method != "GET" && req.method != "HEAD" {
        return HttpResponse::json_err(405, "method_not_allowed", "method not allowed");
    }

    let token = match state.lock() {
        Ok(s) => s.token.clone(),
        Err(_) => {
            return HttpResponse::json_err(500, "state_error", "application state lock poisoned")
        }
    };

    if let Some(mut resp) = serve_static(&req.path, &token) {
        if req.method == "HEAD" {
            resp.body.clear();
        }
        return resp;
    }

    HttpResponse::json_err(404, "not_found", "resource not found")
}

fn handle_connection(stream: TcpStream, state: Arc<Mutex<AppState>>) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = stream.set_nodelay(true);

    let mut write_stream = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);

    let resp = match read_http_request(&mut reader, &mut write_stream) {
        Ok(Some(req)) => {
            let outcome = catch_unwind(AssertUnwindSafe(|| dispatch_request(&req, &state)));
            match outcome {
                Ok(r) => r,
                Err(_) => HttpResponse::json_err(
                    500,
                    "internal_error",
                    "request handler panicked; server recovered",
                ),
            }
        }
        Ok(None) => return,
        Err(err_resp) => err_resp,
    };

    let _ = resp.write_to(&mut write_stream);
}

fn open_browser_app(url: &str) {
    let app_arg = format!("--app={url}");
    let candidates: [(&str, [&str; 1]); 4] = [
        ("brave-browser", [app_arg.as_str()]),
        ("chromium", [app_arg.as_str()]),
        ("google-chrome", [app_arg.as_str()]),
        ("xdg-open", [url]),
    ];
    for (bin, args) in candidates {
        if Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return;
        }
    }
}

/// Start the studio HTTP/1.1 server on `127.0.0.1:<port>`.
/// When `fallback_ephemeral` is true, falls back to port 0 if the requested port is busy.
pub fn run_server(
    port: u16,
    fallback_ephemeral: bool,
    preload: Option<&str>,
    launch_app: bool,
) -> AppResult<()> {
    let token = generate_token();
    let mut app_state = AppState::new(token.clone());

    let mut preloaded_label: Option<String> = None;
    if let Some(path_str) = preload {
        let p = Path::new(path_str);
        let canonical = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let bytes = fs::read(&canonical)
            .map_err(|e| AppError::io(format!("failed to read {}: {e}", canonical.display())))?;
        let name = canonical
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("document.pdf")
            .to_string();
        let page_count = backends::pdf_page_sizes(&bytes)
            .map(|v| v.len())
            .unwrap_or(0);
        let src_path = canonical.to_string_lossy().into_owned();
        app_state.set_new_doc(
            bytes,
            name.clone(),
            Some(src_path),
            &format!("Opened {name}"),
            page_count,
        );
        preloaded_label = Some(format!("{name} ({page_count}p)"));
    }

    let listener = bind_listener(port, fallback_ephemeral)?;
    let bound_port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{bound_port}/?t={token}");

    let tty = std::io::IsTerminal::is_terminal(&std::io::stdout());
    let (acc, dim, rst) = if tty {
        ("\x1b[38;5;166m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "")
    };

    let engines_json = app_state.engines.to_json();
    let avail: Vec<&str> = engines_json
        .as_obj()
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v.as_bool() == Some(true))
                .map(|(k, _)| k.as_str())
                .collect()
        })
        .unwrap_or_default();

    println!("{acc}codename:rusty pdf{rst} {dim}v{VERSION}{rst}");
    println!("  url      {url}");
    if let Some(doc_info) = preloaded_label {
        println!("  loaded   {doc_info}");
    }
    println!(
        "  engines  {}",
        if avail.is_empty() {
            "pure-rust only".to_string()
        } else {
            avail.join(", ")
        }
    );
    println!("  {dim}ctrl-c to stop{rst}");

    if launch_app {
        open_browser_app(&url);
    }

    let shared = Arc::new(Mutex::new(app_state));
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let st = Arc::clone(&shared);
                let _ = thread::Builder::new()
                    .name("rusty-http".to_string())
                    .spawn(move || handle_connection(stream, st));
            }
            Err(e) => {
                eprintln!("accept error: {e}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_parse_get_request_and_query() {
        let raw = b"GET /api/search?q=hello+world&case=1 HTTP/1.1\r\nHost: 127.0.0.1:7331\r\nX-Rusty-Token: abc123\r\n\r\n";
        let mut reader = BufReader::new(Cursor::new(&raw[..]));
        let mut out = Vec::new();
        let req = read_http_request(&mut reader, &mut out).unwrap().unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/api/search");
        assert_eq!(req.query_param("q"), Some("hello world"));
        assert_eq!(req.query_param("case"), Some("1"));
        assert_eq!(req.header("X-RUSTY-TOKEN"), Some("abc123"));
        assert!(req.body.is_empty());
    }

    #[test]
    fn test_parse_post_content_length_and_100_continue() {
        let body = br#"{"pages":"1-2"}"#;
        let mut raw = Vec::new();
        raw.extend_from_slice(
            format!(
                "POST /api/pages/delete HTTP/1.1\r\nContent-Length: {}\r\nExpect: 100-continue\r\nContent-Type: application/json\r\n\r\n",
                body.len()
            )
            .as_bytes(),
        );
        raw.extend_from_slice(body);

        let mut reader = BufReader::new(Cursor::new(&raw[..]));
        let mut out = Vec::new();
        let req = read_http_request(&mut reader, &mut out).unwrap().unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.body, body);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "HTTP/1.1 100 Continue\r\n\r\n"
        );
        assert_eq!(req.json_body().unwrap().get_str("pages"), Some("1-2"));
    }

    #[test]
    fn test_parse_chunked_body() {
        let raw = b"POST /api/doc/upload HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-Trailer: ok\r\n\r\n";
        let mut reader = BufReader::new(Cursor::new(&raw[..]));
        let mut out = Vec::new();
        let req = read_http_request(&mut reader, &mut out).unwrap().unwrap();
        assert_eq!(req.body, b"hello world");
    }

    #[test]
    fn test_reject_oversized_content_length() {
        let raw = format!(
            "POST /api/doc/upload HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let mut reader = BufReader::new(Cursor::new(raw.as_bytes()));
        let mut out = Vec::new();
        let err = read_http_request(&mut reader, &mut out).unwrap_err();
        assert_eq!(err.status, 413);
    }

    #[test]
    fn test_constant_time_eq_and_token_injection() {
        assert!(constant_time_eq("deadbeef", "deadbeef"));
        assert!(!constant_time_eq("deadbeef", "deadbeee"));
        assert!(!constant_time_eq("short", "longer"));

        let tok = "tok12345";
        assert_eq!(
            inject_token_html("<meta content=\"__RUSTY_TOKEN__\">", tok),
            "<meta content=\"tok12345\">"
        );
        assert_eq!(
            inject_token_html("<html><head><title>x</title></head></html>", tok),
            "<html><head><title>x</title><meta name=\"rusty-token\" content=\"tok12345\">\n</head></html>"
        );
    }

    #[test]
    fn test_render_cache_lru_eviction() {
        let mut c = RenderCache::new(2);
        c.insert("h1".into(), 1, 72, vec![1]);
        c.insert("h1".into(), 2, 72, vec![2]);
        assert_eq!(c.get("h1", 1, 72), Some(vec![1])); // Touch page 1 -> page 2 becomes LRU.
        c.insert("h1".into(), 3, 72, vec![3]);
        assert_eq!(c.len(), 2);
        assert_eq!(c.get("h1", 1, 72), Some(vec![1]));
        assert_eq!(c.get("h1", 2, 72), None);
        assert_eq!(c.get("h1", 3, 72), Some(vec![3]));
    }
}
