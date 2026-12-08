//! AutoScape Tier-2 APE Extension Host (PLAN-024, Phase 4):
//!
//! Runs `EditorTabCodeRunner` plugins inside a dedicated OS subprocess
//! (`auto-scape --ape-ext-host`) communicating exclusively over bounded
//! newline-delimited JSON stdio IPC (zero shared pointers/memory).
//!
//! If the child extension host crashes or is forcefully terminated:
//! - Both pending sync and async requests resolve cleanly with
//!   `ApeError::Resource(...)` instead of deadlocking the UI/browser thread;
//! - AutoScape shell tabs and WebView2 / `app://` guest sessions stay alive;
//! - Active APE tool tabs transition to `Faulted` retaining `last_good_view`;
//! - `restart()` spawns a fresh child PID under a strictly incremented epoch.

use auto_ape::{EditorTabCodeRunner, EditorTabExecConfig, EditorTabReply, EditorTabRequest, Error as ApeError, Payload};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

const MAX_IPC_LINE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum ExtHostRequest {
    Ping {
        seq: u64,
    },
    Prepare {
        req_id: u64,
        key: String,
        payload_kind: String,
        bytes_b64: String,
    },
    Run {
        req_id: u64,
        key: String,
        req: EditorTabRequest,
        cfg: EditorTabExecConfig,
    },
    EvictPlugin {
        req_id: u64,
        plugin_id: String,
    },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum ExtHostResponse {
    Pong {
        seq: u64,
        pid: u32,
    },
    Prepared {
        req_id: u64,
        key: String,
        ok: bool,
        error: Option<String>,
    },
    RunResult {
        req_id: u64,
        elapsed_ms: u64,
        reply: Option<EditorTabReply>,
        error: Option<String>,
    },
    Evicted {
        req_id: u64,
        plugin_id: String,
    },
}

fn payload_to_str(payload: Payload) -> Result<&'static str, ApeError> {
    match payload {
        Payload::Abc => Ok("abc"),
        Payload::Source => Ok("source"),
        other => Err(ApeError::Compatibility(format!(
            "unsupported payload `{other:?}` for extension host"
        ))),
    }
}

fn str_to_payload(kind: &str) -> Result<Payload, String> {
    match kind {
        "abc" => Ok(Payload::Abc),
        "source" => Ok(Payload::Source),
        other => Err(format!("unsupported extension host payload kind `{other}`")),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, String> {
    if hex.len() % 2 != 0 {
        return Err("odd hex payload length".into());
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for chunk in hex.as_bytes().chunks_exact(2) {
        let s = std::str::from_utf8(chunk).map_err(|e| format!("hex utf8: {e}"))?;
        let b = u8::from_str_radix(s, 16).map_err(|e| format!("hex byte `{s}`: {e}"))?;
        out.push(b);
    }
    Ok(out)
}

/// Child-process main loop started when `auto-scape` is launched with `--ape-ext-host`.
pub fn run_ape_ext_host_stdio() -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let mut runners: HashMap<String, Arc<EditorTabCodeRunner>> = HashMap::new();
    let reader = BufReader::new(stdin.lock());

    for line_res in reader.lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        if line.len() > MAX_IPC_LINE_BYTES {
            return Err(format!("IPC request exceeds {MAX_IPC_LINE_BYTES} bytes"));
        }
        let req: ExtHostRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => return Err(format!("invalid extension host IPC request: {e}")),
        };
        let resp = match req {
            ExtHostRequest::Shutdown => break,
            ExtHostRequest::Ping { seq } => ExtHostResponse::Pong {
                seq,
                pid: std::process::id(),
            },
            ExtHostRequest::Prepare {
                req_id,
                key,
                payload_kind,
                bytes_b64,
            } => {
                let res = (|| -> Result<(), String> {
                    let payload = str_to_payload(&payload_kind)?;
                    let bytes = decode_hex(&bytes_b64)
                        .map_err(|e| format!("decode payload bytes: {e}"))?;
                    let runner =
                        EditorTabCodeRunner::prepare(payload, &bytes).map_err(|e| e.to_string())?;
                    runners.insert(key.clone(), Arc::new(runner));
                    Ok(())
                })();
                match res {
                    Ok(()) => ExtHostResponse::Prepared {
                        req_id,
                        key,
                        ok: true,
                        error: None,
                    },
                    Err(e) => ExtHostResponse::Prepared {
                        req_id,
                        key,
                        ok: false,
                        error: Some(e),
                    },
                }
            }
            ExtHostRequest::Run {
                req_id,
                key,
                req,
                cfg,
            } => {
                let t0 = Instant::now();
                let outcome = match runners.get(&key) {
                    Some(runner) => {
                        let cancel = AtomicBool::new(false);
                        runner.run_with_cancel(&req, &cfg, &cancel)
                    }
                    None => Err(ApeError::Resource(format!(
                        "extension host runner `{key}` not prepared"
                    ))),
                };
                let elapsed_ms = t0.elapsed().as_millis() as u64;
                match outcome {
                    Ok(reply) => ExtHostResponse::RunResult {
                        req_id,
                        elapsed_ms,
                        reply: Some(reply),
                        error: None,
                    },
                    Err(err) => ExtHostResponse::RunResult {
                        req_id,
                        elapsed_ms,
                        reply: None,
                        error: Some(err.to_string()),
                    },
                }
            }
            ExtHostRequest::EvictPlugin { req_id, plugin_id } => {
                let prefix = format!("{plugin_id}::");
                runners.retain(|k, _| !k.starts_with(&prefix));
                ExtHostResponse::Evicted { req_id, plugin_id }
            }
        };
        let encoded = serde_json::to_string(&resp)
            .map_err(|e| format!("serialize extension host response: {e}"))?;
        writeln!(out, "{encoded}").map_err(|e| format!("write extension host stdout: {e}"))?;
        out.flush()
            .map_err(|e| format!("flush extension host stdout: {e}"))?;
    }
    Ok(())
}

