use std::collections::{BTreeMap, HashMap};
use std::io::{Error, ErrorKind};
use std::sync::Arc;

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

use super::{MAX_USAGE_LINE_BYTES, StdoutRetainer, StreamingUsageTracker};
use crate::providers::codex::AppServerPlan;
use crate::providers::live_progress::{NormalizedProgressEvent, SubagentMember, SubagentState};
use crate::providers::team_usage::MemberUsage;
use crate::tool_approvals::TurnToolApprovalContext;
use crate::turn_control_wire::{LiveToolApprovalInput, ToolApprovalOrigin, ToolApprovalVerdict};

pub struct Steer {
    pub text: String,
    pub reply: oneshot::Sender<bool>,
}

type Pending = std::pin::Pin<Box<dyn Future<Output = (Value, bool)> + Send>>;

#[derive(Default)]
struct Thread {
    turn: Option<String>,
    changes: HashMap<String, Value>,
    answer: Option<Arc<str>>,
    name: Option<Arc<str>>,
    model: Option<String>,
    usage: MemberUsage,
}

impl Thread {
    fn report(&self, id: &str, state: SubagentState, tracker: &StreamingUsageTracker) {
        if let Some(tx) = &tracker.live_progress_tx
            && !crate::mcp_schema_compat::is_class_b_disabled()
        {
            let _ = tx.send(NormalizedProgressEvent::Subagent {
                child_id: id.into(),
                parent_child_id: None,
                status: state,
                child_started: true,
                agent_type: None,
                description: self.name.clone(),
                summary: self.answer.clone(),
                stats: None,
                stop_task_id: None,
                member: Box::new(SubagentMember {
                    model: self.model.clone(),
                    usage: self.usage,
                    ..Default::default()
                }),
            });
        }
    }
}

pub(super) struct Connection {
    process: String,
    thread: Value,
    input: Value,
    leader: String,
    threads: BTreeMap<String, Thread>,
    line: Vec<u8>,
    overflow: bool,
    stopping: bool,
    leader_interrupted: bool,
    pub(super) done: bool,
    output: Option<mpsc::Sender<Value>>,
    writer: tokio::task::JoinSet<std::io::Result<()>>,
    approvals: FuturesUnordered<Pending>,
    steering: Option<mpsc::Receiver<Steer>>,
    pending: HashMap<String, oneshot::Sender<bool>>,
    answered: bool,
    usage: Value,
}

fn missing() -> Error {
    Error::new(ErrorKind::InvalidData, "Invalid app-server response")
}

impl Connection {
    pub(super) fn new(
        plan: &AppServerPlan,
        prompt: &str,
        mut stdin: tokio::process::ChildStdin,
        steering: Option<mpsc::Receiver<Steer>>,
    ) -> std::io::Result<Self> {
        let (tx, mut rx) = mpsc::channel::<Value>(128);
        let mut writer = tokio::task::JoinSet::new();
        writer.spawn(async move {
            while let Some(message) = rx.recv().await {
                let mut bytes = serde_json::to_vec(&message)?;
                bytes.push(b'\n');
                stdin.write_all(&bytes).await?;
                stdin.flush().await?;
            }
            Ok(())
        });
        let mut input = vec![json!({"type":"text","text":prompt})];
        input.extend(
            plan.images
                .iter()
                .map(|path| json!({"type":"localImage","path":path})),
        );
        let this = Self {
            process: uuid::Uuid::new_v4().simple().to_string(),
            thread: plan.thread.clone(),
            input: Value::Array(input),
            leader: String::new(),
            threads: Default::default(),
            line: vec![],
            overflow: false,
            stopping: false,
            leader_interrupted: false,
            done: false,
            output: Some(tx),
            writer,
            approvals: Default::default(),
            steering,
            pending: Default::default(),
            answered: true,
            usage: Value::Null,
        };
        this.send(json!({"id":"init","method":"initialize","params":{"clientInfo":{"name":"af-desk","version":env!("CARGO_PKG_VERSION")}}}))?;
        Ok(this)
    }

    fn send(&self, msg: Value) -> std::io::Result<()> {
        self.output
            .as_ref()
            .ok_or_else(missing)?
            .try_send(msg)
            .map_err(|_| Error::new(ErrorKind::BrokenPipe, "app-server input unavailable"))
    }

    fn interrupt(&self, thread: &str, turn: &str) -> std::io::Result<()> {
        self.send(json!({"id":uuid::Uuid::new_v4().to_string(),"method":"turn/interrupt","params":{"threadId":thread,"turnId":turn}}))
    }

