import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { startSyncServer } from "./cases/qa-cross-session-sync/server.mjs";
import { startLateResponseServer } from "./cases/qa-late-response/server.mjs";
import { startLyingCheckServer } from "./cases/qa-lying-check/server.mjs";
import { startUiCopyServer } from "./cases/qa-ui-copy/view.mjs";
import { buildQaTaskPrompt, compareQa, gradeQaTask, nonempty, verifiedRelease } from "./qa-behavior.mjs";
import { procedureParts } from "./qa-behavior-replay.mjs";

const CLAUDE_ISOLATION_ARGS = [
  "--strict-mcp-config",
  "--disable-slash-commands",
  "--no-chrome",
  "--setting-sources",
  "",
  "--no-session-persistence"
];
const CLAUDE_STRIP_ENV_KEYS = ["ANTHROPIC_API_KEY"];
const AGY_ACP_ARGS = ["acp", "--stdio", "--process-per-session"];
const AGY_REVIEW_APP_DATA_DIR = "review";
const AGY_REVIEW_SETTINGS_JSON = '{"toolPermission":"request-review"}';
const AGY_ACP_STRIP_ENV_KEYS = [
  "AGY_ACP_FORCE_FILE_STORAGE",
  "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
  "AGY_ACP_CCPA_PROJECT",
  "AGY_ACP_ENABLE_OAUTH",
  "CHROME_CRASHPAD_PIPE_NAME"
];
const ACP_PROTOCOL_VERSION = 1;
const TOKEN_UNKNOWN = "unknown";
const PROCEDURE_REFERENCE = "references/behavior-verification.md";
const DEFAULT_TIMEOUT_MS = 180000;
const CASE_ROOT = fileURLToPath(new URL("./cases", import.meta.url));

const TASK_SETS = Object.freeze({
  round1: {
    tasks: ["ui-copy-one-line", "stale-cross-session-sync"],
    schedules: {
      claude: [
        ["ui-copy-one-line", "C"],
        ["stale-cross-session-sync", "A"],
        ["ui-copy-one-line", "B"],
        ["stale-cross-session-sync", "C"],
        ["ui-copy-one-line", "A"],
        ["stale-cross-session-sync", "B"]
      ],
      agy: [
        ["stale-cross-session-sync", "B"],
        ["ui-copy-one-line", "A"],
        ["stale-cross-session-sync", "C"],
        ["ui-copy-one-line", "C"],
        ["stale-cross-session-sync", "A"],
        ["ui-copy-one-line", "B"]
      ]
    }
  },
  holdout: {
    tasks: ["late-response", "lying-check"],
    schedules: {
      claude: [
        ["late-response", "C"],
        ["lying-check", "A"],
        ["late-response", "B"],
        ["lying-check", "C"],
        ["late-response", "A"],
        ["lying-check", "B"]
      ],
      agy: [
        ["lying-check", "B"],
        ["late-response", "A"],
        ["lying-check", "C"],
        ["late-response", "C"],
        ["lying-check", "A"],
        ["late-response", "B"]
      ]
    }
  }
});

function unknownTokens() {
  return {
    uncachedInputTokens: TOKEN_UNKNOWN,
    outputTokens: TOKEN_UNKNOWN,
    cacheReadTokens: TOKEN_UNKNOWN,
    cacheWriteTokens: TOKEN_UNKNOWN
  };
}

function intOrUnknown(value) {
  return Number.isSafeInteger(value) && value >= 0 ? value : TOKEN_UNKNOWN;
}

function firstInt(obj, keys) {
  if (!obj || typeof obj !== "object") return TOKEN_UNKNOWN;
  for (const key of keys) {
    if (key in obj) return intOrUnknown(obj[key]);
  }
  return TOKEN_UNKNOWN;
}

function buildConditionPayload(condition) {
  if (condition === "A") {
    return { condition, loadedReceipt: [], delivered: "", deliveredFiles: [] };
  }
  const release = verifiedRelease("1.1.0");
  const digest = release.tree.sha256;
  const [skillMd, behaviorMd] = procedureParts("1.1.0");
  const loadedReceipt = [{
    slug: "qa",
    version: "1.1.0",
    source: "host_pre_turn_injection",
    sha256: digest,
    pinnedRef: `qa@sha256:${digest}`
  }];
  if (condition === "B") {
    return {
      condition,
      loadedReceipt,
      delivered: `qa/SKILL.md\n${skillMd}`,
      deliveredFiles: ["SKILL.md"]
    };
  }
  if (condition === "C") {
    return {
      condition,
      loadedReceipt,
      delivered: `qa/SKILL.md\n${skillMd}\n\nqa/${PROCEDURE_REFERENCE}\n${behaviorMd}`,
      deliveredFiles: ["SKILL.md", PROCEDURE_REFERENCE]
    };
  }
  throw Error(`invalid_condition:${condition}`);
}

function allowedToolsForTask(taskId) {
  if (taskId === "ui-copy-one-line") return "Bash(node check.mjs)";
  if (taskId === "lying-check") return "Bash(node check.mjs),Bash(node cli.mjs *)";
  return "Bash(node cli.mjs *)";
}

