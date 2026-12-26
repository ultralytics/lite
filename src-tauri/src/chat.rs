// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

use crate::{
    MAX_IMAGE_BYTES, MISSING_DIRECTORY, ProviderSessions, Roots, WorkspaceRoot, agent_executable,
    antigravity_settings, api_key_env, claude_launch_id, codex_profile_args, codex_provider,
    codex_provider_args, path_text, prepare_account_home, provider_home_parts, resolve_executable,
    root_path, saved_api_key, session_flags, spawn_group, stop_group, update_provider_session,
    update_roots, user_path, uses_account_profile, validate_account,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};
use sysinfo::Pid;
use tauri::{AppHandle, Manager, Runtime, ipc::Channel};

pub(crate) const MAX_CHAT_LINE_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOOL_OUTPUT_BYTES: usize = 200_000;
const RETAINED_BUF_CAP: usize = 64 * 1024;
const CLAUDE_MODES: &[(&str, &str)] = &[
    ("default", "Default"),
    ("acceptEdits", "Accept edits"),
    ("auto", "Auto"),
    ("plan", "Plan"),
    ("bypassPermissions", "Full access"),
];
struct CodexMode {
    id: &'static str,
    label: &'static str,
    approval: &'static str,
    sandbox: &'static str,
    sandbox_type: &'static str,
}