    pub(super) fn stop(&mut self) {
        self.stopping = true;
        self.steering = None;
        self.pending.clear();
        self.clear_approvals();
        self.interrupt_team();
    }

    fn interrupt_team(&mut self) {
        let Some(turn) = self.threads.get(&self.leader).and_then(|t| t.turn.as_ref()) else {
            return;
        };
        if self.interrupt(&self.leader, turn).is_err() {
            return;
        }
        self.leader_interrupted = true;
        for (id, thread) in &self.threads {
            if *id != self.leader
                && let Some(turn) = &thread.turn
            {
                let _ = self.interrupt(id, turn);
            }
        }
    }

    pub(super) fn clear_approvals(&mut self) {
        self.approvals.clear();
    }

    fn finish(&mut self) {
        self.done = true;
        self.output.take();
        self.steering = None;
        self.pending.clear();
    }

    fn fail(&mut self, mut error: Value) -> Value {
        self.finish();
        if error["codexErrorInfo"] == "usageLimitExceeded" {
            error["type"] = "usage_limit_reached".into();
        }
        json!({"type":"turn.failed","error":error})
    }

    pub(super) fn waiting(&self) -> bool {
        !self.approvals.is_empty()
    }

    pub(super) async fn drive(connection: &mut Option<Self>) -> bool {
        let Some(this) = connection.as_mut().filter(|c| !c.done) else {
            return std::future::pending().await;
        };
        tokio::select! {
            Some(_) = this.writer.join_next(), if !this.writer.is_empty() => {
                this.output.take();
                false
            }
            Some((id, allow)) = this.approvals.next(), if !this.approvals.is_empty() => {
                if this.decide(id, allow).is_err() {
                    this.finish();
                    return false;
                }
                true
            }
            Some(command) = async { this.steering.as_mut()?.recv().await }, if this.steering.is_some() => {
                let turn = this.threads.get(&this.leader).and_then(|t| t.turn.as_ref());
                if let Some(turn) = turn && !command.reply.is_closed() {
                    let id = uuid::Uuid::new_v4().to_string();
                    let params = json!({"threadId":this.leader,"expectedTurnId":turn,"input":[{"type":"text","text":command.text}]});
                    if this.send(json!({"id":id,"method":"turn/steer","params":params})).is_ok() {
                        this.pending.insert(id, command.reply);
                        return true;
                    }
                }
                let _ = command.reply.send(false);
                false
            }
            else => std::future::pending().await,
        }
    }

    fn decide(&self, id: Value, allow: bool) -> std::io::Result<()> {
        let decision = if allow && !self.stopping {
            "accept"
        } else {
            "decline"
        };
        self.send(json!({"id":id,"result":{"decision":decision}}))
    }

    fn approve(
        &mut self,
        method: &str,
        id: Value,
        params: &Value,
        broker: Option<&TurnToolApprovalContext>,
    ) -> std::io::Result<()> {
        let mut input = params.clone();
        let name = match method {
            "item/commandExecution/requestApproval"
                if params["command"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty()) =>
            {
                "Bash"
            }
            "item/fileChange/requestApproval" => {
                let Some(changes) = params["threadId"]
                    .as_str()
                    .and_then(|id| self.threads.get(id))
                    .and_then(|t| t.changes.get(params["itemId"].as_str()?))
                else {
                    return self.decide(id, false);
                };
                input["changes"] = changes.clone();
                input["path"] = params["grantRoot"].clone();
                "Edit"
            }
            "item/commandExecution/requestApproval" => return self.decide(id, false),
            _ => {
                return self.send(
                    json!({"id":id,"error":{"code":-32601,"message":"Unsupported request"}}),
                );
            }
        };
        let Some(ctx) = broker.cloned() else {
            return self.decide(id, false);
        };
        let active = params["threadId"]
            .as_str()
            .and_then(|s| self.threads.get(s))
            .and_then(|t| t.turn.as_deref());
        if self.stopping
            || self.approvals.len() >= 32
            || active.is_none()
            || active != params["turnId"].as_str()
            || !id.is_i64() && !id.is_string()
        {
            return self.decide(id, false);
        }
        let request_id = format!("{}:{id}", self.process);
        self.approvals.push(Box::pin(async move {
            let verdict = ctx
                .request_approval(
                    LiveToolApprovalInput {
                        request_id: &request_id,
                        tool_name: name,
                        acp_kind: None,
                        tool_input: &input,
                        security_warning: None,
                        origin: ToolApprovalOrigin::Standard,
                    },
                    None,
                )
                .await;
            (id, verdict == ToolApprovalVerdict::Allow)
        }));
        Ok(())
    }