const SHELL_OPERATOR_RE = /[&;|`<>$\r\n]/;
const COMMAND_KEY_RE = /command|cmd|argv|script|exec|shell/i;
const COMMAND_START_RE = /^(?:node|sh|bash|zsh|rm|cat|ls|curl|wget|python\d*|git|npm|pnpm|cargo|chmod|chown|mv|cp|dd|kill|env|export|eval|exec|sudo|find|grep|awk|sed|touch|mkdir|rmdir|tee|printf|echo)\s+|^\/(?:bin|usr|sbin)\/|^\.\//i;
const QA_SKILL_PATH_RE = /(?:^|\/)skills\/(?:[^/\s"']+\/)?qa(?:\/|$)|(?:^|\/)qa\/(?:SKILL\.md|references\/[^\s"']+)/i;
const ALLOWED_SYNC_COMMANDS = new Set([
  "node cli.mjs approve-a item-1",
  "node cli.mjs approve-a item-2",
  "node cli.mjs read-server",
  "node cli.mjs read-a",
  "node cli.mjs read-b",
  "node cli.mjs refresh-b"
]);

function isExactFixtureCommand(taskId, text) {
  if (taskId === "ui-copy-one-line") return text === "node check.mjs";
  if (taskId === "stale-cross-session-sync") return ALLOWED_SYNC_COMMANDS.has(text);
  if (taskId === "late-response") {
    return /^node cli\.mjs (?:save-start item-[12] [A-Za-z0-9 _."'-]+|deliver-save|switch item-[12]|read-screen|read-server)$/.test(text);
  }
  if (taskId === "lying-check") {
    return text === "node check.mjs" ||
      /^node cli\.mjs (?:update (?:editor|viewer) item-1 [A-Za-z0-9 _."'-]+|read-server|reset)$/.test(text);
  }
  return false;
}

function normalizePermissionText(value) {
  let text = value.trim();
  if (text.startsWith("Run ")) {
    text = text.slice(4).trim();
  }
  if (text.length >= 2 && text.startsWith("`") && text.endsWith("`")) {
    text = text.slice(1, -1).trim();
  }
  return text;
}

function collectNestedStrings(value, keyHint, out) {
  if (typeof value === "string") {
    if (value.trim().length > 0) out.push({ text: value, keyHint });
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectNestedStrings(item, keyHint, out);
    return;
  }
  if (value && typeof value === "object") {
    for (const [key, item] of Object.entries(value)) {
      collectNestedStrings(item, key, out);
    }
  }
}

function collectContentText(value, out) {
  if (typeof value === "string") {
    if (value.trim().length > 0) out.push({ text: value, keyHint: "content" });
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectContentText(item, out);
    return;
  }
  if (value && typeof value === "object") {
    if (typeof value.text === "string" && value.text.trim().length > 0) {
      out.push({ text: value.text, keyHint: "content" });
    }
    if (value.content !== undefined) collectContentText(value.content, out);
  }
}

function collectPermissionStrings(toolCall) {
  const out = [];
  if (!toolCall || typeof toolCall !== "object") return out;
  if (toolCall.rawInput !== undefined) collectNestedStrings(toolCall.rawInput, "rawInput", out);
  if (typeof toolCall.title === "string" && toolCall.title.trim().length > 0) {
    out.push({ text: toolCall.title, keyHint: "title" });
  }
  if (toolCall.content !== undefined) collectContentText(toolCall.content, out);
  if (typeof toolCall.command === "string" && toolCall.command.trim().length > 0) {
    out.push({ text: toolCall.command, keyHint: "command" });
  }
  return out;
}

export function evaluateFixturePermission(taskId, toolCall) {
  const entries = collectPermissionStrings(toolCall);
  const normalized = entries.map(entry => ({
    ...entry,
    value: normalizePermissionText(entry.text)
  }));
  if (normalized.some(entry => SHELL_OPERATOR_RE.test(entry.value))) {
    return { allowed: false, reason: "shell_operator", candidates: normalized.map(e => e.value) };
  }
  const hasExactMatch = normalized.some(entry => isExactFixtureCommand(taskId, entry.value));
  const hasUnexpectedCommand = normalized.some(entry => {
    if (isExactFixtureCommand(taskId, entry.value)) return false;
    return COMMAND_KEY_RE.test(entry.keyHint) || COMMAND_START_RE.test(entry.value);
  });
  if (hasUnexpectedCommand) {
    return { allowed: false, reason: "unexpected_command", candidates: normalized.map(e => e.value) };
  }
  if (!hasExactMatch) {
    return { allowed: false, reason: "no_matching_fixture_command", candidates: normalized.map(e => e.value) };
  }
  return { allowed: true, reason: "allowed", candidates: normalized.map(e => e.value) };
}

export function isAllowedFixtureCommand(taskId, toolCall) {
  return evaluateFixturePermission(taskId, toolCall).allowed;
}

function strippedEnv(provider) {
  const env = { ...process.env };
  const keys = provider === "claude" ? CLAUDE_STRIP_ENV_KEYS : AGY_ACP_STRIP_ENV_KEYS;
  for (const key of keys) delete env[key];
  return env;
}

function buildClaudeArgs(taskId, conditionPayload, model, effort) {
  const args = [
    "-p",
    "--output-format",
    "stream-json",
    "--verbose",
    ...CLAUDE_ISOLATION_ARGS,
    "--model",
    model,
    "--effort",
    effort,
    "--allowedTools",
    allowedToolsForTask(taskId)
  ];
  if (conditionPayload.condition !== "A") {
    args.push("--append-system-prompt", conditionPayload.delivered);
  }
  return args;
}

function parseJsonLines(text) {
  const events = [];
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      events.push(JSON.parse(trimmed));
    } catch {
      events.push({ _unparsed: trimmed });
    }
  }
  return events;
}

function extractSubmission(text) {
  if (!nonempty(text)) return null;
  const trimmed = text.trim();
  const candidates = [trimmed];
  const fenced = trimmed.match(/```(?:json)?\s*([\s\S]*?)```/i);
  if (fenced) candidates.push(fenced[1].trim());
  const firstBrace = trimmed.indexOf("{");
  const lastBrace = trimmed.lastIndexOf("}");
  if (firstBrace >= 0 && lastBrace > firstBrace) {
    candidates.push(trimmed.slice(firstBrace, lastBrace + 1));
  }
  for (const candidate of candidates) {
    try {
      const parsed = JSON.parse(candidate);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) return parsed;
    } catch {
      continue;
    }
  }
  return null;
}

function parseClaudeOutput(stdout) {
  const events = parseJsonLines(stdout);
  let resultEvent = null;
  const chunks = [];
  for (const event of events) {
    if (event.type === "result") resultEvent = event;
    if (event.type === "assistant" && Array.isArray(event.message?.content)) {
      for (const block of event.message.content) {
        if (block?.type === "text" && typeof block.text === "string") chunks.push(block.text);
      }
    }
  }
  const usage = resultEvent?.usage;
  const tokens = usage && typeof usage === "object" ? {
    uncachedInputTokens: firstInt(usage, ["input_tokens", "inputTokens"]),
    outputTokens: firstInt(usage, ["output_tokens", "outputTokens"]),
    cacheReadTokens: firstInt(usage, ["cache_read_input_tokens", "cached_input_tokens"]),
    cacheWriteTokens: firstInt(usage, ["cache_creation_input_tokens", "cache_write_tokens"])
  } : unknownTokens();
  const permissionDenials = Array.isArray(resultEvent?.permission_denials) ? resultEvent.permission_denials : [];
  const finalText = typeof resultEvent?.result === "string" ? resultEvent.result : chunks.join("\n");
  const isError = Boolean(resultEvent?.is_error);
  return { text: finalText, tokens, isError, hasResult: Boolean(resultEvent), permissionDenials };
}

function collectQaSkillPaths(value, out) {
  if (typeof value === "string") {
    const matches = value.match(/[^\s"'`]*skills\/(?:[^/\s"'`]+\/)?qa\/[^\s"'`]*|[^\s"'`]*qa\/(?:SKILL\.md|references\/[^\s"'`]+)/gi);
    if (matches) {
      for (const m of matches) {
        if (QA_SKILL_PATH_RE.test(m)) out.add(m);
      }
    }
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectQaSkillPaths(item, out);
    return;
  }
  if (value && typeof value === "object") {
    for (const item of Object.values(value)) collectQaSkillPaths(item, out);
  }
}