const CODEX_MODES: &[CodexMode] = &[
    CodexMode {
        id: "read-only",
        label: "Read only",
        approval: "on-request",
        sandbox: "read-only",
        sandbox_type: "readOnly",
    },
    CodexMode {
        id: "workspace-write",
        label: "Workspace",
        approval: "on-request",
        sandbox: "workspace-write",
        sandbox_type: "workspaceWrite",
    },
    CodexMode {
        id: "full-auto",
        label: "Auto",
        approval: "never",
        sandbox: "workspace-write",
        sandbox_type: "workspaceWrite",
    },
    CodexMode {
        id: "danger-full-access",
        label: "Full access",
        approval: "never",
        sandbox: "danger-full-access",
        sandbox_type: "dangerFullAccess",
    },
];

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatModel {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMode {
    pub id: String,
    pub label: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatImageInput {
    pub name: String,
    pub mime_type: String,
    pub data_base64: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLaunch {
    pub session_id: String,
    pub root_id: String,
    pub cwd: String,
    pub provider_session_id: Option<String>,
    pub agent: String,
    pub provider: Option<String>,
    pub account: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_mode: Option<String>,
    pub flags: Option<String>,
    pub resume: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ChatEvent {
    #[serde(rename_all = "camelCase")]
    Ready {
        provider_session_id: Option<String>,
        models: Vec<ChatModel>,
        current_model: Option<String>,
        modes: Vec<ChatMode>,
        current_mode: Option<String>,
    },
    Delta {
        kind: &'static str,
        text: String,
    },
    Tool {
        id: String,
        title: String,
        input: Option<String>,
        output: Option<String>,
        append: bool,
        status: &'static str,
    },
    Image {
        src: String,
        alt: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Approval {
        request_id: String,
        title: String,
        detail: Option<String>,
    },
    TurnDone {
        error: Option<String>,
    },
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Protocol {
    Acp,
    Claude,
    Codex,
}

impl Protocol {
    fn for_agent(agent: &str) -> Result<Self, String> {
        match agent {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "gemini" | "kimi" | "qwen" => Ok(Self::Acp),
            _ => Err("Chat view is not available for this session type".into()),
        }
    }
}

pub(crate) enum PendingApproval {
    Acp {
        id: Value,
        allow: Option<String>,
        deny: Option<String>,
    },
    Claude(Value),
    Codex {
        id: Value,
    },
}

#[derive(Default)]
pub(crate) struct AdapterState {
    pub next_id: u64,
    pub provider_session_id: Option<String>,
    pub active_turn_id: Option<String>,
    pub prompt_req_id: Option<u64>,
    pub models: Vec<ChatModel>,
    pub current_model: Option<String>,
    pub current_effort: Option<String>,
    pub modes: Vec<ChatMode>,
    pub current_mode: Option<String>,
    pub launch_mode: Option<String>,
    pub codex_sandbox_type: Option<String>,
    pub model_uses_config: bool,
    pub mode_uses_config: bool,
    pub has_thought_level: bool,
    pub pending_approvals: HashMap<String, PendingApproval>,
    pub cwd: PathBuf,
    pub resume: bool,
    pub temp_images: Vec<PathBuf>,
    claude_resolved: HashMap<String, String>,
    claude_model_unpinned: bool,
    ready: bool,
    codex_models_ready: bool,
    codex_thread_ready: bool,
    codex_reasoning_streamed: bool,
}

impl AdapterState {
    // Handshake calls reserve IDs 1..=4, so runtime requests always start past 10.
    fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id + 10
    }

    fn ready_event(&self) -> ChatEvent {
        ChatEvent::Ready {
            provider_session_id: self.provider_session_id.clone(),
            models: self.models.clone(),
            current_model: self.current_model.clone(),
            modes: self.modes.clone(),
            current_mode: self.current_mode.clone(),
        }
    }

    fn mark_ready(&mut self) -> ChatEvent {
        self.ready = true;
        self.ready_event()
    }
}

struct ChatSession {
    child: Mutex<Option<Child>>,
    pid: u32,
    stdin: Mutex<ChildStdin>,
    protocol: Protocol,
    events: Mutex<Channel<ChatEvent>>,
    state: Mutex<AdapterState>,
}

#[derive(Default)]
pub struct ChatSessions(Mutex<HashMap<String, Arc<ChatSession>>>);

impl ChatSessions {
    fn get(&self, session_id: &str) -> Result<Arc<ChatSession>, String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .get(session_id)
            .cloned()
            .ok_or_else(|| "Session is not running".into())
    }
}

type ParseOut = (Vec<ChatEvent>, Vec<Value>, Option<String>);

fn mode_list(items: &[(&str, &str)]) -> Vec<ChatMode> {
    items
        .iter()
        .map(|&(id, label)| ChatMode {
            id: id.into(),
            label: label.into(),
        })
        .collect()
}

fn codex_mode(mode: &str) -> Option<&'static CodexMode> {
    CODEX_MODES.iter().find(|entry| entry.id == mode)
}

fn pstr<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

fn rpc(id: Option<u64>, method: &str, params: Value) -> Value {
    match id {
        Some(id) => json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        None => json!({"jsonrpc": "2.0", "method": method, "params": params}),
    }
}

fn delta(kind: &'static str, text: Option<&str>) -> Option<ChatEvent> {
    text.filter(|t| !t.is_empty()).map(|t| ChatEvent::Delta {
        kind,
        text: t.to_owned(),
    })
}

pub(crate) fn tail_utf8(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut start = text.len() - limit;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

fn json_str(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        other => Some(serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string())),
    }
}

fn send_json(stdin: &Mutex<ChildStdin>, value: &Value) -> Result<(), String> {
    let mut line = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let mut writer = stdin.lock().map_err(|e| e.to_string())?;
    writer
        .write_all(&line)
        .and_then(|_| writer.flush())
        .map_err(|e| e.to_string())
}

fn emit_event(channel: &Mutex<Channel<ChatEvent>>, event: ChatEvent) {
    if let Ok(guard) = channel.lock() {
        let _ = guard.send(event);
    }
}

fn image_from_block(block: &Value) -> Option<ChatEvent> {
    let data = block["data"]
        .as_str()
        .map(|d| (block["mimeType"].as_str(), d))
        .or_else(|| pstr(block, "/source/data").map(|d| (pstr(block, "/source/media_type"), d)));
    if let Some((mime, data)) = data {
        return Some(ChatEvent::Image {
            src: format!("data:{};base64,{data}", mime.unwrap_or("image/png")),
            alt: None,
        });
    }
    block["uri"]
        .as_str()
        .or_else(|| pstr(block, "/source/url"))
        .map(|src| ChatEvent::Image {
            src: src.into(),
            alt: None,
        })
}

fn text_from_blocks(value: &Value) -> (Option<String>, Vec<ChatEvent>) {
    let (mut parts, mut images) = (Vec::new(), Vec::new());
    if let Some(text) = value.as_str().filter(|s| !s.is_empty()) {
        parts.push(text.to_owned());
    } else if let Some(blocks) = value
        .as_array()
        .map(Vec::as_slice)
        .or_else(|| value.is_object().then(|| std::slice::from_ref(value)))
    {
        for block in blocks {
            match block["type"].as_str() {
                Some("image") => images.extend(image_from_block(block)),
                Some("content") => {
                    let (t, imgs) = text_from_blocks(&block["content"]);
                    parts.extend(t);
                    images.extend(imgs);
                }
                Some("diff") => {
                    parts.extend(
                        pstr(block, "/patch/text")
                            .or_else(|| block["newText"].as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                    );
                }
                _ => parts.extend(
                    block["text"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                ),
            }
        }
    }
    ((!parts.is_empty()).then(|| parts.join("\n")), images)
}

fn acp_options(option: &Value) -> Vec<(String, String)> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| {
            item["options"]
                .as_array()
                .map_or_else(|| vec![item], |g| g.iter().collect())
        })
        .filter_map(|item| {
            let id = item["value"].as_str()?;
            Some((
                id.to_owned(),
                item["name"].as_str().unwrap_or(id).to_owned(),
            ))
        })
        .collect()
}

pub(crate) fn parse_line(protocol: Protocol, state: &mut AdapterState, msg: &Value) -> ParseOut {
    match protocol {
        Protocol::Claude => parse_claude(state, msg),
        Protocol::Codex => parse_codex(state, msg),
        Protocol::Acp => parse_acp(state, msg),
    }
}

fn parse_claude(state: &mut AdapterState, msg: &Value) -> ParseOut {
    let (mut events, mut discovered) = (Vec::new(), None);
    if let Some(sid) = msg["session_id"].as_str().filter(|s| !s.is_empty())
        && state.provider_session_id.as_deref() != Some(sid)
    {
        state.provider_session_id = Some(sid.into());
        discovered = Some(sid.into());
    }
    match msg["type"].as_str().unwrap_or_default() {
        "control_response"
            if msg["response"]["request_id"] == "lite-init"
                && msg["response"]["subtype"] == "success" =>
        {
            let mut models = Vec::new();
            let mut resolved = HashMap::new();
            let mut has_default = false;
            let track_resolved = state.current_model.is_none() || state.claude_model_unpinned;
            for m in msg
                .pointer("/response/response/models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(id) = m["value"].as_str() else {
                    continue;
                };
                if id == "default" {
                    has_default = true;
                } else if track_resolved && let Some(rm) = m["resolvedModel"].as_str() {
                    resolved.insert(rm.into(), id.into());
                }
                let efforts: Vec<String> = m["supportedEffortLevels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str().map(str::to_owned))
                    .collect();
                let default_effort = efforts
                    .iter()
                    .find(|e| e.as_str() == "high")
                    .or_else(|| efforts.first())
                    .cloned();
                models.push(ChatModel {
                    id: id.into(),
                    label: m["displayName"].as_str().unwrap_or(id).into(),
                    efforts,
                    default_effort,
                });
            }
            if !models.is_empty() {
                state.models = models;
                if let Some(cur) = state
                    .current_model
                    .as_deref()
                    .filter(|_| state.claude_model_unpinned)
                {
                    if let Some(alias) = resolved.remove(cur) {
                        state.current_model = Some(alias);
                    }
                    state.claude_model_unpinned = false;
                } else if state.current_model.is_none() && has_default {
                    state.current_model = Some("default".into());
                    state.claude_model_unpinned = true;
                }
                if state.current_model.is_none() || state.claude_model_unpinned {
                    state.claude_resolved = resolved;
                }
            }
            state.modes = mode_list(CLAUDE_MODES);
            if let Some(mode) = pstr(msg, "/response/response/current_permission_mode") {
                state.current_mode = Some(mode.into());
            }
            events.push(state.mark_ready());
        }
        "system" if msg["subtype"] == "init" => {
            if (state.current_model.is_none() || state.claude_model_unpinned)
                && let Some(model) = msg["model"].as_str()
            {
                state.current_model = Some(
                    std::mem::take(&mut state.claude_resolved)
                        .remove(model)
                        .unwrap_or_else(|| model.into()),
                );
                state.claude_model_unpinned = state.models.is_empty();
            }
            if state.current_mode.is_none()
                && let Some(mode) = msg["permissionMode"].as_str()
            {
                state.current_mode = Some(mode.into());
            }
            events.push(state.mark_ready());
        }
        "stream_event" if msg["event"]["type"] == "content_block_delta" => {
            let d = &msg["event"]["delta"];
            match d["type"].as_str() {
                Some("thinking_delta") => events.extend(delta("thinking", d["thinking"].as_str())),
                Some("text_delta") => events.extend(delta("text", d["text"].as_str())),
                _ => {}
            }
        }
        "assistant" => {
            for b in msg
                .pointer("/message/content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if b["type"] == "tool_use"
                    && let Some(id) = b["id"].as_str()
                {
                    let name = b["name"].as_str().unwrap_or("Tool");
                    let input = &b["input"];
                    let summary = [
                        "command",
                        "file_path",
                        "path",
                        "pattern",
                        "query",
                        "description",
                    ]
                    .into_iter()
                    .find_map(|key| input[key].as_str().filter(|s| !s.is_empty()));
                    let title = summary.map_or_else(|| name.into(), |s| format!("{name}: {s}"));
                    events.push(ChatEvent::Tool {
                        id: id.into(),
                        title,
                        input: json_str(&b["input"]),
                        output: None,
                        append: false,
                        status: "running",
                    });
                }
            }
        }
        "user" => {
            for b in msg
                .pointer("/message/content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if b["type"] == "tool_result"
                    && let Some(id) = b["tool_use_id"].as_str()
                {
                    let (output, images) = text_from_blocks(&b["content"]);
                    let status = if b["is_error"] == true {
                        "error"
                    } else {
                        "done"
                    };
                    events.push(ChatEvent::Tool {
                        id: id.into(),
                        title: String::new(),
                        input: None,
                        output: output.map(|o| tail_utf8(&o, MAX_TOOL_OUTPUT_BYTES)),
                        append: false,
                        status,
                    });
                    events.extend(images);
                }
            }
        }
        "control_request" if msg["request"]["subtype"] == "can_use_tool" => {
            if let Some(request_id) = msg["request_id"].as_str() {
                let input = msg["request"]["input"].clone();
                state
                    .pending_approvals
                    .insert(request_id.into(), PendingApproval::Claude(input.clone()));
                events.push(ChatEvent::Approval {
                    request_id: request_id.into(),
                    title: msg["request"]["tool_name"]
                        .as_str()
                        .unwrap_or("Tool")
                        .into(),
                    detail: json_str(&input),
                });
            }
        }
        "result" => {
            state.pending_approvals.clear();
            let error = (msg["is_error"] == true).then(|| {
                msg["result"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Turn failed")
                    .into()
            });
            events.push(ChatEvent::TurnDone { error });
        }
        _ => {}
    }
    (events, Vec::new(), discovered)
}

fn codex_command_title(cmd: &str) -> String {
    if let Ok(parts) = shell_words::split(cmd)
        && let [shell, flag, inner] = parts.as_slice()
        && matches!(flag.as_str(), "-lc" | "-c")
        && let Some(name) = Path::new(shell).file_name().and_then(|n| n.to_str())
        && matches!(name, "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh")
    {
        return format!("Shell: {inner}");
    }
    cmd.into()
}

fn codex_item_event(item: &Value, completed: bool) -> Option<ChatEvent> {
    let id = item["id"].as_str()?;
    let failed = item["status"] == "failed" || item["exitCode"].as_i64().is_some_and(|c| c != 0);
    let status = if !completed {
        "running"
    } else if failed {
        "error"
    } else {
        "done"
    };
    match item["type"].as_str()? {
        "commandExecution" => Some(ChatEvent::Tool {
            id: id.into(),
            title: codex_command_title(item["command"].as_str().unwrap_or("Command")),
            input: item["cwd"].as_str().map(str::to_owned),
            output: item["aggregatedOutput"]
                .as_str()
                .map(|o| tail_utf8(o, MAX_TOOL_OUTPUT_BYTES)),
            append: false,
            status,
        }),
        "webSearch" => {
            let query = item["query"].as_str().filter(|s| !s.is_empty());
            Some(ChatEvent::Tool {
                id: id.into(),
                title: query.map_or_else(|| "Web search".into(), |q| format!("Web search: {q}")),
                input: None,
                output: None,
                append: false,
                status,
            })
        }
        "fileChange" => {
            let paths = item["changes"]
                .as_array()
                .map(|cs| {
                    cs.iter()
                        .filter_map(|c| c["path"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|s| !s.is_empty());
            Some(ChatEvent::Tool {
                id: id.into(),
                title: "File changes".into(),
                input: paths,
                output: None,
                append: false,
                status,
            })
        }
        "mcpToolCall" | "dynamicToolCall" => Some(ChatEvent::Tool {
            id: id.into(),
            title: item["tool"]
                .as_str()
                .or_else(|| item["name"].as_str())
                .unwrap_or("Tool")
                .into(),
            input: json_str(&item["arguments"]),
            output: json_str(&item["result"])
                .or_else(|| json_str(&item["error"]))
                .map(|o| tail_utf8(&o, MAX_TOOL_OUTPUT_BYTES)),
            append: false,
            status,
        }),
        "imageView" if completed => item["path"].as_str().map(|src| ChatEvent::Image {
            src: src.into(),
            alt: None,
        }),
        _ => None,
    }
}

fn codex_start_params(state: &AdapterState) -> Value {
    let mut params = json!({"cwd": path_text(&state.cwd)});
    if let Some(model) = &state.current_model {
        params["model"] = json!(model);
    }
    if let Some(entry) = state.launch_mode.as_deref().and_then(codex_mode) {
        params["approvalPolicy"] = json!(entry.approval);
        params["sandbox"] = json!(entry.sandbox);
    }
    params
}

fn parse_codex(state: &mut AdapterState, msg: &Value) -> ParseOut {
    let (mut events, mut replies, mut discovered) = (Vec::new(), Vec::new(), None);
    if let Some(method) = msg["method"].as_str() {
        let params = &msg["params"];
        if let Some(req_id) = msg.get("id").filter(|v| !v.is_null()) {
            if matches!(
                method,
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
            ) {
                let key = req_id.to_string();
                let title = if method.contains("commandExecution") {
                    params["command"].as_str().unwrap_or("Approve command")
                } else {
                    "Approve file changes"
                };
                state
                    .pending_approvals
                    .insert(key.clone(), PendingApproval::Codex { id: req_id.clone() });
                events.push(ChatEvent::Approval {
                    request_id: key,
                    title: title.into(),
                    detail: params["reason"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| json_str(params)),
                });
            }
            return (events, replies, discovered);
        }
        match method {
            "turn/started" => state.active_turn_id = pstr(params, "/turn/id").map(str::to_owned),
            "item/agentMessage/delta" => events.extend(delta("text", params["delta"].as_str())),
            "item/reasoning/summaryPartAdded" => {
                if state.codex_reasoning_streamed
                    && params["summaryIndex"].as_u64().is_some_and(|i| i > 0)
                {
                    events.push(ChatEvent::Delta {
                        kind: "thinking",
                        text: "\n\n".into(),
                    });
                }
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                if let Some(ev) = delta("thinking", params["delta"].as_str()) {
                    state.codex_reasoning_streamed = true;
                    events.push(ev);
                }
            }
            "item/started" => {
                if params["item"]["type"] == "reasoning" {
                    state.codex_reasoning_streamed = false;
                } else {
                    events.extend(codex_item_event(&params["item"], false));
                }
            }
            "item/completed" => {
                let item = &params["item"];
                if item["type"] == "reasoning" {
                    let streamed = std::mem::take(&mut state.codex_reasoning_streamed);
                    if !streamed
                        && let Some(text) = ["summary", "content"].into_iter().find_map(|key| {
                            let parts: Vec<&str> = item[key]
                                .as_array()?
                                .iter()
                                .filter_map(|v| v.as_str().filter(|s| !s.is_empty()))
                                .collect();
                            (!parts.is_empty()).then(|| parts.join("\n\n"))
                        })
                    {
                        events.push(ChatEvent::Delta {
                            kind: "thinking",
                            text,
                        });
                    }
                } else {
                    events.extend(codex_item_event(item, true));
                }
            }
            "item/commandExecution/outputDelta" => {
                if let (Some(id), Some(out)) = (params["itemId"].as_str(), params["delta"].as_str())
                    && !out.is_empty()
                {
                    events.push(ChatEvent::Tool {
                        id: id.into(),
                        title: String::new(),
                        input: None,
                        output: Some(tail_utf8(out, MAX_TOOL_OUTPUT_BYTES)),
                        append: true,
                        status: "running",
                    });
                }
            }
            "turn/completed" => {
                state.active_turn_id = None;
                state.codex_reasoning_streamed = false;
                state.pending_approvals.clear();
                let error = (pstr(params, "/turn/status") == Some("failed")).then(|| {
                    pstr(params, "/turn/error/message")
                        .unwrap_or("Turn failed")
                        .into()
                });
                events.push(ChatEvent::TurnDone { error });
            }
            _ => {}
        }
        return (events, replies, discovered);
    }

    match msg["id"].as_u64() {
        Some(1) => {
            replies.push(rpc(None, "initialized", json!({})));
            replies.push(rpc(Some(2), "model/list", json!({})));
            let req = match &state.provider_session_id {
                Some(tid) if state.resume => rpc(
                    Some(3),
                    "thread/resume",
                    json!({"threadId": tid, "cwd": path_text(&state.cwd)}),
                ),
                _ => rpc(Some(3), "thread/start", codex_start_params(state)),
            };
            replies.push(req);
        }
        Some(2) => {
            let models: Vec<ChatModel> = msg
                .pointer("/result/data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    if m["hidden"] == true {
                        return None;
                    }
                    let id = m["id"].as_str()?;
                    let efforts = m["supportedReasoningEfforts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                        .collect();
                    Some(ChatModel {
                        id: id.into(),
                        label: m["displayName"].as_str().unwrap_or(id).into(),
                        efforts,
                        default_effort: m["defaultReasoningEffort"].as_str().map(str::to_owned),
                    })
                })
                .collect();
            if !models.is_empty() {
                state.models = models;
            }
            state.codex_models_ready = true;
            if state.codex_thread_ready {
                events.push(state.mark_ready());
            }
        }
        Some(3) if state.resume && msg.get("error").is_some() => {
            state.provider_session_id = None;
            state.resume = false;
            replies.push(rpc(Some(4), "thread/start", codex_start_params(state)));
        }
        Some(3 | 4) if msg.get("error").is_some() => {
            let error = pstr(msg, "/error/message")
                .unwrap_or("Could not start Codex thread")
                .into();
            events.push(ChatEvent::TurnDone { error: Some(error) });
        }
        Some(3 | 4) => {
            if let Some(tid) = pstr(msg, "/result/thread/id") {
                state.provider_session_id = Some(tid.into());
                discovered = Some(tid.into());
            }
            if state.current_model.is_none() {
                state.current_model = pstr(msg, "/result/model").map(str::to_owned);
            }
            state.modes = CODEX_MODES
                .iter()
                .map(|e| ChatMode {
                    id: e.id.into(),
                    label: e.label.into(),
                })
                .collect();
            let approval = pstr(msg, "/result/approvalPolicy");
            let sandbox_type = pstr(msg, "/result/sandbox/type");
            state.codex_sandbox_type = sandbox_type.map(str::to_owned);
            state.current_mode = CODEX_MODES
                .iter()
                .find(|e| sandbox_type == Some(e.sandbox_type) && approval == Some(e.approval))
                .map(|e| e.id.into());
            state.codex_thread_ready = true;
            if state.codex_models_ready {
                events.push(state.mark_ready());
            }
        }
        _ => {}
    }
    (events, replies, discovered)
}

fn parse_acp(state: &mut AdapterState, msg: &Value) -> ParseOut {
    let (mut events, mut replies, mut discovered) = (Vec::new(), Vec::new(), None);
    if let Some(method) = msg["method"].as_str() {
        let params = &msg["params"];
        if method == "session/request_permission"
            && let Some(req_id) = msg.get("id").filter(|v| !v.is_null())
        {
            let options = params["options"].as_array().cloned().unwrap_or_default();
            let pick = |prefix: &str| {
                options
                    .iter()
                    .find(|o| o["kind"].as_str().is_some_and(|k| k.starts_with(prefix)))
                    .and_then(|o| o["optionId"].as_str())
                    .map(str::to_owned)
            };
            let key = req_id.to_string();
            state.pending_approvals.insert(
                key.clone(),
                PendingApproval::Acp {
                    id: req_id.clone(),
                    allow: pick("allow"),
                    deny: pick("reject"),
                },
            );
            events.push(ChatEvent::Approval {
                request_id: key,
                title: pstr(params, "/toolCall/title")
                    .or_else(|| pstr(params, "/toolCall/name"))
                    .unwrap_or("Approve tool")
                    .into(),
                detail: json_str(&params["toolCall"]["rawInput"])
                    .or_else(|| json_str(&params["toolCall"])),
            });
        } else if method == "session/update" {
            let u = &params["update"];
            match u["sessionUpdate"].as_str() {
                Some("agent_thought_chunk") => {
                    events.extend(delta("thinking", pstr(u, "/content/text")))
                }
                Some("agent_message_chunk") if u["content"]["type"] == "image" => {
                    events.extend(image_from_block(&u["content"]))
                }
                Some("agent_message_chunk") => {
                    events.extend(delta("text", pstr(u, "/content/text")))
                }
                Some(kind @ ("tool_call_content_chunk" | "tool_call" | "tool_call_update")) => {
                    if let Some(id) = u["toolCallId"].as_str() {
                        let append = kind == "tool_call_content_chunk";
                        let (mut output, images) = text_from_blocks(&u["content"]);
                        if !append {
                            output = output.or_else(|| json_str(&u["rawOutput"]));
                        }
                        if !append || output.is_some() {
                            let status = if append {
                                "running"
                            } else {
                                match u["status"].as_str() {
                                    Some("completed") => "done",
                                    Some("failed" | "error") => "error",
                                    _ => "running",
                                }
                            };
                            events.push(ChatEvent::Tool {
                                id: id.into(),
                                title: if append {
                                    String::new()
                                } else {
                                    u["title"]
                                        .as_str()
                                        .or_else(|| u["name"].as_str())
                                        .unwrap_or_default()
                                        .into()
                                },
                                input: (!append)
                                    .then(|| {
                                        json_str(&u["rawInput"]).or_else(|| json_str(&u["args"]))
                                    })
                                    .flatten(),
                                output: output.map(|o| tail_utf8(&o, MAX_TOOL_OUTPUT_BYTES)),
                                append,
                                status,
                            });
                        }
                        events.extend(images);
                    }
                }
                _ => {}
            }
        }
        return (events, replies, discovered);
    }

    let req_id = msg["id"].as_u64();
    if req_id == Some(1) {
        let cwd = path_text(&state.cwd);
        let req = match &state.provider_session_id {
            Some(sid) if state.resume => rpc(
                Some(2),
                "session/load",
                json!({"sessionId": sid, "cwd": cwd, "mcpServers": []}),
            ),
            _ => rpc(
                Some(2),
                "session/new",
                json!({"cwd": cwd, "mcpServers": []}),
            ),
        };
        replies.push(req);
    } else if req_id == Some(2) && state.resume && msg.get("error").is_some() {
        state.provider_session_id = None;
        state.resume = false;
        replies.push(rpc(
            Some(4),
            "session/new",
            json!({"cwd": path_text(&state.cwd), "mcpServers": []}),
        ));
    } else if matches!(req_id, Some(2 | 4)) && msg.get("error").is_some() {
        let error = pstr(msg, "/error/message")
            .unwrap_or("Could not start session")
            .into();
        events.push(ChatEvent::TurnDone { error: Some(error) });
    } else if matches!(req_id, Some(2 | 4)) {
        let result = &msg["result"];
        if let Some(sid) = result["sessionId"].as_str() {
            state.provider_session_id = Some(sid.into());
            discovered = Some(sid.into());
        }
        let config: Vec<_> = result["configOptions"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        let efforts_opt = config.iter().copied().find(|c| c["id"] == "thought_level");
        state.has_thought_level = efforts_opt.is_some();
        let (efforts, default_effort) = efforts_opt.map_or((Vec::new(), None), |opt| {
            (
                acp_options(opt).into_iter().map(|(id, _)| id).collect(),
                opt["currentValue"].as_str().map(str::to_owned),
            )
        });
        let make_model = |id: &str, label: &str| ChatModel {
            id: id.into(),
            label: label.into(),
            efforts: efforts.clone(),
            default_effort: default_effort.clone(),
        };
        let acp_list = |arr_ptr: &str, id_key: &str, cur_ptr: &str, cfg_id: &str| {
            let opt = config.iter().copied().find(|c| c["id"] == cfg_id);
            let cfg_cur = opt.and_then(|c| c["currentValue"].as_str());
            let res_cur = pstr(result, cur_ptr);
            if let Some(items) = opt.map(acp_options).filter(|items| !items.is_empty()) {
                let current = cfg_cur
                    .or_else(|| res_cur.filter(|cur| items.iter().any(|(id, _)| id == cur)))
                    .map(str::to_owned);
                return (items, current, true);
            }
            let items: Vec<(String, String)> = result
                .pointer(arr_ptr)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    let id = m[id_key].as_str()?;
                    Some((id.into(), m["name"].as_str().unwrap_or(id).into()))
                })
                .collect();
            (items, res_cur.or(cfg_cur).map(str::to_owned), false)
        };
        let (models, current_model, model_used_config) = acp_list(
            "/models/availableModels",
            "modelId",
            "/models/currentModelId",
            "model",
        );
        state.model_uses_config = model_used_config;
        if !models.is_empty() {
            state.models = models
                .into_iter()
                .map(|(id, label)| make_model(&id, &label))
                .collect();
        }
        if let Some(current) = current_model {
            state.current_model = Some(current);
        }
        if state.current_effort.is_none() {
            state.current_effort = default_effort;
        }
        let (modes, current_mode, mode_used_config) = acp_list(
            "/modes/availableModes",
            "id",
            "/modes/currentModeId",
            "mode",
        );
        state.mode_uses_config = mode_used_config;
        if !modes.is_empty() {
            state.modes = modes
                .into_iter()
                .map(|(id, label)| ChatMode { id, label })
                .collect();
        }
        if let Some(current) = current_mode {
            state.current_mode = Some(current);
        }
        events.push(state.mark_ready());
    } else if req_id.is_some() && req_id == state.prompt_req_id {
        state.prompt_req_id = None;
        state.pending_approvals.clear();
        events.push(ChatEvent::TurnDone {
            error: msg
                .get("error")
                .map(|err| err["message"].as_str().unwrap_or("Prompt failed").into()),
        });
    }
    (events, replies, discovered)
}

fn remove_temp_images(paths: impl IntoIterator<Item = PathBuf>) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

fn stop_entry(entry: &ChatSession) {
    if let Ok(mut child) = entry.child.lock()
        && let Some(child) = child.take()
    {
        stop_group(child);
    }
    if let Ok(mut state) = entry.state.lock() {
        remove_temp_images(state.temp_images.drain(..));
    }
}

fn stop_if_current(sessions: &ChatSessions, session_id: &str, expected: &Arc<ChatSession>) {
    let removed = sessions.0.lock().ok().and_then(|mut map| {
        map.get(session_id)
            .is_some_and(|cur| Arc::ptr_eq(cur, expected))
            .then(|| map.remove(session_id))
            .flatten()
    });
    if let Some(removed) = removed {
        stop_entry(&removed);
    }
}

pub fn stop_session(sessions: &ChatSessions, session_id: &str) -> Result<(), String> {
    if let Some(entry) = sessions
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .remove(session_id)
    {
        stop_entry(&entry);
    }
    Ok(())
}

pub fn stop_all<R: Runtime>(app: &AppHandle<R>) {
    let entries: Vec<_> = app
        .state::<ChatSessions>()
        .0
        .lock()
        .map(|mut map| map.drain().map(|(_, entry)| entry).collect())
        .unwrap_or_default();
    for entry in entries {
        stop_entry(&entry);
    }
}

pub fn session_pids<R: Runtime>(app: &AppHandle<R>) -> Vec<(String, Pid)> {
    app.state::<ChatSessions>()
        .0
        .lock()
        .map(|map| {
            map.iter()
                .map(|(id, e)| (id.clone(), Pid::from_u32(e.pid)))
                .collect()
        })
        .unwrap_or_default()
}

fn build_chat_command<R: Runtime>(
    app: &AppHandle<R>,
    launch: &ChatLaunch,
    protocol: Protocol,
    provider_session_id: Option<&str>,
    resume_id: Option<&str>,
) -> Result<(Command, Vec<ChatModel>), String> {
    let agent = launch.agent.as_str();
    let executable = agent_executable(agent).ok_or("Unknown session type")?;
    let mut command = Command::new(
        resolve_executable(executable)
            .ok_or_else(|| format!("Could not find {executable} in your PATH"))?,
    );
    let flags = session_flags(agent, launch.flags.as_deref())?;
    let mut custom_models = Vec::new();
    if let Some(path) = user_path() {
        command.env("PATH", path);
    }
    let key = api_key_env(agent, launch.provider.as_deref())
        .filter(|_| launch.account.is_none())
        .and_then(|(_, var)| {
            saved_api_key(app, agent, launch.provider.as_deref()).map(|k| (var, k))
        });
    let account_home = if let Some(account) = launch.account.as_deref() {
        let home = prepare_account_home(app, agent, account)?;
        if agent == "gemini" {
            command
                .args(["--gemini_dir", &path_text(&home)])
                .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1");
        } else {
            command.env(
                provider_home_parts(agent).ok_or("Unknown session type")?.0,
                &home,
            );
        }
        Some(home)
    } else {
        if let Some((var, val)) = &key {
            command.env(var, val);
        }
        None
    };
    let has_flag = |names: &[&str]| {
        flags.iter().any(|f| {
            names.iter().any(|n| {
                f.strip_prefix(n)
                    .is_some_and(|r| r.is_empty() || r.starts_with('='))
            })
        })
    };
    match protocol {
        Protocol::Claude => {
            command.args([
                "-p",
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--settings",
                r#"{"showThinkingSummaries":true}"#,
            ]);
            if !has_flag(&["--thinking-display"]) {
                command.arg("--thinking-display=summarized");
            }
            match resume_id {
                Some(id) => command.args(["--resume", id]),
                None => command.args([
                    "--session-id",
                    provider_session_id.unwrap_or(&launch.session_id),
                ]),
            };
            if let Some(model) = launch.model.as_deref().filter(|s| !s.is_empty()) {
                command.args(["--model", model]);
            }
            if let Some(effort) = launch.reasoning_effort.as_deref().filter(|s| !s.is_empty()) {
                command.args(["--effort", effort]);
            }
            if !has_flag(&[
                "--dangerously-skip-permissions",
                "--allow-dangerously-skip-permissions",
            ]) {
                command.arg("--allow-dangerously-skip-permissions");
            }
            if let Some(mode) = launch.permission_mode.as_deref().filter(|s| !s.is_empty())
                && !has_flag(&["--permission-mode", "--dangerously-skip-permissions"])
            {
                command.args(["--permission-mode", mode]);
            }
        }
        Protocol::Codex => {
            command.args(["app-server", "--listen", "stdio://"]);
            if let Some(provider) = codex_provider(launch.provider.as_deref()) {
                command.args(codex_provider_args(
                    app,
                    &provider,
                    launch.model.as_deref(),
                    launch.reasoning_effort.as_deref(),
                    resume_id.is_some(),
                    key.is_some(),
                ));
                let efforts: Vec<String> = provider
                    .levels
                    .iter()
                    .map(|(l, _)| (*l).to_owned())
                    .collect();
                custom_models = provider
                    .models
                    .iter()
                    .map(|m| ChatModel {
                        id: m.slug.into(),
                        label: m.display_name.into(),
                        efforts: efforts.clone(),
                        default_effort: efforts.first().cloned(),
                    })
                    .collect();
            } else if uses_account_profile(agent, launch.account.as_deref(), &flags) {
                command.args(codex_profile_args(account_home.as_deref()));
            }
        }
        Protocol::Acp => match agent {
            "gemini" => {
                command.args(["acp", "--stdio"]);
                if key.is_some() {
                    command.args(["--settings", &antigravity_settings(None, true)]);
                }
            }
            "kimi" => {
                command.arg("acp");
            }
            _ => {
                command.arg("--acp");
            }
        },
    }
    command.args(flags);
    Ok((command, custom_models))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReadLine {
    Eof,
    Line,
    TooLong,
}

pub(crate) fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
) -> std::io::Result<ReadLine> {
    if buf.capacity() > RETAINED_BUF_CAP {
        *buf = Vec::new();
    } else {
        buf.clear();
    }
    let n = reader
        .by_ref()
        .take(MAX_CHAT_LINE_BYTES as u64 + 1)
        .read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(ReadLine::Eof);
    }
    if buf.len() > MAX_CHAT_LINE_BYTES {
        if !buf.ends_with(b"\n") {
            loop {
                let chunk = reader.fill_buf()?;
                if chunk.is_empty() {
                    break;
                }
                if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
                    reader.consume(pos + 1);
                    break;
                }
                let len = chunk.len();
                reader.consume(len);
            }
        }
        buf.clear();
        return Ok(ReadLine::TooLong);
    }
    Ok(ReadLine::Line)
}

#[tauri::command]
pub async fn start_chat<R: Runtime>(
    app: AppHandle<R>,
    events: Channel<ChatEvent>,
    launch: ChatLaunch,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        validate_account(&launch.agent, launch.provider.as_deref(), launch.account.as_deref())?;
        let protocol = Protocol::for_agent(&launch.agent)?;
        let roots = app.state::<Roots>();
        let cwd = if roots.0.lock().map_err(|e| e.to_string())?.contains_key(&launch.root_id) {
            root_path(&roots, &launch.root_id)?
        } else {
            uuid::Uuid::parse_str(&launch.root_id).map_err(|_| "Invalid folder permission")?;
            let path = fs::canonicalize(&launch.cwd).map_err(|_| MISSING_DIRECTORY)?;
            update_roots(&app, &roots, |map| {
                map.insert(launch.root_id.clone(), WorkspaceRoot::Local(path.clone()));
            })?;
            path
        };

        let chat_sessions = app.state::<ChatSessions>();
        if let Some(existing) = chat_sessions.0.lock().map_err(|e| e.to_string())?.get(&launch.session_id).cloned() {
            let alive = existing.child.lock().map_err(|e| e.to_string())?.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
            if alive {
                *existing.events.lock().map_err(|e| e.to_string())? = events;
                let state = existing.state.lock().map_err(|e| e.to_string())?;
                if state.ready {
                    emit_event(&existing.events, state.ready_event());
                }
                return Ok(state.provider_session_id.clone());
            }
            stop_if_current(&chat_sessions, &launch.session_id, &existing);
        }

        let provider_sessions = app.state::<ProviderSessions>();
        let saved = if launch.resume {
            provider_sessions.get(&launch.session_id)?.or_else(|| launch.provider_session_id.clone())
        } else {
            None
        };
        let (provider_session_id, resume_id) = if launch.resume && launch.agent == "claude" {
            let held = provider_sessions.0.lock();
            let (id, has_history) = claude_launch_id(&app, launch.account.as_deref(), &launch.session_id, saved.as_deref(), |c| {
                !held.iter().flat_map(|m| m.iter()).any(|(tab, claimed)| tab != &launch.session_id && claimed == c)
            });
            drop(held);
            let claimed = update_provider_session(&app, &provider_sessions, &launch.session_id, Some(id.clone()))?;
            let chosen = if claimed { id } else { uuid::Uuid::new_v4().to_string() };
            (Some(chosen.clone()), (claimed && has_history).then_some(chosen))
        } else if launch.resume {
            let id = match saved {
                Some(known) => update_provider_session(&app, &provider_sessions, &launch.session_id, Some(known.clone()))?.then_some(known),
                None => None,
            };
            (id.clone(), id)
        } else {
            let fresh = (launch.agent == "claude").then(|| uuid::Uuid::new_v4().to_string());
            update_provider_session(&app, &provider_sessions, &launch.session_id, fresh.clone())?;
            (fresh, None)
        };

        let (mut command, custom_models) = build_chat_command(&app, &launch, protocol, provider_session_id.as_deref(), resume_id.as_deref())?;
        command.current_dir(&cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = spawn_group(&mut command).map_err(|e| format!("Could not start {}: {e}", launch.agent))?;
        let pid = child.id();
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            stop_group(child);
            return Err("Could not open session pipes".into());
        };
        let stdin = Mutex::new(stdin);
        let init = match protocol {
            Protocol::Claude => json!({"type":"control_request","request_id":"lite-init","request":{"subtype":"initialize"}}),
            Protocol::Codex => rpc(Some(1), "initialize", json!({"clientInfo":{"name":"ultralytics_lite","title":"Lite","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}})),
            Protocol::Acp => rpc(Some(1), "initialize", json!({"protocolVersion":1,"clientCapabilities":{}})),
        };
        if let Err(err) = send_json(&stdin, &init) {
            stop_group(child);
            return Err(err);
        }

        let state = Mutex::new(AdapterState {
            provider_session_id: provider_session_id.clone(),
            models: custom_models,
            current_model: launch.model.clone(),
            current_effort: launch.reasoning_effort.clone(),
            current_mode: None,
            launch_mode: launch.permission_mode.clone(),
            cwd,
            resume: resume_id.is_some(),
            ..AdapterState::default()
        });
        let session_id = launch.session_id.clone();
        let entry = Arc::new(ChatSession { child: Mutex::new(Some(child)), pid, stdin, protocol, events: Mutex::new(events), state });
        let displaced = match chat_sessions.0.lock() {
            Ok(mut map) => map.insert(session_id.clone(), Arc::clone(&entry)),
            Err(err) => {
                stop_entry(&entry);
                return Err(err.to_string());
            }
        };
        if let Some(displaced) = displaced {
            stop_entry(&displaced);
        }

        let reader_app = app.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                let Ok(status) = read_bounded_line(&mut reader, &mut buf) else { break };
                match status {
                    ReadLine::Eof => break,
                    ReadLine::TooLong => {
                        if let Ok(mut guard) = entry.state.lock() {
                            guard.pending_approvals.clear();
                            guard.active_turn_id = None;
                            guard.prompt_req_id = None;
                        }
                        emit_event(&entry.events, ChatEvent::TurnDone { error: Some("Agent response exceeded the 8 MB line limit".into()) });
                        continue;
                    }
                    ReadLine::Line => {}
                }
                if !buf.is_empty() && let Ok(text) = std::str::from_utf8(&buf) && let Ok(msg) = serde_json::from_str::<Value>(text.trim()) {
                    let (out, replies, discovered) = match entry.state.lock() {
                        Ok(mut guard) => parse_line(protocol, &mut guard, &msg),
                        Err(_) => break,
                    };
                    if let Some(id) = discovered {
                        let sessions = reader_app.state::<ChatSessions>();
                        if let Ok(map) = sessions.0.lock()
                            && map.get(&session_id).is_some_and(|cur| Arc::ptr_eq(cur, &entry))
                        {
                            let _ = update_provider_session(&reader_app, &reader_app.state::<ProviderSessions>(), &session_id, Some(id));
                        }
                    }
                    if replies.iter().any(|reply| send_json(&entry.stdin, reply).is_err()) {
                        break;
                    }
                    for event in out {
                        emit_event(&entry.events, event);
                    }
                }
            }
            stop_if_current(&reader_app.state::<ChatSessions>(), &session_id, &entry);
            emit_event(&entry.events, ChatEvent::Exit);
        });

        Ok(provider_session_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn write_temp_image<R: Runtime>(
    app: &AppHandle<R>,
    image: &ChatImageInput,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let ext = Path::new(&image.name)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("png");
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("chat-images");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.{ext}", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| e.to_string())?;
    Ok(path)
}

#[tauri::command]
pub async fn chat_send<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
    text: String,
    images: Vec<ChatImageInput>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    permission_mode: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let entry = app.state::<ChatSessions>().get(&session_id)?;
        let starting_error = if entry.protocol == Protocol::Codex { "Codex thread is still starting" } else { "Session is still starting" };
        if entry.protocol == Protocol::Codex && entry.state.lock().map_err(|e| e.to_string())?.provider_session_id.is_none() {
            return Err(starting_error.into());
        }
        let max_encoded = MAX_IMAGE_BYTES.div_ceil(3) * 4;
        if images.iter().any(|img| img.data_base64.bytes().filter(|b| !b.is_ascii_whitespace()).count() as u64 > max_encoded) {
            return Err("Image is larger than 10 MB".into());
        }
        let mut temp_paths = Vec::new();
        if entry.protocol == Protocol::Codex {
            for image in &images {
                let res = decode_base64(&image.data_base64).and_then(|bytes| {
                    if bytes.len() as u64 > MAX_IMAGE_BYTES {
                        return Err("Image is larger than 10 MB".into());
                    }
                    write_temp_image(&app, image, &bytes)
                });
                match res {
                    Ok(path) => temp_paths.push(path),
                    Err(err) => {
                        remove_temp_images(temp_paths);
                        return Err(err);
                    }
                }
            }
        }
        let next_model = model.filter(|s| !s.is_empty());
        let next_effort = reasoning_effort.filter(|s| !s.is_empty());
        let next_mode = permission_mode.filter(|s| !s.is_empty());
        let mut messages = Vec::new();
        let (mut model_sent, mut effort_sent, mut mode_sent, mut applied_sandbox) =
            (false, false, false, None);
        let locked = (|| -> Result<(), String> {
            let mut state = entry.state.lock().map_err(|e| e.to_string())?;
            let provider_id = matches!(entry.protocol, Protocol::Codex | Protocol::Acp)
                .then(|| state.provider_session_id.clone().ok_or(starting_error))
                .transpose()?;
            let changed_model = next_model.as_deref().filter(|v| state.current_model.as_deref() != Some(*v));
            let changed_effort = next_effort.as_deref().filter(|v| state.current_effort.as_deref() != Some(*v));
            let changed_mode = next_mode.as_deref().filter(|v| state.current_mode.as_deref() != Some(*v));
            match entry.protocol {
                Protocol::Claude => {
                    if let Some(m) = changed_model {
                        messages.push(json!({"type":"control_request","request_id":format!("m-{}", state.alloc_id()),"request":{"subtype":"set_model","model":m}}));
                        model_sent = true;
                    }
                    if let Some(m) = changed_mode {
                        messages.push(json!({"type":"control_request","request_id":format!("p-{}", state.alloc_id()),"request":{"subtype":"set_permission_mode","mode":m}}));
                        mode_sent = true;
                    }
                    let content = if images.is_empty() {
                        json!(text)
                    } else {
                        let mut blocks: Vec<Value> = images.iter().map(|img| json!({"type":"image","source":{"type":"base64","media_type":img.mime_type,"data":img.data_base64}})).collect();
                        if !text.is_empty() {
                            blocks.push(json!({"type":"text","text":text}));
                        }
                        Value::Array(blocks)
                    };
                    messages.push(json!({"type":"user","message":{"role":"user","content":content}}));
                }
                Protocol::Codex => {
                    let tid = provider_id.ok_or(starting_error)?;
                    let mut input = Vec::new();
                    if !text.is_empty() || temp_paths.is_empty() {
                        input.push(json!({"type":"text","text":text}));
                    }
                    input.extend(temp_paths.iter().map(|p| json!({"type":"localImage","path":path_text(p)})));
                    state.temp_images.extend(std::mem::take(&mut temp_paths));
                    let mut params = json!({"threadId": tid, "input": input, "summary": "auto"});
                    if let Some(m) = next_model.as_deref().or(state.current_model.as_deref()) {
                        params["model"] = json!(m);
                        model_sent = changed_model.is_some();
                    }
                    if let Some(e) = next_effort.as_deref().or(state.current_effort.as_deref()) {
                        params["effort"] = json!(e);
                        effort_sent = changed_effort.is_some();
                    }
                    if let Some(mode) = changed_mode.and_then(codex_mode) {
                        params["approvalPolicy"] = json!(mode.approval);
                        if state.codex_sandbox_type.as_deref() != Some(mode.sandbox_type) {
                            params["sandboxPolicy"] = json!({"type": mode.sandbox_type});
                            applied_sandbox = Some(mode.sandbox_type);
                        }
                        mode_sent = true;
                    }
                    let id = state.alloc_id();
                    messages.push(rpc(Some(id), "turn/start", params));
                }
                Protocol::Acp => {
                    let sid = provider_id.ok_or(starting_error)?;
                    let acp_set = |id: u64, cfg: &str, fallback: Option<(&str, &str)>, val: &str| match fallback {
                        Some((method, key)) => rpc(Some(id), method, json!({"sessionId":sid,key:val})),
                        None => rpc(Some(id), "session/set_config_option", json!({"sessionId":sid,"configId":cfg,"value":val})),
                    };
                    if let Some(m) = changed_model
                        && (state.models.is_empty() || state.models.iter().any(|item| item.id == m))
                    {
                        let fallback = (!state.model_uses_config).then_some(("session/set_model", "modelId"));
                        messages.push(acp_set(state.alloc_id(), "model", fallback, m));
                        model_sent = true;
                    }
                    let effective_model = model_sent
                        .then_some(next_model.as_deref())
                        .flatten()
                        .or(state.current_model.as_deref());
                    let effort_allowed = state.models.is_empty()
                        || state
                            .models
                            .iter()
                            .find(|item| Some(item.id.as_str()) == effective_model)
                            .is_some_and(|item| item.efforts.iter().any(|lvl| Some(lvl.as_str()) == changed_effort));
                    if state.has_thought_level && let Some(e) = changed_effort && effort_allowed {
                        messages.push(acp_set(state.alloc_id(), "thought_level", None, e));
                        effort_sent = true;
                    }
                    if let Some(m) = changed_mode && state.modes.iter().any(|item| item.id == m) {
                        let fallback = (!state.mode_uses_config).then_some(("session/set_mode", "modeId"));
                        messages.push(acp_set(state.alloc_id(), "mode", fallback, m));
                        mode_sent = true;
                    }
                    let mut prompt = Vec::new();
                    if !text.is_empty() || images.is_empty() {
                        prompt.push(json!({"type":"text","text":text}));
                    }
                    prompt.extend(images.iter().map(|img| json!({"type":"image","data":img.data_base64,"mimeType":img.mime_type})));
                    let id = state.alloc_id();
                    state.prompt_req_id = Some(id);
                    messages.push(rpc(Some(id), "session/prompt", json!({"sessionId":sid,"prompt":prompt})));
                }
            }
            Ok(())
        })();
        if let Err(err) = locked {
            remove_temp_images(temp_paths);
            return Err(err);
        }
        for message in messages {
            send_json(&entry.stdin, &message)?;
        }
        if (model_sent || effort_sent || mode_sent || applied_sandbox.is_some())
            && let Ok(mut state) = entry.state.lock()
        {
            if model_sent {
                state.current_model = next_model;
                state.claude_model_unpinned = false;
            }
            if effort_sent {
                state.current_effort = next_effort;
            }
            if mode_sent {
                state.current_mode = next_mode;
            }
            if let Some(s) = applied_sandbox {
                state.codex_sandbox_type = Some(s.into());
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn chat_cancel<R: Runtime>(app: AppHandle<R>, session_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let entry = app.state::<ChatSessions>().get(&session_id)?;
        let payload = {
            let mut state = entry.state.lock().map_err(|e| e.to_string())?;
            match entry.protocol {
                Protocol::Claude => json!({"type":"control_request","request_id":format!("c-{}", state.alloc_id()),"request":{"subtype":"interrupt"}}),
                Protocol::Codex => {
                    let (Some(tid), Some(turn_id)) = (state.provider_session_id.clone(), state.active_turn_id.clone()) else { return Ok(()) };
                    rpc(Some(state.alloc_id()), "turn/interrupt", json!({"threadId": tid, "turnId": turn_id}))
                }
                Protocol::Acp => {
                    let Some(sid) = state.provider_session_id.clone() else { return Ok(()) };
                    rpc(None, "session/cancel", json!({"sessionId": sid}))
                }
            }
        };
        send_json(&entry.stdin, &payload)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn chat_approve<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
    request_id: String,
    allow: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let entry = app.state::<ChatSessions>().get(&session_id)?;
        let pending = entry
            .state
            .lock()
            .map_err(|e| e.to_string())?
            .pending_approvals
            .remove(&request_id)
            .ok_or("Approval request is no longer pending")?;
        let payload = match pending {
            PendingApproval::Claude(input) => {
                let response = if allow { json!({"behavior":"allow","updatedInput":input}) } else { json!({"behavior":"deny","message":"Denied by user"}) };
                json!({"type":"control_response","response":{"subtype":"success","request_id":request_id,"response":response}})
            }
            PendingApproval::Codex { id } => json!({"jsonrpc":"2.0","id":id,"result":{"decision": if allow { "accept" } else { "decline" }}}),
            PendingApproval::Acp { id, allow: a, deny } => {
                let outcome = match if allow { a } else { deny } {
                    Some(option_id) => json!({"outcome":"selected","optionId":option_id}),
                    None => json!({"outcome":"cancelled"}),
                };
                json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
            }
        };
        send_json(&entry.stdin, &payload)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let val = |b: u8| match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut q = [0_u8; 4];
    let (mut len, mut saw_pad) = (0, false);
    for byte in input.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if saw_pad {
            return Err("Invalid base64 image data".into());
        }
        q[len] = byte;
        len += 1;
        if len == 4 {
            let (a, b) = (
                val(q[0]).ok_or("Invalid base64 image data")?,
                val(q[1]).ok_or("Invalid base64 image data")?,
            );
            out.push((a << 2) | (b >> 4));
            if q[2] != b'=' {
                let c = val(q[2]).ok_or("Invalid base64 image data")?;
                out.push((b << 4) | (c >> 2));
                if q[3] != b'=' {
                    let d = val(q[3]).ok_or("Invalid base64 image data")?;
                    out.push((c << 6) | d);
                }
            } else if q[3] != b'=' {
                return Err("Invalid base64 image data".into());
            }
            saw_pad = q[3] == b'=';
            len = 0;
        }
    }
    if len != 0 {
        return Err("Invalid base64 image data".into());
    }
    Ok(out)
}