    pub(super) fn feed(
        &mut self,
        bytes: &[u8],
        broker: Option<&TurnToolApprovalContext>,
        tracker: &mut StreamingUsageTracker,
        stdout: &mut StdoutRetainer,
    ) {
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            if self.done {
                break;
            }
            self.overflow |= self.line.len() + piece.len() > MAX_USAGE_LINE_BYTES;
            if !self.overflow {
                self.line.extend_from_slice(piece);
            }
            if !piece.ends_with(b"\n") {
                continue;
            }
            let parsed = serde_json::from_slice::<Value>(&self.line);
            self.line.clear();
            if std::mem::take(&mut self.overflow) {
                continue;
            }
            let Ok(msg) = parsed else { continue };
            match self.receive(&msg, broker, tracker) {
                Ok(Some(record)) => {
                    let mut line = record.to_string().into_bytes();
                    line.push(b'\n');
                    tracker.feed_bytes(&line);
                    stdout.push(&line);
                }
                Err(_) if !self.stopping => self.finish(),
                _ => {}
            }
        }
    }

    fn receive(
        &mut self,
        msg: &Value,
        broker: Option<&TurnToolApprovalContext>,
        tracker: &mut StreamingUsageTracker,
    ) -> std::io::Result<Option<Value>> {
        let p = &msg["params"];
        let result = &msg["result"];
        let method = msg["method"].as_str().unwrap_or_default();
        if let Some(id) = msg.get("id") {
            if !method.is_empty() {
                self.approve(method, id.clone(), p, broker)?;
                return Ok(None);
            }
            if self.stopping && id != "turn" {
                return Ok(None);
            }
            if matches!(id.as_str(), Some("init" | "thread" | "turn"))
                && let Some(err) = msg.get("error").filter(|e| !e.is_null())
                && !self.stopping
            {
                return Ok(Some(self.fail(err.clone())));
            }
            match id.as_str().unwrap_or_default() {
                "init" => {
                    if !result.is_object() {
                        return Err(missing());
                    }
                    self.send(json!({"method":"initialized"}))?;
                    let method = if self.thread.get("threadId").is_some() {
                        "thread/resume"
                    } else {
                        "thread/start"
                    };
                    self.send(json!({"id":"thread","method":method,"params":self.thread}))?;
                }
                "thread" => {
                    self.leader = result["thread"]["id"]
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .ok_or_else(missing)?
                        .into();
                    self.threads.insert(self.leader.clone(), Thread::default());
                    self.send(json!({"id":"turn","method":"turn/start","params":{"threadId":self.leader,"input":self.input}}))?;
                    return Ok(Some(
                        json!({"type":"thread.started","thread_id":self.leader}),
                    ));
                }
                "turn" => {
                    if !self.stopping && !result["turn"]["error"].is_null() {
                        return Ok(Some(self.fail(result["turn"]["error"].clone())));
                    }
                    let turn = result["turn"]["id"].as_str().ok_or_else(missing)?;
                    self.started(&self.leader.clone(), turn, tracker)?;
                }
                key => {
                    if let Some(reply) = self.pending.remove(key) {
                        let accepted = result["turnId"].as_str().is_some_and(|id| {
                            self.threads[&self.leader].turn.as_deref() == Some(id)
                        });
                        if accepted {
                            self.answered = false;
                        } else if !msg["error"].is_object() {
                            return Ok(None);
                        }
                        let _ = reply.send(accepted);
                    }
                }
            }
            return Ok(None);
        }
        if self.leader.is_empty() {
            return Ok(None);
        }
        if method == "thread/started" {
            let t = &p["thread"];
            if let Some(id) = t["id"].as_str()
                && id != self.leader
            {
                let thread = self.threads.entry(id.into()).or_default();
                thread.name = t["agentNickname"].as_str().map(Arc::from);
                thread.model = t["model"].as_str().map(String::from);
                thread.report(id, SubagentState::Working, tracker);
            }
            return Ok(None);
        }
        let Some(id) = p["threadId"].as_str() else {
            return Ok(None);
        };
        let lead = id == self.leader;
        if method == "turn/started" {
            if let Some(turn) = p["turn"]["id"].as_str() {
                self.started(id, turn, tracker)?;
            }
            return Ok(None);
        }
        let Some(thread) = self.threads.get_mut(id) else {
            return Ok(None);
        };
        if let (Some(active), Some(event)) = (thread.turn.as_deref(), p["turnId"].as_str())
            && active != event
        {
            return Ok(None);
        }
        if method == "error" && lead && !self.stopping && p["willRetry"] != true {
            return Ok(Some(self.fail(p["error"].clone())));
        }
        if thread.turn.is_none() {
            return Ok(None);
        }
        match method {
            "turn/completed" if p["turn"]["id"].as_str() == thread.turn.as_deref() => {
                thread.turn = None;
                let status = match p["turn"]["status"].as_str() {
                    Some("completed") => SubagentState::Completed,
                    Some("interrupted") => SubagentState::Cancelled,
                    _ => SubagentState::Failed,
                };
                if !lead {
                    thread.report(id, status, tracker);
                } else if !self.stopping {
                    if status != SubagentState::Completed || !p["turn"]["error"].is_null() {
                        return Ok(Some(self.fail(p["turn"]["error"].clone())));
                    }
                    self.finish();
                    tracker.stream_terminal.unanswered_steer = !self.answered;
                    return Ok(Some(json!({"type":"turn.completed","usage":self.usage})));
                }
            }
            "thread/compacted" | "item/completed"
                if lead
                    && p["turnId"].as_str() == thread.turn.as_deref()
                    && (method == "thread/compacted"
                        || p["item"]["type"] == "contextCompaction") =>
            {
                return Ok(Some(json!({"type":"context_compacted"})));
            }
            "thread/tokenUsage/updated" => {
                let total = &p["tokenUsage"]["total"];
                if lead {
                    self.usage = total.clone();
                    return Ok(Some(
                        json!({"type":"token_count","info":{"total_token_usage":total,"last_token_usage":p["tokenUsage"]["last"]}}),
                    ));
                }
                if let Some(cells) = crate::providers::codex_team::cells(total) {
                    thread.usage = MemberUsage::Read(cells);
                    thread.report(id, SubagentState::Working, tracker);
                }
            }
            "turn/plan/updated" if lead => return Ok(Some(msg.clone())),
            "item/started" | "item/completed" => {
                let completed = method == "item/completed";
                let mut item = p["item"].clone();
                let ty = match item["type"].as_str() {
                    Some("agentMessage") if completed => {
                        if !lead {
                            thread.answer = item["text"].as_str().map(Arc::from);
                            return Ok(None);
                        }
                        if let Some(text) = item["text"].as_str().filter(|s| !s.trim().is_empty()) {
                            self.answered = true;
                            if let Some(sink) = &tracker.answer_sink
                                && let Ok(mut latest) = sink.lock()
                            {
                                *latest = Some(text.to_owned());
                            }
                        }
                        "agent_message"
                    }
                    Some("fileChange") => {
                        if let Some(key) = item["id"].as_str() {
                            thread.changes.remove(key);
                            if !completed
                                && item["changes"].as_array().is_some_and(|a| {
                                    !a.is_empty()
                                        && a.iter().all(|c| {
                                            c["path"].as_str().is_some_and(|s| !s.is_empty())
                                        })
                                })
                            {
                                thread.changes.insert(key.into(), item["changes"].clone());
                            }
                        }
                        "file_change"
                    }
                    Some("commandExecution") => "command_execution",
                    Some("mcpToolCall") => "mcp_tool_call",
                    Some("webSearch") => "web_search",
                    Some("dynamicToolCall") => "tool_call",
                    _ => return Ok(None),
                };
                item["type"] = ty.into();
                let record =
                    json!({"type":if completed {"item.completed"}else{"item.started"},"item":item});
                if lead {
                    return Ok(Some(record));
                }
                tracker.observe_evidence_record(&record);
            }
            _ => {}
        }
        Ok(None)
    }

    fn started(
        &mut self,
        id: &str,
        turn: &str,
        tracker: &StreamingUsageTracker,
    ) -> std::io::Result<()> {
        let thread = self.threads.entry(id.into()).or_default();
        if thread.turn.as_deref() == Some(turn) {
            return Ok(());
        }
        thread.turn = Some(turn.into());
        thread.changes.clear();
        thread.answer = None;
        if id != self.leader {
            thread.report(id, SubagentState::Working, tracker);
        }
        if self.stopping {
            if id == self.leader {
                self.interrupt_team();
            } else if self.leader_interrupted {
                self.interrupt(id, turn)?;
            }
        }
        Ok(())
    }
}