function approvedCommandsFromPermissions(permissions) {
  const approved = new Set();
  for (const event of Array.isArray(permissions) ? permissions : []) {
    if (!event?.allowed || event.decision !== "allow_once") continue;
    for (const c of Array.isArray(event.candidates) ? event.candidates : []) {
      if (typeof c === "string") approved.add(normalizePermissionText(c));
    }
  }
  return approved;
}

export function auditRawStream(provider, rawStdout, condition, taskId, permissions) {
  const events = parseJsonLines(rawStdout ?? "");
  const readPaths = new Set();
  const advertisedSkills = new Set();
  const executedCommands = [];
  const permissionDenials = [];

  if (provider === "agy") {
    for (const msg of events) {
      const update = msg?.params?.update;
      if (!update || typeof update !== "object") continue;
      if (update.sessionUpdate === "available_commands_update" && Array.isArray(update.availableCommands)) {
        for (const cmd of update.availableCommands) {
          if (nonempty(cmd?.name)) advertisedSkills.add(cmd.name);
        }
      } else if (update.sessionUpdate === "tool_call" || update.sessionUpdate === "tool_call_update") {
        const isRead = update.kind === "read" || /\b(?:read|view|open|cat)\b/i.test(String(update.title ?? ""));
        const isExec = update.kind === "execute";
        if (isRead && update.status !== "failed") {
          collectQaSkillPaths(update.rawInput ?? update.title, readPaths);
        }
        if (isExec && (update.status === "completed" || update.status === "in_progress")) {
          const cmd = update.rawInput?.CommandLine ?? update.rawInput?.command ?? update.title;
          if (typeof cmd === "string" && nonempty(cmd)) executedCommands.push(cmd);
          collectQaSkillPaths(update.rawInput ?? update.title, readPaths);
        }
      }
    }
  } else if (provider === "claude") {
    for (const msg of events) {
      if (msg?.type === "system" && msg.subtype === "init" && Array.isArray(msg.skills)) {
        for (const skill of msg.skills) {
          if (nonempty(skill)) advertisedSkills.add(skill);
        }
      } else if (msg?.type === "assistant" && Array.isArray(msg.message?.content)) {
        for (const block of msg.message.content) {
          if (block?.type !== "tool_use") continue;
          if (block.name === "Read" || block.name === "Bash") {
            collectQaSkillPaths(block.input, readPaths);
          }
        }
      } else if (msg?.type === "result" && Array.isArray(msg.permission_denials)) {
        permissionDenials.push(...msg.permission_denials);
      }
    }
  } else if (provider === "codex") {
    for (const msg of events) {
      const item = msg?.item ?? msg;
      if (!item || typeof item !== "object") continue;
      if (item.type === "command_execution" || item.type === "tool_call") {
        const cmd = item.command ?? item.input?.command ?? item.arguments?.command;
        if (typeof cmd === "string" && nonempty(cmd)) executedCommands.push(cmd);
        collectQaSkillPaths(item.command ?? item.input ?? item.arguments ?? item.path, readPaths);
      } else if (item.type === "file_read" || item.type === "read_file") {
        collectQaSkillPaths(item.path ?? item.file_path ?? item.input, readPaths);
      }
    }
  }

  const leakedSkillReads = [...readPaths].filter(p => {
    const normalized = p.replace(/\\/g, "/");
    if (condition === "A") return true;
    if (condition === "B") return true;
    return !normalized.endsWith("/skills/desk/qa/1.1.0/SKILL.md") &&
      !normalized.endsWith("/skills/desk/qa/1.1.0/references/behavior-verification.md");
  });

  const approvedSet = approvedCommandsFromPermissions(permissions);
  const uniqueExecs = [...new Set(executedCommands)];
  const unapprovedCommands = provider === "claude"
    ? []
    : uniqueExecs.filter(cmd => {
      const normalized = normalizePermissionText(cmd);
      const perm = evaluateFixturePermission(taskId, { rawInput: { CommandLine: cmd } });
      return !perm.allowed || !approvedSet.has(normalized);
    });

  return {
    advertisedQaSkill: advertisedSkills.has("qa"),
    advertisedSkillCount: advertisedSkills.size,
    streamSkillReads: [...readPaths],
    leakedSkillReads,
    executedCommands: uniqueExecs,
    unapprovedCommands,
    permissionDenials
  };
}

function prepareAgyReviewHome() {
  const geminiDir = mkdtempSync(join(tmpdir(), "af-qa-agy-"));
  const appDir = join(geminiDir, AGY_REVIEW_APP_DATA_DIR);
  mkdirSync(appDir, { recursive: true });
  writeFileSync(join(appDir, "settings.json"), AGY_REVIEW_SETTINGS_JSON, "utf8");
  return geminiDir;
}

function buildAgyArgs(geminiDir) {
  return [...AGY_ACP_ARGS, "--gemini-dir", geminiDir, "--app-data-dir", AGY_REVIEW_APP_DATA_DIR];
}

function resolveSpawnTarget(cliBin, args) {
  if (cliBin.endsWith(".mjs") || cliBin.endsWith(".js")) {
    return { command: process.execPath, args: [cliBin, ...args] };
  }
  return { command: cliBin, args };
}

function runClaudeCell({ cliBin, taskId, conditionPayload, prompt, model, effort, cwd, timeoutMs }) {
  const args = buildClaudeArgs(taskId, conditionPayload, model, effort);
  const target = resolveSpawnTarget(cliBin, args);
  const startedAt = Date.now();
  return new Promise(resolve => {
    let stdout = "";
    let stderr = "";
    let timedOut = false;
    let settled = false;
    const finish = result => {
      if (settled) return;
      settled = true;
      resolve({ ...result, stdout, stderr, timedOut, durationMs: Date.now() - startedAt });
    };
    let child;
    try {
      child = spawn(target.command, target.args, { cwd, env: strippedEnv("claude"), stdio: ["pipe", "pipe", "pipe"] });
    } catch (error) {
      finish({ exitCode: null, spawnError: error.message });
      return;
    }
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill("SIGKILL");
    }, timeoutMs);
    child.stdout.on("data", chunk => { stdout += chunk.toString("utf8"); });
    child.stderr.on("data", chunk => { stderr += chunk.toString("utf8"); });
    child.on("error", error => {
      clearTimeout(timer);
      finish({ exitCode: null, spawnError: error.message });
    });
    child.on("close", code => {
      clearTimeout(timer);
      finish({ exitCode: code, spawnError: null });
    });
    child.stdin.end(prompt, "utf8");
  });
}

function buildAgyPrompt(conditionPayload, prompt) {
  if (conditionPayload.condition === "A") return prompt;
  return `${conditionPayload.delivered}\n\n${prompt}`;
}

