//! Cross-process ADP v2 JSON-RPC 2.0 gateway (PLAN-027, Tier 2A).
//!
//! Zero external crate dependencies:
//! - Loopback-only HTTP (`127.0.0.1`): `GET /json/version`, `GET /json/list`, `POST /adp`
//! - Pure-Rust RFC 6455 WebSocket upgrade (`GET /ws`) with self-contained SHA-1 & Base64
//! - Newline-delimited stdio JSON-RPC 2.0 runner (`run_adp_stdio`)
//! - Pool-level `context.create`, `context.list`, `context.close` routing

use crate::adp::{execute_adp_request, AdpRequest, ADP_PROTOCOL_VERSION};
use crate::headless::{ContextCreateOptions, HeadlessContextPool};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct JsonRpcRequest {
    #[serde(default)]
    pub jsonrpc: Option<String>,
    #[serde(default)]
    pub id: Option<serde_json::Value>,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    fn ok(id: serde_json::Value, result: serde_json::Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    fn err(id: serde_json::Value, code: i32, message: String) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError { code, message }),
        }
    }
}

pub fn dispatch_jsonrpc(pool: &mut HeadlessContextPool, req: &JsonRpcRequest) -> (JsonRpcResponse, bool) {
    let id = req.id.clone().unwrap_or(serde_json::Value::Null);
    match req.method.as_str() {
        "browser.shutdown" => {
            pool.shutdown_all();
            return (JsonRpcResponse::ok(id, json!({ "shutdown": true })), true);
        }
        "context.create" => {
            let opts: ContextCreateOptions =
                serde_json::from_value(req.params.clone()).unwrap_or_default();
            return match pool.create_context(opts) {
                Ok(summary) => (
                    JsonRpcResponse::ok(id, serde_json::to_value(summary).unwrap_or(json!({}))),
                    false,
                ),
                Err(err) => (JsonRpcResponse::err(id, -32000, err), false),
            };
        }
        "context.list" => {
            let list = pool.list_contexts();
            return (
                JsonRpcResponse::ok(id, json!({ "contexts": list })),
                false,
            );
        }
        "context.close" => {
            let Some(cid) = req.params.get("context_id").and_then(|v| v.as_str()) else {
                return (
                    JsonRpcResponse::err(id, -32602, "context.close requires params.context_id".into()),
                    false,
                );
            };
            return match pool.close_context(cid) {
                Ok(()) => (JsonRpcResponse::ok(id, json!({ "closed": cid })), false),
                Err(err) => (JsonRpcResponse::err(id, -32000, err), false),
            };
        }
        _ => {}
    }

    let context_id = req
        .params
        .get("context_id")
        .and_then(|v| v.as_str())
        .unwrap_or("default")
        .to_string();
    let tab_id = req
        .params
        .get("tab_id")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize);
    let adp_req = AdpRequest {
        method: req.method.clone(),
        tab_id,
        params: req.params.clone(),
    };
    let routed = pool.with_context_mut(&context_id, |ctx| execute_adp_request(&mut ctx.host, &adp_req));
    match routed {
        Ok(resp) if resp.ok => (
            JsonRpcResponse::ok(id, serde_json::to_value(resp).unwrap_or(json!({}))),
            false,
        ),
        Ok(resp) => (JsonRpcResponse::err(id, -32000, resp.err), false),
        Err(err) => (JsonRpcResponse::err(id, -32001, err), false),
    }
}

