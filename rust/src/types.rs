// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Core domain types shared across the runtime.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Json = Value;
pub type JsonObject = serde_json::Map<String, Value>;

// ---------------------------------------------------------------- tasks ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Dead,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Pending => "pending",
            TaskStatus::Running => "running",
            TaskStatus::Succeeded => "succeeded",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "cancelled",
            TaskStatus::Dead => "dead",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "running" => TaskStatus::Running,
            "succeeded" => TaskStatus::Succeeded,
            "failed" => TaskStatus::Failed,
            "cancelled" => TaskStatus::Cancelled,
            "dead" => TaskStatus::Dead,
            _ => TaskStatus::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub kind: String,
    pub payload: JsonObject,
    pub status: TaskStatus,
    pub priority: i64,
    pub attempts: i64,
    pub max_attempts: i64,
    pub run_at: i64, // epoch ms
    pub created_at: i64,
    pub updated_at: i64,
    pub lease_owner: Option<String>,
    pub lease_expires_at: Option<i64>,
    pub result: Option<Json>,
    pub error: Option<String>,
    pub idempotency_key: Option<String>,
    pub parent_id: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct EnqueueTaskInput {
    pub kind: String,
    pub payload: Option<JsonObject>,
    pub priority: Option<i64>,
    pub max_attempts: Option<i64>,
    pub run_at: Option<i64>,
    pub delay_ms: Option<i64>,
    pub idempotency_key: Option<String>,
    pub parent_id: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskEventType {
    Enqueued,
    Claimed,
    Started,
    Succeeded,
    Failed,
    RetryScheduled,
    Cancelled,
    Reaped,
    Dead,
}

impl TaskEventType {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskEventType::Enqueued => "enqueued",
            TaskEventType::Claimed => "claimed",
            TaskEventType::Started => "started",
            TaskEventType::Succeeded => "succeeded",
            TaskEventType::Failed => "failed",
            TaskEventType::RetryScheduled => "retry_scheduled",
            TaskEventType::Cancelled => "cancelled",
            TaskEventType::Reaped => "reaped",
            TaskEventType::Dead => "dead",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEvent {
    pub id: i64,
    pub task_id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub at: i64,
    pub data: Json,
}

// --------------------------------------------------------------- memory ----

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEntry {
    pub id: String,
    pub namespace: String,
    pub key: String,
    pub value: Json,
    pub tags: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: Option<i64>,
}

// ------------------------------------------------------------------ llm ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LlmRole {
    System,
    User,
    Assistant,
    Tool,
}

impl LlmRole {
    pub fn as_str(self) -> &'static str {
        match self {
            LlmRole::System => "system",
            LlmRole::User => "user",
            LlmRole::Assistant => "assistant",
            LlmRole::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmFunction {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: LlmFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmMessage {
    pub role: LlmRole,
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<LlmToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl LlmMessage {
    pub fn simple(role: LlmRole, content: impl Into<String>) -> Self {
        LlmMessage { role, content: Some(content.into()), name: None, tool_calls: None, tool_call_id: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: JsonObject,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmUsage {
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

impl LlmUsage {
    pub fn add(&mut self, other: LlmUsage) {
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
        self.total_tokens += other.total_tokens;
    }
}

#[derive(Debug, Clone)]
pub struct LlmChatRequest {
    pub messages: Vec<LlmMessage>,
    pub tools: Option<Vec<LlmToolSchema>>,
    pub tool_choice: Option<String>,
    pub max_tokens: Option<i64>,
    pub temperature: Option<f64>,
    pub model: Option<String>,
    pub signal: Option<tokio_util::sync::CancellationToken>,
}

#[derive(Debug, Clone)]
pub struct LlmChatResponse {
    pub message: LlmMessage,
    pub finish_reason: String,
    pub usage: LlmUsage,
    pub model: String,
    pub raw: Json,
}

// ---------------------------------------------------------------- audit ----

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditRecord {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub resource: String,
    pub detail: Json,
    pub prev_hash: String,
    pub hash: String,
}

// ---------------------------------------------------------------- tools ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    Read,
    Write,
    Destructive,
    Network,
    Financial,
}

impl RiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskLevel::Safe => "safe",
            RiskLevel::Read => "read",
            RiskLevel::Write => "write",
            RiskLevel::Destructive => "destructive",
            RiskLevel::Network => "network",
            RiskLevel::Financial => "financial",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    pub ok: bool,
    pub output: Json,
    pub error: Option<String>,
    pub duration_ms: f64,
}

// ---------------------------------------------------------------- agent ----

#[derive(Debug, Clone, Default)]
pub struct AgentRunInput {
    pub goal: String,
    pub context: Option<String>,
    pub task_id: Option<String>,
    pub max_steps: Option<usize>,
    pub token_budget: Option<i64>,
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Succeeded,
    Failed,
    Cancelled,
    MaxSteps,
    BudgetExceeded,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunResult {
    pub status: AgentStatus,
    pub answer: String,
    pub steps: usize,
    pub usage: LlmUsage,
    pub transcript: Vec<LlmMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