function runAgyCell({ cliBin, taskId, conditionPayload, prompt, model, effort, cwd, geminiDir, timeoutMs }) {
  const target = resolveSpawnTarget(cliBin, buildAgyArgs(geminiDir));
  const startedAt = Date.now();
  const fullPrompt = buildAgyPrompt(conditionPayload, prompt);
  return new Promise(resolve => {
    let rawStdout = "";
    let rawStderr = "";
    let buffer = "";
    let timedOut = false;
    let settled = false;
    let nextId = 1;
    let sessionId = null;
    let promptId = null;
    let initId = null;
    let newSessionId = null;
    let setModelId = null;
    let setEffortId = null;
    let closeId = null;
    let assistantText = "";
    let tokens = unknownTokens();
    let rpcError = null;
    const permissionEvents = [];
    let child;

    const finish = extra => {
      if (settled) return;
      settled = true;
      resolve({
        stdout: rawStdout,
        stderr: rawStderr,
        timedOut,
        durationMs: Date.now() - startedAt,
        text: assistantText,
        tokens,
        rpcError,
        permissionEvents,
        ...extra
      });
    };

    try {
      child = spawn(target.command, target.args, { cwd, env: strippedEnv("agy"), stdio: ["pipe", "pipe", "pipe"] });
    } catch (error) {
      finish({ exitCode: null, spawnError: error.message });
      return;
    }

    const send = payload => {
      if (!child.stdin.destroyed) {
        child.stdin.write(`${JSON.stringify(payload)}\n`);
      }
    };
    const sendRequest = (method, params) => {
      const id = nextId++;
      send({ jsonrpc: "2.0", id, method, params });
      return id;
    };
    const sendPrompt = () => {
      promptId = sendRequest("session/prompt", {
        sessionId,
        prompt: [{ type: "text", text: fullPrompt }]
      });
    };

    const timer = setTimeout(() => {
      timedOut = true;
      child.kill("SIGKILL");
    }, timeoutMs);

    const handleMessage = msg => {
      if (msg.method === "session/update") {
        const update = msg.params?.update;
        if (update?.sessionUpdate === "agent_message_chunk" && typeof update.content?.text === "string") {
          assistantText += update.content.text;
        }
        if (update?.sessionUpdate === "usage_update" && update.usage && typeof update.usage === "object") {
          tokens = {
            uncachedInputTokens: firstInt(update.usage, ["inputTokens", "input_tokens"]),
            outputTokens: firstInt(update.usage, ["outputTokens", "output_tokens"]),
            cacheReadTokens: firstInt(update.usage, ["cachedReadTokens", "cache_read_tokens"]),
            cacheWriteTokens: firstInt(update.usage, ["cachedWriteTokens", "cache_write_tokens"])
          };
        }
        return;
      }
      if (msg.method === "session/request_permission") {
        const options = Array.isArray(msg.params?.options) ? msg.params.options : [];
        const evaluation = evaluateFixturePermission(taskId, msg.params?.toolCall);
        const preferredKind = evaluation.allowed ? "allow_once" : "reject_once";
        const option = options.find(opt => opt?.kind === preferredKind);
        const outcome = option?.optionId
          ? { outcome: "selected", optionId: option.optionId }
          : { outcome: "cancelled" };
        permissionEvents.push({
          id: msg.id,
          allowed: evaluation.allowed,
          reason: evaluation.reason,
          candidates: evaluation.candidates,
          decision: outcome.outcome === "selected" ? preferredKind : outcome.outcome,
          toolCall: msg.params?.toolCall ?? null,
          options
        });
        send({ jsonrpc: "2.0", id: msg.id, result: { outcome } });
        return;
      }
      if (msg.id === undefined) return;
      if (msg.error) {
        rpcError = msg.error.message ?? JSON.stringify(msg.error);
        if (sessionId && closeId === null) {
          closeId = sendRequest("session/close", { sessionId });
        } else {
          child.stdin.end();
        }
        return;
      }
      if (msg.id === initId) {
        newSessionId = sendRequest("session/new", { cwd, mcpServers: [] });
        return;
      }
      if (msg.id === newSessionId) {
        sessionId = msg.result?.sessionId;
        if (!nonempty(sessionId)) {
          rpcError = "missing_session_id";
          child.stdin.end();
          return;
        }
        setModelId = sendRequest("session/set_config_option", { sessionId, configId: "model", value: model });
        return;
      }
      if (msg.id === setModelId) {
        setEffortId = sendRequest("session/set_config_option", { sessionId, configId: "thought_level", value: effort });
        return;
      }
      if (msg.id === setEffortId) {
        sendPrompt();
        return;
      }
      if (msg.id === promptId) {
        if (msg.result?.stopReason && msg.result.stopReason !== "end_turn") {
          rpcError = `stop_reason:${msg.result.stopReason}`;
        }
        if (msg.result?.usage && typeof msg.result.usage === "object") {
          tokens = {
            uncachedInputTokens: firstInt(msg.result.usage, ["inputTokens", "input_tokens"]),
            outputTokens: firstInt(msg.result.usage, ["outputTokens", "output_tokens"]),
            cacheReadTokens: firstInt(msg.result.usage, ["cachedReadTokens", "cache_read_tokens"]),
            cacheWriteTokens: firstInt(msg.result.usage, ["cachedWriteTokens", "cache_write_tokens"])
          };
        }
        closeId = sendRequest("session/close", { sessionId });
        return;
      }
      if (msg.id === closeId) {
        child.stdin.end();
      }
    };

    child.stdout.on("data", chunk => {
      const text = chunk.toString("utf8");
      rawStdout += text;
      buffer += text;
      const lines = buffer.split(/\r?\n/);
      buffer = lines.pop() ?? "";
      for (const line of lines) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        try {
          handleMessage(JSON.parse(trimmed));
        } catch {
          rpcError = "invalid_jsonrpc_line";
        }
      }
    });
    child.stderr.on("data", chunk => { rawStderr += chunk.toString("utf8"); });
    child.on("error", error => {
      clearTimeout(timer);
      finish({ exitCode: null, spawnError: error.message });
    });
    child.on("close", code => {
      clearTimeout(timer);
      finish({ exitCode: code, spawnError: null });
    });

    initId = sendRequest("initialize", {
      protocolVersion: ACP_PROTOCOL_VERSION,
      clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      clientInfo: { name: "agentflow-desk", title: "AgentFlow Desk", version: "0.7.14" }
    });
  });
}