/// Completed async result pushed back to `AutoscapeApeHost::worker_rx`.
pub(crate) struct ExtHostAsyncCompletion {
    pub tab_id: String,
    pub req_gen: u64,
    pub plugin_id: String,
    pub elapsed_ms: u64,
    pub outcome: Result<EditorTabReply, ApeError>,
}

struct PendingAsync {
    tab_id: String,
    req_gen: u64,
    plugin_id: String,
}

enum SyncWaiter {
    Pong(mpsc::SyncSender<Result<u32, ApeError>>),
    Prepare(mpsc::SyncSender<Result<(), ApeError>>),
    Run(mpsc::SyncSender<Result<EditorTabReply, ApeError>>),
    Evict(mpsc::SyncSender<Result<(), ApeError>>),
}

struct ChildSession {
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    pid: u32,
    alive: Arc<AtomicBool>,
    pending_sync: Arc<Mutex<HashMap<u64, SyncWaiter>>>,
    pending_async: Arc<Mutex<HashMap<u64, PendingAsync>>>,
    reader_handle: Mutex<Option<JoinHandle<()>>>,
}

impl ChildSession {
    fn shutdown_and_join(&mut self) {
        if let Ok(mut guard) = self.stdin.lock() {
            if let Some(mut stdin) = guard.take() {
                if let Ok(line) = serde_json::to_string(&ExtHostRequest::Shutdown) {
                    let _ = writeln!(stdin, "{line}");
                    let _ = stdin.flush();
                }
            }
        }
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.reader_handle.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ChildSession {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

/// Parent-side supervisor for the Tier-2 shared APE extension host subprocess.
pub struct ExtensionHostProcess {
    exe_path: PathBuf,
    host_epoch: u64,
    next_req_id: AtomicU64,
    async_tx: mpsc::Sender<ExtHostAsyncCompletion>,
    prepared_keys: HashSet<String>,
    session: Option<ChildSession>,
}

impl ExtensionHostProcess {
    pub(crate) fn spawn(
        exe_path: PathBuf,
        async_tx: mpsc::Sender<ExtHostAsyncCompletion>,
    ) -> Result<Self, ApeError> {
        let mut mgr = Self {
            exe_path,
            host_epoch: 0,
            next_req_id: AtomicU64::new(1),
            async_tx,
            prepared_keys: HashSet::new(),
            session: None,
        };
        mgr.spawn_child()?;
        mgr.ping()?;
        Ok(mgr)
    }

    fn spawn_child(&mut self) -> Result<(), ApeError> {
        self.host_epoch = self.host_epoch.saturating_add(1);
        let epoch = self.host_epoch;
        let mut child = Command::new(&self.exe_path)
            .arg("--ape-ext-host")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                ApeError::Resource(format!(
                    "spawn extension host `{}`: {e}",
                    self.exe_path.display()
                ))
            })?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| ApeError::Resource("extension host missing stdin pipe".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ApeError::Resource("extension host missing stdout pipe".into()))?;

        let alive = Arc::new(AtomicBool::new(true));
        let pending_sync: Arc<Mutex<HashMap<u64, SyncWaiter>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_async: Arc<Mutex<HashMap<u64, PendingAsync>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let alive_r = Arc::clone(&alive);
        let sync_r = Arc::clone(&pending_sync);
        let async_r = Arc::clone(&pending_async);
        let tx_r = self.async_tx.clone();

        let reader_handle = thread::Builder::new()
            .name(format!("autoscape-ext-host-reader-e{epoch}"))
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line_res in reader.lines() {
                    let line = match line_res {
                        Ok(l) => l,
                        Err(_) => break,
                    };
                    if line.trim().is_empty() {
                        continue;
                    }
                    let Ok(resp) = serde_json::from_str::<ExtHostResponse>(&line) else {
                        break;
                    };
                    match resp {
                        ExtHostResponse::Pong { seq, pid } => {
                            if let Some(SyncWaiter::Pong(tx)) = sync_r.lock().unwrap().remove(&seq) {
                                let _ = tx.send(Ok(pid));
                            }
                        }
                        ExtHostResponse::Prepared {
                            req_id,
                            ok,
                            error,
                            ..
                        } => {
                            if let Some(SyncWaiter::Prepare(tx)) =
                                sync_r.lock().unwrap().remove(&req_id)
                            {
                                let res = if ok {
                                    Ok(())
                                } else {
                                    Err(ApeError::Resource(
                                        error.unwrap_or_else(|| "prepare failed".into()),
                                    ))
                                };
                                let _ = tx.send(res);
                            }
                        }
                        ExtHostResponse::RunResult {
                            req_id,
                            elapsed_ms,
                            reply,
                            error,
                        } => {
                            let outcome = match reply {
                                Some(r) => Ok(r),
                                None => Err(ApeError::Resource(
                                    error.unwrap_or_else(|| "extension host run error".into()),
                                )),
                            };
                            if let Some(SyncWaiter::Run(tx)) =
                                sync_r.lock().unwrap().remove(&req_id)
                            {
                                let _ = tx.send(outcome);
                            } else if let Some(meta) = async_r.lock().unwrap().remove(&req_id) {
                                let _ = tx_r.send(ExtHostAsyncCompletion {
                                    tab_id: meta.tab_id,
                                    req_gen: meta.req_gen,
                                    plugin_id: meta.plugin_id,
                                    elapsed_ms,
                                    outcome,
                                });
                            }
                        }
                        ExtHostResponse::Evicted { req_id, .. } => {
                            if let Some(SyncWaiter::Evict(tx)) =
                                sync_r.lock().unwrap().remove(&req_id)
                            {
                                let _ = tx.send(Ok(()));
                            }
                        }
                    }
                }
                alive_r.store(false, Ordering::Release);
                let crash_msg =
                    format!("extension host process exited unexpectedly (epoch {epoch}, pid {pid})");
                let drained_sync: Vec<SyncWaiter> =
                    sync_r.lock().unwrap().drain().map(|(_, v)| v).collect();
                for waiter in drained_sync {
                    match waiter {
                        SyncWaiter::Pong(tx) => {
                            let _ = tx.send(Err(ApeError::Resource(crash_msg.clone())));
                        }
                        SyncWaiter::Prepare(tx) => {
                            let _ = tx.send(Err(ApeError::Resource(crash_msg.clone())));
                        }
                        SyncWaiter::Run(tx) => {
                            let _ = tx.send(Err(ApeError::Resource(crash_msg.clone())));
                        }
                        SyncWaiter::Evict(tx) => {
                            let _ = tx.send(Err(ApeError::Resource(crash_msg.clone())));
                        }
                    }
                }
                let drained_async: Vec<PendingAsync> =
                    async_r.lock().unwrap().drain().map(|(_, v)| v).collect();
                for meta in drained_async {
                    let _ = tx_r.send(ExtHostAsyncCompletion {
                        tab_id: meta.tab_id,
                        req_gen: meta.req_gen,
                        plugin_id: meta.plugin_id,
                        elapsed_ms: 0,
                        outcome: Err(ApeError::Resource(crash_msg.clone())),
                    });
                }
            })
            .map_err(ApeError::Io)?;