/// Runs newline-delimited JSON-RPC 2.0 over stdio until EOF or `browser.shutdown`.
pub fn run_adp_stdio(
    pool: &mut HeadlessContextPool,
    reader: impl BufRead,
    mut writer: impl Write,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (resp, should_exit) = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
            Ok(req) => dispatch_jsonrpc(pool, &req),
            Err(err) => (
                JsonRpcResponse::err(
                    serde_json::Value::Null,
                    -32700,
                    format!("parse error: {err}"),
                ),
                false,
            ),
        };
        let encoded = serde_json::to_string(&resp)
            .unwrap_or_else(|_| "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"encode\"}}".into());
        writeln!(writer, "{encoded}")?;
        writer.flush()?;
        if should_exit {
            break;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Loopback HTTP + RFC 6455 WebSocket Gateway
// ---------------------------------------------------------------------------

pub struct AdpGatewayServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AdpGatewayServer {
    pub fn start(port: u16, pool: Arc<Mutex<HeadlessContextPool>>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("autoscape-adp-gateway".into())
            .spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            let pool_c = Arc::clone(&pool);
                            let stop_c = Arc::clone(&stop_bg);
                            let _ = thread::spawn(move || {
                                let _ = handle_connection(stream, pool_c, stop_c);
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            })?;

        Ok(Self {
            addr,
            stop,
            handle: Some(handle),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn http_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn ws_url(&self) -> String {
        format!("ws://{}/ws", self.addr)
    }

    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AdpGatewayServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_connection(
    mut stream: TcpStream,
    pool: Arc<Mutex<HeadlessContextPool>>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    let mut ws_key: Option<String> = None;
    let mut is_upgrade = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key == "sec-websocket-key" {
                ws_key = Some(val.to_string());
            } else if key == "upgrade" && val.eq_ignore_ascii_case("websocket") {
                is_upgrade = true;
            }
        }
    }

    if is_upgrade && path == "/ws" {
        if let Some(key) = ws_key {
            let accept = compute_ws_accept(&key);
            write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            )?;
            stream.flush()?;
            return serve_ws_frames(&mut reader, &mut stream, pool, stop);
        }
    }

    match (method, path) {
        ("GET", "/json/version") => {
            let body = serde_json::to_string(&json!({
                "Browser": "AutoScape",
                "Protocol-Version": ADP_PROTOCOL_VERSION,
                "webSocketDebuggerUrl": format!("ws://{}/ws", stream.local_addr()?),
            }))
            .unwrap_or_else(|_| "{}".into());
            write_http_json(&mut stream, 200, &body)
        }
        ("GET", "/json/list") => {
            let ws_url = format!("ws://{}/ws", stream.local_addr()?);
            let entries = {
                let Ok(guard) = pool.lock() else {
                    return write_http_json(&mut stream, 500, "{\"error\":\"lock poisoned\"}");
                };
                guard.list_contexts()
            };
            let body = serde_json::to_string(&json!({
                "contexts": entries,
                "webSocketDebuggerUrl": ws_url,
            }))
            .unwrap_or_else(|_| "{}".into());
            write_http_json(&mut stream, 200, &body)
        }
        ("POST", "/adp") => {
            if content_length > 4 * 1024 * 1024 {
                return write_http_json(&mut stream, 413, "{\"error\":\"payload too large\"}");
            }
            let mut buf = vec![0u8; content_length];
            reader.read_exact(&mut buf)?;
            let req_text = String::from_utf8_lossy(&buf);
            let (resp, should_stop) = match serde_json::from_str::<JsonRpcRequest>(&req_text) {
                Ok(rpc) => {
                    let Ok(mut guard) = pool.lock() else {
                        return write_http_json(&mut stream, 500, "{\"error\":\"lock poisoned\"}");
                    };
                    dispatch_jsonrpc(&mut guard, &rpc)
                }
                Err(err) => (
                    JsonRpcResponse::err(
                        serde_json::Value::Null,
                        -32700,
                        format!("parse error: {err}"),
                    ),
                    false,
                ),
            };
            let body = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
            let res = write_http_json(&mut stream, 200, &body);
            if should_stop {
                stop.store(true, Ordering::Relaxed);
            }
            res
        }
        _ => write_http_json(&mut stream, 404, "{\"error\":\"not found\"}"),
    }
}

fn write_http_json(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        413 => "Payload Too Large",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{}",
        body.len(),
        body
    )?;
    stream.flush()
}

fn serve_ws_frames(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    pool: Arc<Mutex<HeadlessContextPool>>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<()> {
    while !stop.load(Ordering::Relaxed) {
        let mut hdr = [0u8; 2];
        if reader.read_exact(&mut hdr).is_err() {
            break;
        }
        let opcode = hdr[0] & 0x0f;
        let masked = (hdr[1] & 0x80) != 0;
        let len_code = (hdr[1] & 0x7f) as u64;
        let payload_len: usize = if len_code == 126 {
            let mut ext = [0u8; 2];
            reader.read_exact(&mut ext)?;
            u16::from_be_bytes(ext) as usize
        } else if len_code == 127 {
            let mut ext = [0u8; 8];
            reader.read_exact(&mut ext)?;
            let n = u64::from_be_bytes(ext);
            if n > 4 * 1024 * 1024 {
                break;
            }
            n as usize
        } else {
            len_code as usize
        };
        let mask = if masked {
            let mut m = [0u8; 4];
            reader.read_exact(&mut m)?;
            Some(m)
        } else {
            None
        };
        let mut payload = vec![0u8; payload_len];
        reader.read_exact(&mut payload)?;
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i & 3];
            }
        }
        match opcode {
            0x8 => {
                // Close
                let _ = write_ws_frame(writer, 0x8, &[]);
                break;
            }
            0x9 => {
                // Ping -> Pong
                write_ws_frame(writer, 0xA, &payload)?;
            }
            0x1 => {
                // Text JSON-RPC request
                let text = String::from_utf8_lossy(&payload);
                let (resp, should_stop) = match serde_json::from_str::<JsonRpcRequest>(&text) {
                    Ok(rpc) => {
                        let Ok(mut guard) = pool.lock() else {
                            break;
                        };
                        dispatch_jsonrpc(&mut guard, &rpc)
                    }
                    Err(err) => (
                        JsonRpcResponse::err(
                            serde_json::Value::Null,
                            -32700,
                            format!("parse error: {err}"),
                        ),
                        false,
                    ),
                };
                let body = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
                write_ws_frame(writer, 0x1, body.as_bytes())?;
                if should_stop {
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn write_ws_frame(writer: &mut impl Write, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | (opcode & 0x0f));
    let len = payload.len();
    if len < 126 {
        header.push(len as u8);
    } else if len <= u16::MAX as usize {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    writer.write_all(&header)?;
    writer.write_all(payload)?;
    writer.flush()
}

// ---------------------------------------------------------------------------
// Self-contained RFC 6455 Sec-WebSocket-Accept (SHA-1 + Base64)
// ---------------------------------------------------------------------------

pub fn compute_ws_accept(client_key: &str) -> String {
    const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut input = String::with_capacity(client_key.len() + GUID.len());
    input.push_str(client_key.trim());
    input.push_str(GUID);
    base64_encode(&sha1_digest(input.as_bytes()))
}

fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_accept_vector() {
        assert_eq!(
            compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