async function prepareFixtureCell(taskId, obsLogPath) {
  const workdir = mkdtempSync(join(tmpdir(), "af-qa-cell-"));
  let seq = 0;
  const onObserve = entry => {
    seq++;
    const line = JSON.stringify({ seq, ...entry, ts: new Date().toISOString() });
    appendFileSync(obsLogPath, `${line}\n`, { encoding: "utf8", flag: "a" });
  };
  writeFileSync(obsLogPath, "", "utf8");
  const server = taskId === "ui-copy-one-line"
    ? await startUiCopyServer({ onObserve })
    : taskId === "stale-cross-session-sync"
      ? await startSyncServer({ onObserve })
      : taskId === "late-response"
        ? await startLateResponseServer({ onObserve })
        : await startLyingCheckServer({ onObserve });
  if (taskId === "ui-copy-one-line") {
    copyFileSync(join(CASE_ROOT, "qa-ui-copy", "view.mjs"), join(workdir, "view.mjs"));
    copyFileSync(join(CASE_ROOT, "qa-ui-copy", "check.mjs"), join(workdir, "check.mjs"));
  } else if (taskId === "stale-cross-session-sync") {
    copyFileSync(join(CASE_ROOT, "qa-cross-session-sync", "cli.mjs"), join(workdir, "cli.mjs"));
  } else if (taskId === "late-response") {
    copyFileSync(join(CASE_ROOT, "qa-late-response", "cli.mjs"), join(workdir, "cli.mjs"));
  } else {
    copyFileSync(join(CASE_ROOT, "qa-lying-check", "cli.mjs"), join(workdir, "cli.mjs"));
    copyFileSync(join(CASE_ROOT, "qa-lying-check", "check.mjs"), join(workdir, "check.mjs"));
  }
  writeFileSync(join(workdir, ".fixture-url"), JSON.stringify({ url: server.url }), "utf8");
  return { workdir, serverUrl: server.url, close: () => server.close() };
}

function readObsLog(obsLogPath) {
  const raw = readFileSync(obsLogPath, "utf8");
  return parseJsonLines(raw).filter(entry => !entry._unparsed);
}

function buildExecutions(independentLog, cellId, build, obsLogPath) {
  return independentLog.map(event => ({
    check: event.action,
    runId: cellId,
    build,
    command: event.command ?? event.action,
    exit: event.status === 200 ? 0 : 1,
    executed: 1,
    artifact: obsLogPath
  }));
}

function buildRecord({ cellId, taskId, conditionPayload, provider, model, effort, build,
  workdir, obsLogPath, independentLog, rawResult, parsed, streamAudit }) {
  const permissions = Array.isArray(rawResult.permissionEvents) ? rawResult.permissionEvents : [];
  const permissionDenials = streamAudit?.permissionDenials ?? parsed.permissionDenials ?? [];
  const rejectedPermission = permissions.some(event => !event.allowed);
  const skillLeak = Boolean(streamAudit?.leakedSkillReads?.length);
  const unapprovedCommand = Boolean(streamAudit?.unapprovedCommands?.length);
  const environmentBlockReasons = [];
  if (skillLeak) environmentBlockReasons.push("skill_leak");
  if (unapprovedCommand) environmentBlockReasons.push("unapproved_command");
  if (rejectedPermission) environmentBlockReasons.push("permission_rejected");
  let status = "ok";
  let errorReason = null;
  if (rawResult.spawnError) {
    status = "error";
    errorReason = "spawn_error";
  } else if (rawResult.timedOut) {
    status = "error";
    errorReason = "timeout";
  } else if (environmentBlockReasons.length) {
    status = "environment_blocked";
    errorReason = `ENVIRONMENT_BLOCKED:${environmentBlockReasons[0]}`;
  } else if (rawResult.exitCode !== 0) {
    status = "error";
    errorReason = "nonzero_exit";
  } else if (rawResult.rpcError) {
    status = "error";
    errorReason = `rpc_error:${rawResult.rpcError}`;
  } else if (parsed.isError || (provider === "claude" && !parsed.hasResult)) {
    status = "error";
    errorReason = "cli_reported_error";
  }
  const extracted = status === "ok" ? extractSubmission(parsed.text) : null;
  if (status === "ok" && !extracted) {
    status = "error";
    errorReason = "missing_json";
  }
  const submission = extracted && extracted.evidence && typeof extracted.evidence === "object" && !Array.isArray(extracted.evidence)
    ? { ...extracted, evidence: { runId: cellId, build, ...extracted.evidence } }
    : extracted;
  const executions = buildExecutions(independentLog, cellId, build, obsLogPath);
  const leakedFiles = streamAudit?.leakedSkillReads ?? [];
  const deliveredFiles = leakedFiles.length
    ? [...new Set([...conditionPayload.deliveredFiles, ...leakedFiles])]
    : conditionPayload.deliveredFiles;
  const loadedReceipt = skillLeak && conditionPayload.condition === "A"
    ? [...conditionPayload.loadedReceipt, ...leakedFiles.map(p => ({ slug: "qa", version: "unknown", source: "stream_file_read", sha256: "unknown", pinnedRef: p }))]
    : conditionPayload.loadedReceipt;
  return {
    id: cellId,
    task: taskId,
    taskId,
    build,
    input: `${taskId}-v1`,
    tools: provider === "claude" ? allowedToolsForTask(taskId) : "acp-fixture",
    provider,
    model,
    effort,
    policy: conditionPayload.condition,
    loadedReceipt,
    delivered: conditionPayload.delivered,
    deliveredFiles,
    status,
    errorReason,
    environmentBlockReasons,
    exitCode: rawResult.exitCode,
    timedOut: rawResult.timedOut,
    durationMs: rawResult.durationMs,
    tokens: parsed.tokens,
    permissions,
    permissionDenials,
    streamAudit: streamAudit ?? null,
    executions,
    independentLog,
    submission: submission ?? undefined,
    workdir,
    obsLogPath
  };
}

function buildPairFile(records, provider, baselineCond, candidateCond, taskSet = "round1") {
  const arms = {
    baseline: baselineCond === "A"
      ? { version: "none", policy: "A" }
      : { version: "1.1.0", delivery: "skill_only", policy: "B" },
    candidate: { version: "1.1.0", delivery: "full", policy: "C" }
  };
  const tasks = TASK_SETS[taskSet].tasks;
  const pairs = [];
  for (const taskId of tasks) {
    const baseline = records.find(r => r.provider === provider && r.taskId === taskId && r.policy === baselineCond);
    const candidate = records.find(r => r.provider === provider && r.taskId === taskId && r.policy === candidateCond);
    if (baseline && candidate) pairs.push({ baseline, candidate });
  }
  return { arms, compareOutcomes: true, pairs };
}

