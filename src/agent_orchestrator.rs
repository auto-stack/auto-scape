//! Multi-Agent Parallel Workflow Runner (PLAN-036, Wave 5 of Surpass-Chrome Evolution).
//!
//! Executes multiple autonomous browser tasks concurrently across isolated ephemeral
//! headless `AutoscapeHost` instances (one host constructed per worker thread with zero
//! cross-thread COM sharing), respecting `GuardrailEngine`, `HitlHandoffManager`, AutoDown
//! distillation compression tracking, and optional `PageMemoryIndex` auto-indexing.
//!
//! Zero external crate dependencies.

use crate::ai_guardrails::{GuardrailDecision, GuardrailEngine};
use crate::ai_snapshot::capture_host_snapshot;
use crate::browser_shell::AutoscapeHost;
use crate::hitl_handoff::HitlHandoffManager;
use crate::page_memory::PageMemoryIndex;
use crate::page_tools::extract_reader_autodown;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use std::thread;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowAction {
    Snapshot,
    ClickButtonByName { name: String },
    TypeText { message: String, text: String },
    ExtractAutoDown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowTaskSpec {
    pub task_id: String,
    pub url: String,
    pub goal: String,
    #[serde(default)]
    pub raw_html: Option<String>,
    #[serde(default)]
    pub actions: Vec<WorkflowAction>,
    #[serde(default)]
    pub extract_autodown: bool,
    #[serde(default)]
    pub index_to_memory: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRunConfig {
    pub max_concurrency: usize,
    pub ephemeral_contexts: bool,
    pub respect_guardrails: bool,
    pub budget_ms: u64,
}

impl Default for WorkflowRunConfig {
    fn default() -> Self {
        Self {
            max_concurrency: 4,
            ephemeral_contexts: true,
            respect_guardrails: true,
            budget_ms: 30_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskExecutionReport {
    pub task_id: String,
    pub context_id: String,
    pub url: String,
    pub ok: bool,
    pub error: Option<String>,
    pub paused_for_hitl: bool,
    pub elapsed_ms: u64,
    pub raw_chars: usize,
    pub distilled_chars: usize,
    pub compression_ratio: f64,
    pub autodown_excerpt: Option<String>,
    pub snapshot_text: Option<String>,
    pub step_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRunReport {
    pub workflow_name: String,
    pub total_tasks: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub paused_hitl: usize,
    pub total_elapsed_ms: u64,
    pub avg_compression_ratio: f64,
    pub tasks: Vec<TaskExecutionReport>,
}

pub struct AgentOrchestrator;

impl AgentOrchestrator {
    #[allow(clippy::too_many_arguments)]
    pub fn run_workflow(
        workflow_name: &str,
        tasks: Vec<WorkflowTaskSpec>,
        cfg: WorkflowRunConfig,
        fixture_root: PathBuf,
        config_root: PathBuf,
        guardrails: &mut GuardrailEngine,
        handoff: &HitlHandoffManager,
        mut page_memory: Option<&mut PageMemoryIndex>,
    ) -> WorkflowRunReport {
        let t_all = Instant::now();
        let mut results: Vec<Option<TaskExecutionReport>> = vec![None; tasks.len()];
        let mut to_run: Vec<(usize, WorkflowTaskSpec)> = Vec::new();

        // Pre-flight guardrail & HITL pause checks on the coordinator thread.
        for (i, task) in tasks.into_iter().enumerate() {
            let ctx_id = format!("wf-{}", task.task_id);
            if handoff.is_context_paused(&ctx_id) || handoff.is_context_paused("default") {
                results[i] = Some(TaskExecutionReport {
                    task_id: task.task_id,
                    context_id: ctx_id,
                    url: task.url,
                    ok: false,
                    error: Some("paused for HITL live handoff".into()),
                    paused_for_hitl: true,
                    elapsed_ms: 0,
                    raw_chars: 0,
                    distilled_chars: 0,
                    compression_ratio: 1.0,
                    autodown_excerpt: None,
                    snapshot_text: None,
                    step_count: 0,
                });
                continue;
            }
            if cfg.respect_guardrails {
                let decision = guardrails.check_tool_call(
                    "navigate",
                    &task.url,
                    &json!({"url": task.url}),
                    None,
                );
                match decision {
                    GuardrailDecision::Allow => {}
                    GuardrailDecision::Deny { reason } => {
                        results[i] = Some(TaskExecutionReport {
                            task_id: task.task_id,
                            context_id: ctx_id,
                            url: task.url,
                            ok: false,
                            error: Some(reason),
                            paused_for_hitl: false,
                            elapsed_ms: 0,
                            raw_chars: 0,
                            distilled_chars: 0,
                            compression_ratio: 1.0,
                            autodown_excerpt: None,
                            snapshot_text: None,
                            step_count: 0,
                        });
                        continue;
                    }
                    GuardrailDecision::RequireApproval {
                        approval_id,
                        reason,
                        ..
                    } => {
                        results[i] = Some(TaskExecutionReport {
                            task_id: task.task_id,
                            context_id: ctx_id,
                            url: task.url,
                            ok: false,
                            error: Some(format!("approval required [{approval_id}]: {reason}")),
                            paused_for_hitl: false,
                            elapsed_ms: 0,
                            raw_chars: 0,
                            distilled_chars: 0,
                            compression_ratio: 1.0,
                            autodown_excerpt: None,
                            snapshot_text: None,
                            step_count: 0,
                        });
                        continue;
                    }
                }
            }
            to_run.push((i, task));
        }

        // Execute approved tasks in bounded parallel batches with isolated worker hosts.
        let batch_size = cfg.max_concurrency.max(1);
        for chunk in to_run.chunks(batch_size) {
            let mut handles = Vec::with_capacity(chunk.len());
            for (idx, task) in chunk {
                let idx = *idx;
                let task = task.clone();
                let fix_root = fixture_root.clone();
                let cfg_root = config_root.join(format!("wf-worker-{}-{}", task.task_id, idx));
                let ephemeral = cfg.ephemeral_contexts;
                let h = thread::spawn(move || {
                    let rep = run_single_task(task, fix_root, cfg_root, ephemeral);
                    (idx, rep)
                });
                handles.push(h);
            }
            for h in handles {
                if let Ok((idx, rep)) = h.join() {
                    results[idx] = Some(rep);
                }
            }
        }

        let mut tasks_out = Vec::with_capacity(results.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut paused_hitl = 0usize;
        let mut ratio_sum = 0.0f64;
        let mut ratio_cnt = 0usize;

        for (i, slot) in results.into_iter().enumerate() {
            let rep = slot.unwrap_or_else(|| TaskExecutionReport {
                task_id: format!("task-{i}"),
                context_id: format!("wf-task-{i}"),
                url: String::new(),
                ok: false,
                error: Some("worker thread panicked".into()),
                paused_for_hitl: false,
                elapsed_ms: 0,
                raw_chars: 0,
                distilled_chars: 0,
                compression_ratio: 1.0,
                autodown_excerpt: None,
                snapshot_text: None,
                step_count: 0,
            });
            if rep.ok {
                succeeded += 1;
                if let (Some(mem), Some(body)) = (page_memory.as_deref_mut(), rep.autodown_excerpt.as_deref()) {
                    let _ = mem.index_document(&rep.url, &rep.task_id, "workflow", body, false);
                }
            } else {
                failed += 1;
                if rep.paused_for_hitl {
                    paused_hitl += 1;
                }
            }
            if rep.raw_chars > 0 {
                ratio_sum += rep.compression_ratio;
                ratio_cnt += 1;
            }
            tasks_out.push(rep);
        }

        WorkflowRunReport {
            workflow_name: workflow_name.to_string(),
            total_tasks: tasks_out.len(),
            succeeded,
            failed,
            paused_hitl,
            total_elapsed_ms: t_all.elapsed().as_millis() as u64,
            avg_compression_ratio: if ratio_cnt > 0 {
                ratio_sum / (ratio_cnt as f64)
            } else {
                1.0
            },
            tasks: tasks_out,
        }
    }
}

fn run_single_task(
    task: WorkflowTaskSpec,
    fixture_root: PathBuf,
    worker_cfg_dir: PathBuf,
    ephemeral: bool,
) -> TaskExecutionReport {
    let started = Instant::now();
    let ctx_id = format!("wf-{}", task.task_id);
    let _ = std::fs::create_dir_all(&worker_cfg_dir);

    let mut raw_chars = 0usize;
    let mut distilled_chars = 0usize;
    let mut autodown_excerpt: Option<String> = None;
    let mut snapshot_text: Option<String> = None;
    let mut step_count = 0usize;
    let mut err: Option<String> = None;

    if let Some(html) = task.raw_html.as_deref() {
        raw_chars = html.chars().count();
        let art = extract_reader_autodown(&task.url, html);
        distilled_chars = art.autodown_body.chars().count();
        autodown_excerpt = Some(art.autodown_body.chars().take(1_200).collect());
        step_count += 1;
    } else {
        // Construct isolated headless host inside this worker thread (zero cross-thread COM).
        let mut host = AutoscapeHost::with_roots(fixture_root, worker_cfg_dir.clone()).with_headless(true);
        if let Err(e) = host.navigate(&task.url) {
            err = Some(e);
        } else {
            let _ = host.step();
            step_count += 1;
            let mut sid = 1u64;
            for act in &task.actions {
                step_count += 1;
                match act {
                    WorkflowAction::Snapshot => {
                        let s = capture_host_snapshot(&host, sid);
                        sid += 1;
                        raw_chars = raw_chars.max(s.compact_text.chars().count());
                        snapshot_text = Some(s.compact_text);
                    }
                    WorkflowAction::ClickButtonByName { name } => {
                        let s = capture_host_snapshot(&host, sid);
                        sid += 1;
                        let target = s
                            .nodes
                            .iter()
                            .find(|n| n.role == "button" && n.name == *name);
                        if let Some(node) = target {
                            if let crate::ai_snapshot::RefTarget::AppButton { click_index } = node.target {
                                if let Err(e) = host.click(click_index) {
                                    err = Some(e);
                                    break;
                                }
                                let _ = host.step();
                            }
                        } else {
                            err = Some(format!("button `{name}` not found"));
                            break;
                        }
                    }
                    WorkflowAction::TypeText { message, text } => {
                        if let Err(e) = host.package_input(message, 0, Some(text.clone())) {
                            err = Some(e);
                            break;
                        }
                    }
                    WorkflowAction::ExtractAutoDown => {
                        let s = capture_host_snapshot(&host, sid);
                        sid += 1;
                        distilled_chars = s.compact_text.chars().count();
                        autodown_excerpt = Some(s.compact_text.clone());
                        snapshot_text = Some(s.compact_text);
                    }
                }
            }
            if err.is_none() && snapshot_text.is_none() {
                let s = capture_host_snapshot(&host, sid);
                raw_chars = raw_chars.max(s.compact_text.chars().count());
                if task.extract_autodown && autodown_excerpt.is_none() {
                    distilled_chars = s.compact_text.chars().count();
                    autodown_excerpt = Some(s.compact_text.clone());
                }
                snapshot_text = Some(s.compact_text);
            }
        }
    }

    if ephemeral {
        let _ = std::fs::remove_dir_all(&worker_cfg_dir);
    }

    let compression_ratio = if raw_chars > 0 && distilled_chars > 0 {
        (distilled_chars as f64) / (raw_chars as f64)
    } else {
        1.0
    };

    TaskExecutionReport {
        task_id: task.task_id,
        context_id: ctx_id,
        url: task.url,
        ok: err.is_none(),
        error: err,
        paused_for_hitl: false,
        elapsed_ms: started.elapsed().as_millis() as u64,
        raw_chars,
        distilled_chars,
        compression_ratio,
        autodown_excerpt,
        snapshot_text,
        step_count,
    }
}