        self.prepared_keys.clear();
        self.session = Some(ChildSession {
            child: Mutex::new(child),
            stdin: Mutex::new(Some(stdin)),
            pid,
            alive,
            pending_sync,
            pending_async,
            reader_handle: Mutex::new(Some(reader_handle)),
        });
        Ok(())
    }

    pub fn epoch(&self) -> u64 {
        self.host_epoch
    }

    pub fn pid(&self) -> Option<u32> {
        self.session.as_ref().map(|s| s.pid)
    }

    pub fn is_alive(&self) -> bool {
        let Some(sess) = &self.session else {
            return false;
        };
        if !sess.alive.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut child) = sess.child.lock() {
            if let Ok(Some(_)) = child.try_wait() {
                sess.alive.store(false, Ordering::Release);
                return false;
            }
        }
        true
    }

    fn send_request(&self, req: &ExtHostRequest) -> Result<(), ApeError> {
        let sess = self
            .session
            .as_ref()
            .ok_or_else(|| ApeError::Resource("extension host not started".into()))?;
        let line = serde_json::to_string(req).map_err(|e| ApeError::Resource(e.to_string()))?;
        let mut guard = sess.stdin.lock().unwrap();
        let stdin = guard
            .as_mut()
            .ok_or_else(|| ApeError::Resource("extension host stdin closed".into()))?;
        if writeln!(stdin, "{line}").is_err() || stdin.flush().is_err() {
            sess.alive.store(false, Ordering::Release);
            return Err(ApeError::Resource(format!(
                "extension host pipe write failed (epoch {}, pid {})",
                self.host_epoch, sess.pid
            )));
        }
        Ok(())
    }

    pub fn ping(&self) -> Result<u32, ApeError> {
        let sess = self
            .session
            .as_ref()
            .ok_or_else(|| ApeError::Resource("extension host not started".into()))?;
        let seq = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        sess.pending_sync
            .lock()
            .unwrap()
            .insert(seq, SyncWaiter::Pong(tx));
        if let Err(e) = self.send_request(&ExtHostRequest::Ping { seq }) {
            sess.pending_sync.lock().unwrap().remove(&seq);
            return Err(e);
        }
        rx.recv()
            .map_err(|_| ApeError::Resource("extension host ping channel closed".into()))?
    }

    pub fn ensure_prepared(
        &mut self,
        key: &str,
        payload: Payload,
        bytes: &[u8],
    ) -> Result<(), ApeError> {
        if !self.is_alive() {
            return Err(ApeError::Resource(format!(
                "extension host process crashed (epoch {})",
                self.host_epoch
            )));
        }
        if self.prepared_keys.contains(key) {
            return Ok(());
        }
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let payload_kind = payload_to_str(payload)?.to_string();
        let bytes_b64 = encode_hex(bytes);
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let sess = self.session.as_ref().unwrap();
            sess.pending_sync
                .lock()
                .unwrap()
                .insert(req_id, SyncWaiter::Prepare(tx));
        }
        if let Err(e) = self.send_request(&ExtHostRequest::Prepare {
            req_id,
            key: key.to_string(),
            payload_kind,
            bytes_b64,
        }) {
            if let Some(sess) = &self.session {
                sess.pending_sync.lock().unwrap().remove(&req_id);
            }
            return Err(e);
        }
        let res = rx
            .recv()
            .map_err(|_| ApeError::Resource("extension host prepare channel closed".into()))?;
        if res.is_ok() {
            self.prepared_keys.insert(key.to_string());
        }
        res
    }

    pub fn run_sync(
        &self,
        key: &str,
        req: &EditorTabRequest,
        cfg: &EditorTabExecConfig,
    ) -> Result<EditorTabReply, ApeError> {
        if !self.is_alive() {
            return Err(ApeError::Resource(format!(
                "extension host process crashed (epoch {})",
                self.host_epoch
            )));
        }
        let sess = self.session.as_ref().unwrap();
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        sess.pending_sync
            .lock()
            .unwrap()
            .insert(req_id, SyncWaiter::Run(tx));
        if let Err(e) = self.send_request(&ExtHostRequest::Run {
            req_id,
            key: key.to_string(),
            req: req.clone(),
            cfg: *cfg,
        }) {
            sess.pending_sync.lock().unwrap().remove(&req_id);
            return Err(e);
        }
        rx.recv()
            .map_err(|_| ApeError::Resource("extension host run channel closed".into()))?
    }

    pub(crate) fn submit_async(
        &self,
        tab_id: String,
        req_gen: u64,
        plugin_id: String,
        key: &str,
        req: &EditorTabRequest,
        cfg: &EditorTabExecConfig,
    ) -> Result<(), ApeError> {
        if !self.is_alive() {
            return Err(ApeError::Resource(format!(
                "extension host process crashed (epoch {})",
                self.host_epoch
            )));
        }
        let sess = self.session.as_ref().unwrap();
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        sess.pending_async.lock().unwrap().insert(
            req_id,
            PendingAsync {
                tab_id,
                req_gen,
                plugin_id,
            },
        );
        if let Err(e) = self.send_request(&ExtHostRequest::Run {
            req_id,
            key: key.to_string(),
            req: req.clone(),
            cfg: *cfg,
        }) {
            sess.pending_async.lock().unwrap().remove(&req_id);
            return Err(e);
        }
        Ok(())
    }

    pub fn evict_plugin(&mut self, plugin_id: &str) {
        let prefix = format!("{plugin_id}::");
        self.prepared_keys.retain(|k| !k.starts_with(&prefix));
        if !self.is_alive() {
            return;
        }
        if let Some(sess) = &self.session {
            let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = mpsc::sync_channel(1);
            sess.pending_sync
                .lock()
                .unwrap()
                .insert(req_id, SyncWaiter::Evict(tx));
            if self
                .send_request(&ExtHostRequest::EvictPlugin {
                    req_id,
                    plugin_id: plugin_id.to_string(),
                })
                .is_ok()
            {
                let _ = rx.recv();
            } else {
                sess.pending_sync.lock().unwrap().remove(&req_id);
            }
        }
    }

    /// Forcefully terminates the child extension host OS process (`TerminateProcess` on Windows)
    /// to simulate a hard native crash / OOM / `abort()`, waiting for reader EOF cleanup.
    pub fn force_kill_child(&mut self) -> Result<u32, ApeError> {
        let sess = self
            .session
            .as_ref()
            .ok_or_else(|| ApeError::Resource("no extension host child to kill".into()))?;
        let pid = sess.pid;
        if let Ok(mut guard) = sess.stdin.lock() {
            let _ = guard.take();
        }
        if let Ok(mut child) = sess.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = sess.reader_handle.lock().unwrap().take() {
            let _ = handle.join();
        }
        sess.alive.store(false, Ordering::Release);
        Ok(pid)
    }

    /// Rebuilds the extension host child process under a fresh epoch after a crash or shutdown.
    pub fn restart(&mut self) -> Result<(u64, u32), ApeError> {
        if let Some(mut old) = self.session.take() {
            old.shutdown_and_join();
        }
        self.spawn_child()?;
        let pid = self.ping()?;
        Ok((self.host_epoch, pid))
    }
}