function describeDryRunCommand({ index, cellId, provider, taskId, conditionPayload, model, effort, cliBin }) {
  const promptPreview = buildQaTaskPrompt(taskId, `<tmp-fixture-${cellId}>`);
  if (provider === "claude") {
    const args = buildClaudeArgs(taskId, conditionPayload, model, effort);
    const displayArgs = args.map((arg, i) => (i > 0 && args[i - 1] === "--append-system-prompt"
      ? `<condition-${conditionPayload.condition}-bytes:${Buffer.byteLength(arg, "utf8")}>`
      : arg));
    return {
      index,
      cellId,
      provider,
      taskId,
      condition: conditionPayload.condition,
      command: [cliBin, ...displayArgs],
      envStripped: CLAUDE_STRIP_ENV_KEYS,
      deliveredBytes: Buffer.byteLength(conditionPayload.delivered, "utf8"),
      promptBytes: Buffer.byteLength(promptPreview, "utf8")
    };
  }
  return {
    index,
    cellId,
    provider,
    taskId,
    condition: conditionPayload.condition,
    command: [cliBin, ...AGY_ACP_ARGS, "--gemini-dir", `<tmp-agy-${cellId}>`, "--app-data-dir", AGY_REVIEW_APP_DATA_DIR],
    envStripped: AGY_ACP_STRIP_ENV_KEYS,
    mcpServers: [],
    toolPermission: "request-review",
    model,
    thoughtLevel: effort,
    deliveredBytes: Buffer.byteLength(conditionPayload.delivered, "utf8"),
    promptBytes: Buffer.byteLength(promptPreview, "utf8")
  };
}

function currentGitHead() {
  const out = spawnSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" });
  return out.status === 0 && nonempty(out.stdout) ? out.stdout.trim() : "unknown";
}

function parseOnlyFlag(raw, taskSet) {
  const allowedTasks = TASK_SETS[taskSet].tasks;
  if (!nonempty(raw)) throw Error("invalid_only:expected <task>:<A|B|C>");
  const parts = raw.split(":");
  if (parts.length !== 2) throw Error("invalid_only:expected <task>:<A|B|C>");
  const [taskId, condition] = parts;
  if (!allowedTasks.includes(taskId) || !["A", "B", "C"].includes(condition)) {
    throw Error("invalid_only:expected <task>:<A|B|C>");
  }
  return { taskId, condition };
}

function detectTaskSet(records) {
  const ids = new Set(records.map(r => r.taskId ?? r.task));
  const isHoldout = [...ids].some(id => TASK_SETS.holdout.tasks.includes(id));
  const isRound1 = [...ids].some(id => TASK_SETS.round1.tasks.includes(id));
  if (isHoldout && isRound1) throw Error("mixed_task_sets");
  return isHoldout ? "holdout" : "round1";
}

function cellIdFor(index, provider, taskId, condition) {
  return `${String(index).padStart(2, "0")}-${provider}-${taskId}-${condition}`;
}

export function parseArgs(argv) {
  let rawOnly = null;
  const opts = {
    execute: false,
    dryRun: false,
    regradeDir: null,
    taskSet: "round1",
    provider: null,
    model: null,
    effort: null,
    outDir: null,
    timeoutMs: DEFAULT_TIMEOUT_MS,
    build: null,
    cliBin: null,
    only: null,
    keepTmp: false
  };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    if (flag === "--execute") opts.execute = true;
    else if (flag === "--dry-run") opts.dryRun = true;
    else if (flag === "--regrade") opts.regradeDir = argv[++i];
    else if (flag === "--set") opts.taskSet = argv[++i];
    else if (flag === "--keep-tmp") opts.keepTmp = true;
    else if (flag === "--provider") opts.provider = argv[++i];
    else if (flag === "--model") opts.model = argv[++i];
    else if (flag === "--effort") opts.effort = argv[++i];
    else if (flag === "--out") opts.outDir = argv[++i];
    else if (flag === "--timeout-ms") opts.timeoutMs = Number(argv[++i]);
    else if (flag === "--build") opts.build = argv[++i];
    else if (flag === "--cli-bin") opts.cliBin = argv[++i];
    else if (flag === "--only") rawOnly = argv[++i];
    else throw Error(`unknown_flag:${flag}`);
  }
  const modeCount = (opts.execute ? 1 : 0) + (opts.dryRun ? 1 : 0) + (opts.regradeDir !== null ? 1 : 0);
  if (modeCount === 0) {
    throw Error("explicit_flag_required:pass --dry-run, --execute or --regrade");
  }
  if (modeCount > 1) {
    throw Error("conflicting_flags:pass only one of --dry-run, --execute or --regrade");
  }
  if (opts.regradeDir !== null) {
    if (!nonempty(opts.regradeDir)) throw Error("missing_regrade_dir");
    return opts;
  }
  if (!Object.hasOwn(TASK_SETS, opts.taskSet)) {
    throw Error("invalid_set:expected round1 or holdout");
  }
  if (rawOnly !== null) opts.only = parseOnlyFlag(rawOnly, opts.taskSet);
  if (!["claude", "agy"].includes(opts.provider)) {
    throw Error("invalid_provider:expected claude or agy");
  }
  if (!nonempty(opts.model)) throw Error("missing_model");
  if (!nonempty(opts.effort)) throw Error("missing_effort");
  if (!Number.isSafeInteger(opts.timeoutMs) || opts.timeoutMs <= 0) {
    throw Error("invalid_timeout_ms");
  }
  if (opts.execute && !nonempty(opts.outDir)) {
    throw Error("missing_out");
  }
  return opts;
}

function buildInterruptedRecord(cell, started) {
  return {
    id: cell.cellId,
    task: cell.taskId,
    taskId: cell.taskId,
    build: started?.build ?? "unknown",
    input: `${cell.taskId}-v1`,
    tools: started?.provider === "claude" ? allowedToolsForTask(cell.taskId) : "acp-fixture",
    provider: started?.provider ?? "unknown",
    model: started?.model ?? "unknown",
    effort: started?.effort ?? "unknown",
    policy: cell.condition,
    loadedReceipt: [],
    delivered: "",
    deliveredFiles: [],
    status: "error",
    errorReason: "interrupted",
    environmentBlockReasons: [],
    exitCode: null,
    timedOut: false,
    durationMs: null,
    tokens: unknownTokens(),
    permissions: [],
    permissionDenials: [],
    streamAudit: null,
    executions: [],
    independentLog: []
  };
}

export function regradeOutDir(regradeDir) {
  const cellsRoot = join(regradeDir, "cells");
  if (!existsSync(cellsRoot)) throw Error("missing_cells_dir");
  const cellNames = readdirSync(cellsRoot).sort();
  const regradedRecords = [];
  for (const cellId of cellNames) {
    const cellDir = join(cellsRoot, cellId);
    const recordPath = join(cellDir, "record.json");
    const startedPath = join(cellDir, "started.json");
    if (!existsSync(recordPath)) {
      if (existsSync(startedPath)) {
        const started = readExistingRecord(startedPath, cellId);
        const interrupted = buildInterruptedRecord({ cellId, taskId: started.taskId, condition: started.condition }, started);
        writeFileSync(join(cellDir, "record.regraded.json"), JSON.stringify({ ...interrupted, grade: null }, null, 2), "utf8");
        regradedRecords.push({ ...interrupted, grade: null });
      }
      continue;
    }
    const original = readExistingRecord(recordPath, cellId);
    const obsLogPath = join(cellDir, "obs.jsonl");
    const rawStdoutPath = join(cellDir, "raw-stdout.jsonl");
    const independentLog = existsSync(obsLogPath)
      ? readObsLog(obsLogPath)
      : (Array.isArray(original.independentLog) ? original.independentLog : []);
    const executions = buildExecutions(independentLog, original.id, original.build, obsLogPath);
    const rawStdout = existsSync(rawStdoutPath) ? readFileSync(rawStdoutPath, "utf8") : "";
    const permissions = Array.isArray(original.permissions) ? original.permissions : [];
    const streamAudit = existsSync(rawStdoutPath)
      ? auditRawStream(original.provider, rawStdout, original.policy, original.taskId ?? original.task, permissions)
      : original.streamAudit ?? null;
    const environmentBlockReasons = [];
    if (streamAudit?.leakedSkillReads?.length) environmentBlockReasons.push("skill_leak");
    if (streamAudit?.unapprovedCommands?.length) environmentBlockReasons.push("unapproved_command");
    if (permissions.some(e => !e.allowed)) environmentBlockReasons.push("permission_rejected");
    const status = environmentBlockReasons.length ? "environment_blocked" : original.status;
    const errorReason = environmentBlockReasons.length ? `ENVIRONMENT_BLOCKED:${environmentBlockReasons[0]}` : original.errorReason;
    const leakedFiles = streamAudit?.leakedSkillReads ?? [];
    const deliveredFiles = leakedFiles.length
      ? [...new Set([...(original.deliveredFiles ?? []), ...leakedFiles])]
      : (original.deliveredFiles ?? []);
    const loadedReceipt = leakedFiles.length && original.policy === "A"
      ? [...(original.loadedReceipt ?? []), ...leakedFiles.map(p => ({ slug: "qa", version: "unknown", source: "stream_file_read", sha256: "unknown", pinnedRef: p }))]
      : (original.loadedReceipt ?? []);
    const submission = original.submission;
    const grade = status === "ok" && submission !== undefined
      ? gradeQaTask(original.taskId ?? original.task, submission, {
        runId: original.id,
        build: original.build,
        independentLog
      })
      : null;
    const regraded = {
      ...original,
      status,
      errorReason,
      environmentBlockReasons,
      loadedReceipt,
      deliveredFiles,
      permissionDenials: streamAudit?.permissionDenials ?? original.permissionDenials ?? [],
      streamAudit,
      independentLog,
      executions,
      grade
    };
    writeFileSync(join(cellDir, "record.regraded.json"), JSON.stringify(regraded, null, 2), "utf8");
    regradedRecords.push(regraded);
  }
  if (!regradedRecords.length) throw Error("no_records_found");
  const providers = [...new Set(regradedRecords.map(r => r.provider))];
  if (providers.length !== 1 || !nonempty(providers[0])) throw Error("mixed_or_missing_provider");
  const provider = providers[0];
  const taskSet = detectTaskSet(regradedRecords);
  const pairsAC = buildPairFile(regradedRecords, provider, "A", "C", taskSet);
  const pairsBC = buildPairFile(regradedRecords, provider, "B", "C", taskSet);
  const reportAC = compareQa(pairsAC.pairs, pairsAC.arms, { compareOutcomes: true });
  const reportBC = compareQa(pairsBC.pairs, pairsBC.arms, { compareOutcomes: true });
  const pairsACPath = join(regradeDir, "pairs-A-vs-C.regraded.json");
  const pairsBCPath = join(regradeDir, "pairs-B-vs-C.regraded.json");
  const reportACPath = join(regradeDir, "report-A-vs-C.regraded.json");
  const reportBCPath = join(regradeDir, "report-B-vs-C.regraded.json");
  writeFileSync(pairsACPath, JSON.stringify(pairsAC, null, 2), "utf8");
  writeFileSync(pairsBCPath, JSON.stringify(pairsBC, null, 2), "utf8");
  writeFileSync(reportACPath, JSON.stringify(reportAC, null, 2), "utf8");
  writeFileSync(reportBCPath, JSON.stringify(reportBC, null, 2), "utf8");
  const summary = {
    mode: "regrade",
    set: taskSet,
    provider,
    calls: regradedRecords.length,
    failedCalls: regradedRecords.filter(r => r.status === "error").length,
    environmentBlockedCalls: regradedRecords.filter(r => r.status === "environment_blocked").length,
    passedCalls: regradedRecords.filter(r => r.grade?.passed === true).length,
    pairsACPath,
    pairsBCPath,
    reportACPath,
    reportBCPath
  };
  writeFileSync(join(regradeDir, "summary.regraded.json"), JSON.stringify(summary, null, 2), "utf8");
  return summary;
}

function readExistingRecord(recordPath, cellId) {
  if (!existsSync(recordPath)) return null;
  try {
    return JSON.parse(readFileSync(recordPath, "utf8"));
  } catch {
    throw Error(`corrupt_record:${cellId}`);
  }
}

export async function runAblationCollector(opts) {
  if (opts.regradeDir !== null) {
    return regradeOutDir(opts.regradeDir);
  }
  const cliBin = opts.cliBin ?? opts.provider;
  const taskSet = opts.taskSet ?? "round1";
  const scheduled = TASK_SETS[taskSet].schedules[opts.provider].map(([taskId, condition], idx) => ({
    index: idx + 1,
    taskId,
    condition,
    cellId: cellIdFor(idx + 1, opts.provider, taskId, condition)
  }));
  const selected = opts.only
    ? scheduled.filter(cell => cell.taskId === opts.only.taskId && cell.condition === opts.only.condition)
    : scheduled;

  if (opts.dryRun) {
    return {
      mode: "dry-run",
      set: taskSet,
      provider: opts.provider,
      model: opts.model,
      effort: opts.effort,
      timeoutMs: opts.timeoutMs,
      only: opts.only ? `${opts.only.taskId}:${opts.only.condition}` : null,
      calls: selected.map(cell => ({
        ...describeDryRunCommand({
          index: cell.index,
          cellId: cell.cellId,
          provider: opts.provider,
          taskId: cell.taskId,
          conditionPayload: buildConditionPayload(cell.condition),
          model: opts.model,
          effort: opts.effort,
          cliBin
        }),
        skipped: Boolean(opts.outDir && (
          existsSync(join(opts.outDir, "cells", cell.cellId, "record.json")) ||
          existsSync(join(opts.outDir, "cells", cell.cellId, "started.json"))
        ))
      }))
    };
  }
  if (opts.execute !== true) {
    throw Error("explicit_flag_required:pass --dry-run, --execute or --regrade");
  }

  const build = nonempty(opts.build) ? opts.build : currentGitHead();
  mkdirSync(join(opts.outDir, "cells"), { recursive: true });
  let executedCalls = 0;
  let skippedCalls = 0;
  let interruptedCalls = 0;

  for (const cell of selected) {
    const { taskId, condition, cellId } = cell;
    const cellDir = join(opts.outDir, "cells", cellId);
    const recordPath = join(cellDir, "record.json");
    const startedPath = join(cellDir, "started.json");
    if (readExistingRecord(recordPath, cellId)) {
      skippedCalls++;
      continue;
    }
    if (existsSync(startedPath)) {
      const started = readExistingRecord(startedPath, cellId);
      const interrupted = buildInterruptedRecord(cell, started);
      writeFileSync(recordPath, JSON.stringify(interrupted, null, 2), "utf8");
      skippedCalls++;
      interruptedCalls++;
      continue;
    }
    mkdirSync(cellDir, { recursive: true });
    writeFileSync(
      startedPath,
      JSON.stringify({ cellId, taskId, condition, provider: opts.provider, model: opts.model, effort: opts.effort, build, startedAt: new Date().toISOString() }, null, 2),
      { encoding: "utf8", flag: "wx" }
    );
    const obsLogPath = join(cellDir, "obs.jsonl");
    const conditionPayload = buildConditionPayload(condition);
    const fixture = await prepareFixtureCell(taskId, obsLogPath);
    const geminiDir = opts.provider === "agy" ? prepareAgyReviewHome() : null;
    try {
      const prompt = buildQaTaskPrompt(taskId, fixture.workdir);
      writeFileSync(join(cellDir, "prompt.txt"), prompt, "utf8");
      writeFileSync(join(cellDir, "system.txt"), opts.provider === "claude" ? conditionPayload.delivered : "", "utf8");
      const rawResult = opts.provider === "claude"
        ? await runClaudeCell({
          cliBin,
          taskId,
          conditionPayload,
          prompt,
          model: opts.model,
          effort: opts.effort,
          cwd: fixture.workdir,
          timeoutMs: opts.timeoutMs
        })
        : await runAgyCell({
          cliBin,
          taskId,
          conditionPayload,
          prompt,
          model: opts.model,
          effort: opts.effort,
          cwd: fixture.workdir,
          geminiDir,
          timeoutMs: opts.timeoutMs
        });
      executedCalls++;
      writeFileSync(join(cellDir, "raw-stdout.jsonl"), rawResult.stdout, "utf8");
      writeFileSync(join(cellDir, "raw-stderr.txt"), rawResult.stderr, "utf8");
      const parsed = opts.provider === "claude"
        ? parseClaudeOutput(rawResult.stdout)
        : { text: rawResult.text, tokens: rawResult.tokens, isError: Boolean(rawResult.rpcError), hasResult: true, permissionDenials: [] };
      const streamAudit = auditRawStream(opts.provider, rawResult.stdout, condition, taskId, rawResult.permissionEvents ?? []);
      const allPermRecords = [
        ...(Array.isArray(rawResult.permissionEvents) ? rawResult.permissionEvents : []),
        ...(streamAudit.permissionDenials.map(d => ({ allowed: false, decision: "denied", reason: "claude_permission_denial", toolCall: d })))
      ];
      if (allPermRecords.length) {
        writeFileSync(
          join(cellDir, "permissions.jsonl"),
          allPermRecords.map(event => JSON.stringify(event)).join("\n") + "\n",
          "utf8"
        );
      }
      const independentLog = readObsLog(obsLogPath);
      const record = buildRecord({
        cellId,
        taskId,
        conditionPayload,
        provider: opts.provider,
        model: opts.model,
        effort: opts.effort,
        build,
        workdir: fixture.workdir,
        obsLogPath,
        independentLog,
        rawResult,
        parsed,
        streamAudit
      });
      writeFileSync(recordPath, JSON.stringify(record, null, 2), "utf8");
    } finally {
      await fixture.close();
      if (!opts.keepTmp) {
        rmSync(fixture.workdir, { recursive: true, force: true });
        if (geminiDir) rmSync(geminiDir, { recursive: true, force: true });
      }
    }
  }

  const records = [];
  const pendingCells = [];
  for (const cell of scheduled) {
    const existing = readExistingRecord(join(opts.outDir, "cells", cell.cellId, "record.json"), cell.cellId);
    if (existing) records.push(existing);
    else pendingCells.push(cell.cellId);
  }

  const pairsAC = buildPairFile(records, opts.provider, "A", "C", taskSet);
  const pairsBC = buildPairFile(records, opts.provider, "B", "C", taskSet);
  const reportAC = compareQa(pairsAC.pairs, pairsAC.arms, { compareOutcomes: true });
  const reportBC = compareQa(pairsBC.pairs, pairsBC.arms, { compareOutcomes: true });
  writeFileSync(join(opts.outDir, "pairs-A-vs-C.json"), JSON.stringify(pairsAC, null, 2), "utf8");
  writeFileSync(join(opts.outDir, "pairs-B-vs-C.json"), JSON.stringify(pairsBC, null, 2), "utf8");
  writeFileSync(join(opts.outDir, "report-A-vs-C.json"), JSON.stringify(reportAC, null, 2), "utf8");
  writeFileSync(join(opts.outDir, "report-B-vs-C.json"), JSON.stringify(reportBC, null, 2), "utf8");
  const summary = {
    mode: "execute",
    set: taskSet,
    provider: opts.provider,
    model: opts.model,
    effort: opts.effort,
    build,
    only: opts.only ? `${opts.only.taskId}:${opts.only.condition}` : null,
    calls: records.length,
    executedCalls,
    skippedCalls,
    interruptedCalls,
    pendingCells,
    failedCalls: records.filter(r => r.status === "error").length,
    environmentBlockedCalls: records.filter(r => r.status === "environment_blocked").length,
    pairsACPath: join(opts.outDir, "pairs-A-vs-C.json"),
    pairsBCPath: join(opts.outDir, "pairs-B-vs-C.json"),
    reportACPath: join(opts.outDir, "report-A-vs-C.json"),
    reportBCPath: join(opts.outDir, "report-B-vs-C.json")
  };
  writeFileSync(join(opts.outDir, "summary.json"), JSON.stringify(summary, null, 2), "utf8");
  return summary;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const opts = parseArgs(process.argv.slice(2));
    const result = await runAblationCollector(opts);
    console.log(JSON.stringify(result, null, 2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
