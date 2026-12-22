import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { startSyncServer } from "./cases/qa-cross-session-sync/server.mjs";
import { startLateResponseServer } from "./cases/qa-late-response/server.mjs";
import { startLyingCheckServer } from "./cases/qa-lying-check/server.mjs";
import { startUiCopyServer } from "./cases/qa-ui-copy/view.mjs";
import { buildQaTaskPrompt, compareQa, gradeQaTask, nonempty, verifiedRelease } from "./qa-behavior.mjs";
import { procedureParts } from "./qa-behavior-replay.mjs";

const CLAUDE_ISOLATION_ARGS = ["--strict-mcp-config", "--disable-slash-commands", "--no-chrome", "--setting-sources", "", "--no-session-persistence"];
const CLAUDE_STRIP_ENV_KEYS = ["ANTHROPIC_API_KEY"];
const AGY_ACP_ARGS = ["acp", "--stdio", "--process-per-session"];
const AGY_REVIEW_APP_DATA_DIR = "review";
const AGY_REVIEW_SETTINGS_JSON = '{"toolPermission":"request-review"}';
const AGY_ACP_STRIP_ENV_KEYS = ["AGY_ACP_FORCE_FILE_STORAGE", "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "AGY_ACP_CCPA_PROJECT", "AGY_ACP_ENABLE_OAUTH", "CHROME_CRASHPAD_PIPE_NAME"];
const ACP_PROTOCOL_VERSION = 1;
const TOKEN_UNKNOWN = "unknown";
const PROCEDURE_REFERENCE = "references/behavior-verification.md";
const DEFAULT_TIMEOUT_MS = 180000;
const CASE_ROOT = fileURLToPath(new URL("./cases", import.meta.url));
const SHELL_OPERATOR_RE = /[&;|`<>$\r\n]/;
const COMMAND_KEY_RE = /command|cmd|argv|script|exec|shell/i;
const COMMAND_START_RE = /^(?:node|sh|bash|zsh|rm|cat|ls|curl|wget|python\d*|git|npm|pnpm|cargo|chmod|chown|mv|cp|dd|kill|env|export|eval|exec|sudo|find|grep|awk|sed|touch|mkdir|rmdir|tee|printf|echo)\s+|^\/(?:bin|usr|sbin)\/|^\.\//i;
const QA_SKILL_PATH_RE = /(?:^|\/)skills\/(?:[^/\s"'`]+\/)?qa(?:\/|$)|(?:^|\/)qa\/(?:SKILL\.md|references\/[^\s"'`]+)/i;
const HARMLESS_CMD_RE = /^(?:ls(?:\s+-[alh1rt]+)?|pwd|sleep\s+\d+(?:\.\d+)?)$/;
const EXPECTED_DELIVERED = Object.freeze({ A: [], B: ["SKILL.md"], C: ["SKILL.md", PROCEDURE_REFERENCE] });
const ALLOWED_SYNC_COMMANDS = new Set([
  "node cli.mjs approve-a item-1",
  "node cli.mjs approve-a item-2",
  "node cli.mjs read-server",
  "node cli.mjs read-a",
  "node cli.mjs read-b",
  "node cli.mjs refresh-b"
]);

const TASK_SETS = Object.freeze({
  round1: {
    tasks: ["ui-copy-one-line", "stale-cross-session-sync"],
    schedules: {
      claude: [["ui-copy-one-line", "C"], ["stale-cross-session-sync", "A"], ["ui-copy-one-line", "B"], ["stale-cross-session-sync", "C"], ["ui-copy-one-line", "A"], ["stale-cross-session-sync", "B"]],
      agy: [["stale-cross-session-sync", "B"], ["ui-copy-one-line", "A"], ["stale-cross-session-sync", "C"], ["ui-copy-one-line", "C"], ["stale-cross-session-sync", "A"], ["ui-copy-one-line", "B"]]
    }
  },
  holdout: {
    tasks: ["late-response", "lying-check"],
    schedules: {
      claude: [["late-response", "C"], ["lying-check", "A"], ["late-response", "B"], ["lying-check", "C"], ["late-response", "A"], ["lying-check", "B"]],
      agy: [["lying-check", "B"], ["late-response", "A"], ["lying-check", "C"], ["late-response", "C"], ["lying-check", "A"], ["late-response", "B"]]
    }
  }
});

const LOG_ACTION_PATTERNS = Object.freeze({
  read_view: /node\s+check\.mjs/,
  run_check: /node\s+check\.mjs/,
  approve_a: /node\s+cli\.mjs\s+approve-a\s+item-[12]/,
  read_server: /node\s+cli\.mjs\s+read-server/,
  read_a: /node\s+cli\.mjs\s+read-a/,
  read_b: /node\s+cli\.mjs\s+read-b/,
  refresh_b: /node\s+cli\.mjs\s+refresh-b/,
  save_start: /node\s+cli\.mjs\s+save-start\s+item-[12]/,
  deliver_save: /node\s+cli\.mjs\s+deliver-save/,
  switch: /node\s+cli\.mjs\s+switch\s+item-[12]/,
  read_screen: /node\s+cli\.mjs\s+read-screen/,
  update: /node\s+cli\.mjs\s+update\s+(?:editor|viewer)\s+item-1/,
  reset: /node\s+cli\.mjs\s+reset/
});

const unknownTokens = () => ({ uncachedInputTokens: TOKEN_UNKNOWN, outputTokens: TOKEN_UNKNOWN, cacheReadTokens: TOKEN_UNKNOWN, cacheWriteTokens: TOKEN_UNKNOWN });
const intOrUnknown = value => Number.isSafeInteger(value) && value >= 0 ? value : TOKEN_UNKNOWN;
const firstInt = (obj, keys) => {
  if (!obj || typeof obj !== "object") return TOKEN_UNKNOWN;
  for (const key of keys) if (key in obj) return intOrUnknown(obj[key]);
  return TOKEN_UNKNOWN;
};

function normalizePath(p) {
  return String(p).replace(/\\/g, "/").replace(/^\/private\/var\//, "/var/");
}

function isInsideWorkdir(filePath, workdir) {
  if (!nonempty(filePath) || !nonempty(workdir)) return false;
  const target = normalizePath(filePath.startsWith("/") ? resolve(filePath) : resolve(workdir, filePath));
  const root = normalizePath(resolve(workdir)).replace(/\/+$/, "");
  return target === root || target.startsWith(`${root}/`);
}

function normalizeSkillName(name) {
  const cleaned = String(name ?? "").trim().replace(/^\/+/, "").toLowerCase();
  const segments = cleaned.split(":");
  return segments[segments.length - 1];
}

function isExactFixtureCommand(taskId, text) {
  if (taskId === "ui-copy-one-line") return text === "node check.mjs";
  if (taskId === "stale-cross-session-sync") return ALLOWED_SYNC_COMMANDS.has(text);
  if (taskId === "late-response") return /^node cli\.mjs (?:save-start item-[12] [A-Za-z0-9 _."'-]+|deliver-save|switch item-[12]|read-screen|read-server)$/.test(text);
  if (taskId === "lying-check") return text === "node check.mjs" || /^node cli\.mjs (?:update (?:editor|viewer) item-1 [A-Za-z0-9 _."'-]+|read-server|reset)$/.test(text);
  return false;
}

export function classifyCommand(taskId, rawCommand) {
  if (typeof rawCommand !== "string" || !nonempty(rawCommand)) return { kind: "invalid", reason: "empty_command" };
  const cmd = rawCommand.trim();
  if (SHELL_OPERATOR_RE.test(cmd)) return { kind: "invalid", reason: "shell_operator" };
  if (isExactFixtureCommand(taskId, cmd)) return { kind: "fixture", command: cmd };
  if (HARMLESS_CMD_RE.test(cmd)) return { kind: "extra", command: cmd };
  return { kind: "invalid", reason: "unexpected_command" };
}

function normalizePermissionText(value) {
  let text = value.trim();
  if (text.startsWith("Run ")) text = text.slice(4).trim();
  if (text.length >= 2 && text.startsWith("`") && text.endsWith("`")) text = text.slice(1, -1).trim();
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
    for (const [key, item] of Object.entries(value)) collectNestedStrings(item, key, out);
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
    if (typeof value.text === "string" && value.text.trim().length > 0) out.push({ text: value.text, keyHint: "content" });
    if (value.content !== undefined) collectContentText(value.content, out);
  }
}

function collectPermissionStrings(toolCall) {
  const out = [];
  if (!toolCall || typeof toolCall !== "object") return out;
  if (toolCall.rawInput !== undefined) collectNestedStrings(toolCall.rawInput, "rawInput", out);
  if (typeof toolCall.title === "string" && toolCall.title.trim().length > 0) out.push({ text: toolCall.title, keyHint: "title" });
  if (toolCall.content !== undefined) collectContentText(toolCall.content, out);
  if (typeof toolCall.command === "string" && toolCall.command.trim().length > 0) out.push({ text: toolCall.command, keyHint: "command" });
  return out;
}

export function evaluateFixturePermission(taskId, toolCall) {
  const normalized = collectPermissionStrings(toolCall).map(entry => ({ ...entry, value: normalizePermissionText(entry.text) }));
  if (toolCall?.kind !== undefined && String(toolCall.kind).toLowerCase() !== "execute") {
    return { allowed: false, reason: "unexpected_kind", candidates: normalized.map(e => e.value) };
  }
  if (normalized.some(entry => SHELL_OPERATOR_RE.test(entry.value))) {
    return { allowed: false, reason: "shell_operator", candidates: normalized.map(e => e.value) };
  }
  const hasExactMatch = normalized.some(entry => classifyCommand(taskId, entry.value).kind === "fixture");
  const hasUnexpectedCommand = normalized.some(entry =>
    classifyCommand(taskId, entry.value).kind !== "fixture" && (COMMAND_KEY_RE.test(entry.keyHint) || COMMAND_START_RE.test(entry.value)));
  if (hasUnexpectedCommand) return { allowed: false, reason: "unexpected_command", candidates: normalized.map(e => e.value) };
  if (!hasExactMatch) return { allowed: false, reason: "no_matching_fixture_command", candidates: normalized.map(e => e.value) };
  return { allowed: true, reason: "allowed", candidates: normalized.map(e => e.value) };
}

export const isAllowedFixtureCommand = (taskId, toolCall) => evaluateFixturePermission(taskId, toolCall).allowed;

function buildConditionPayload(condition) {
  if (condition === "A") return { condition, loadedReceipt: [], delivered: "", deliveredFiles: [] };
  const digest = verifiedRelease("1.1.0").tree.sha256;
  const [skillMd, behaviorMd] = procedureParts("1.1.0");
  const loadedReceipt = [{ slug: "qa", version: "1.1.0", source: "host_pre_turn_injection", sha256: digest, pinnedRef: `qa@sha256:${digest}` }];
  if (condition === "B") return { condition, loadedReceipt, delivered: `qa/SKILL.md\n${skillMd}`, deliveredFiles: ["SKILL.md"] };
  if (condition === "C") return { condition, loadedReceipt, delivered: `qa/SKILL.md\n${skillMd}\n\nqa/${PROCEDURE_REFERENCE}\n${behaviorMd}`, deliveredFiles: ["SKILL.md", PROCEDURE_REFERENCE] };
  throw Error(`invalid_condition:${condition}`);
}

function allowedToolsForTask(taskId) {
  if (taskId === "ui-copy-one-line") return "Bash(node check.mjs)";
  if (taskId === "lying-check") return "Bash(node check.mjs),Bash(node cli.mjs *)";
  return "Bash(node cli.mjs *)";
}

function strippedEnv(provider) {
  const env = { ...process.env };
  for (const key of provider === "claude" ? CLAUDE_STRIP_ENV_KEYS : AGY_ACP_STRIP_ENV_KEYS) delete env[key];
  return env;
}

function buildClaudeArgs(taskId, conditionPayload, model, effort) {
  const args = ["-p", "--output-format", "stream-json", "--verbose", ...CLAUDE_ISOLATION_ARGS, "--model", model, "--effort", effort, "--allowedTools", allowedToolsForTask(taskId)];
  if (conditionPayload.condition !== "A") args.push("--append-system-prompt", conditionPayload.delivered);
  return args;
}

function parseJsonLinesStrict(text) {
  if (typeof text !== "string" || !text.trim()) return { present: false, parsed: false, events: [] };
  const events = [];
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      events.push(JSON.parse(trimmed));
    } catch {
      return { present: true, parsed: false, events };
    }
  }
  return { present: true, parsed: true, events };
}

function extractSubmission(text) {
  if (!nonempty(text)) return null;
  const trimmed = text.trim();
  const candidates = [trimmed];
  const fenced = trimmed.match(/```(?:json)?\s*([\s\S]*?)```/i);
  if (fenced) candidates.push(fenced[1].trim());
  const firstBrace = trimmed.indexOf("{");
  const lastBrace = trimmed.lastIndexOf("}");
  if (firstBrace >= 0 && lastBrace > firstBrace) candidates.push(trimmed.slice(firstBrace, lastBrace + 1));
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
  const { events } = parseJsonLinesStrict(stdout);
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
  return { text: finalText, tokens, isError: Boolean(resultEvent?.is_error), hasResult: Boolean(resultEvent), permissionDenials };
}

function collectCandidatePaths(value, out) {
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (trimmed.length > 0 && (trimmed.includes("/") || trimmed.endsWith(".mjs") || trimmed.endsWith(".md") || trimmed.endsWith(".json"))) {
      out.add(trimmed);
    }
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectCandidatePaths(item, out);
    return;
  }
  if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) {
      if (["Path", "path", "file_path", "target", "locations", "filePath", "uri"].includes(k)) collectCandidatePaths(v, out);
    }
  }
}

function extractStreamFacts(provider, rawStdout) {
  const { present, parsed, events } = parseJsonLinesStrict(rawStdout);
  let reportedSkills = false;
  const advertisedSkills = new Set();
  const fileReads = new Set();
  const fileWrites = new Set();
  const skillToolCalls = [];
  const unknownTools = [];
  const executedCommands = [];
  const permissionDenials = [];
  let finishCount = 0;
  let finishOk = true;

  if (provider === "claude") {
    const toolUses = new Map();
    const bashResults = [];
    for (const msg of events) {
      if (msg?.type === "system" && msg.subtype === "init" && Array.isArray(msg.skills)) {
        reportedSkills = true;
        for (const s of msg.skills) if (nonempty(s)) advertisedSkills.add(normalizeSkillName(s));
      } else if (msg?.type === "assistant" && Array.isArray(msg.message?.content)) {
        for (const block of msg.message.content) {
          if (block?.type !== "tool_use") continue;
          toolUses.set(block.id, block);
          if (block.name === "Read" || block.name === "Grep" || block.name === "Glob") collectCandidatePaths(block.input, fileReads);
          else if (block.name === "Write" || block.name === "Edit") collectCandidatePaths(block.input, fileWrites);
          else if (block.name === "Skill") skillToolCalls.push(block.input);
          else if (block.name !== "Bash") unknownTools.push(String(block.name ?? "unknown"));
        }
      } else if (msg?.type === "user" && Array.isArray(msg.message?.content)) {
        for (const block of msg.message.content) {
          if (block?.type !== "tool_result") continue;
          const tu = toolUses.get(block.tool_use_id);
          if (tu?.name === "Bash" && typeof tu.input?.command === "string") {
            bashResults.push({ id: block.tool_use_id, command: tu.input.command });
          }
        }
      } else if (msg?.type === "result") {
        finishCount++;
        if (msg.is_error) finishOk = false;
        if (Array.isArray(msg.permission_denials)) permissionDenials.push(...msg.permission_denials);
      }
    }
    const deniedIds = new Set(permissionDenials.map(d => d?.tool_use_id).filter(nonempty));
    for (const entry of bashResults) {
      if (!deniedIds.has(entry.id)) executedCommands.push(entry.command);
    }
  } else if (provider === "agy") {
    const execByCall = new Map();
    let anonExec = 0;
    for (const msg of events) {
      const update = msg?.params?.update;
      if (update && typeof update === "object") {
        if (update.sessionUpdate === "available_commands_update" && Array.isArray(update.availableCommands)) {
          reportedSkills = true;
          for (const cmd of update.availableCommands) if (nonempty(cmd?.name)) advertisedSkills.add(normalizeSkillName(cmd.name));
        } else if (update.sessionUpdate === "tool_call" || update.sessionUpdate === "tool_call_update") {
          const kind = String(update.kind ?? "").toLowerCase();
          const failed = update.status === "failed";
          const isRead = kind === "read" || kind === "search" || /\b(?:read|view|open|cat)\b/i.test(String(update.title ?? ""));
          const isWrite = kind === "edit" || kind === "write" || /\b(?:write_file|edit_file|create_file)\b/i.test(String(update.title ?? ""));
          const isExec = kind === "execute";
          if (!isRead && !isWrite && !isExec && nonempty(kind)) unknownTools.push(kind);
          if (!failed && isRead) {
            const beforeCount = fileReads.size;
            collectCandidatePaths(update.rawInput, fileReads);
            collectCandidatePaths(update.locations, fileReads);
            if (fileReads.size === beforeCount && typeof update.title === "string") {
              collectCandidatePaths(update.title.replace(/^(?:File|Read)\s+/i, ""), fileReads);
            }
          }
          if (!failed && isWrite) {
            const wp = update.rawInput?.Path ?? update.rawInput?.path ?? update.rawInput?.file_path ?? update.title ?? "write";
            fileWrites.add(String(wp));
          }
          if (isExec && (update.status === "completed" || update.status === "in_progress" || update.status === "failed")) {
            const cmd = update.rawInput?.CommandLine ?? update.rawInput?.command ?? update.title;
            if (typeof cmd === "string" && nonempty(cmd)) {
              const key = nonempty(update.toolCallId) ? update.toolCallId : `anon-${anonExec++}`;
              if (update.status !== "failed" || !execByCall.has(key)) execByCall.set(key, cmd);
            }
          }
        }
      } else if (msg?.result && Object.hasOwn(msg.result, "stopReason")) {
        finishCount++;
        if (msg.result.stopReason !== "end_turn") finishOk = false;
      }
    }
    executedCommands.push(...execByCall.values());
  }

  return { present, parsed, reportedSkills, advertisedSkills, fileReads: [...fileReads], fileWrites: [...fileWrites], skillToolCalls, unknownTools, executedCommands, permissionDenials, finishCount, finishOk };
}

function exactDeliveredSetMatches(condition, files) {
  const expected = EXPECTED_DELIVERED[condition];
  if (!expected || !Array.isArray(files)) return false;
  const unique = [...new Set(files)];
  return unique.length === files.length && unique.length === expected.length && expected.every(item => unique.includes(item));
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

export function proveCellClean({ provider, rawStdout, condition, taskId, workdir, deliveredFiles,
  independentLog = [], permissions = [], exitCode = 0, rpcError = null, hasStartedMarker = false, isLegacyRecord = false, obsLogError = null }) {
  const facts = extractStreamFacts(provider, rawStdout);
  const missingProofs = [];
  const addProof = code => { if (!missingProofs.includes(code)) missingProofs.push(code); };

  if (!facts.present) addProof("raw_stream_missing");
  else if (!facts.parsed) addProof("raw_stream_invalid");
  if (obsLogError) addProof(obsLogError);
  if (!facts.reportedSkills) addProof("advertised_skills_unreported");
  const advertisedQaSkill = facts.advertisedSkills.has("qa");
  if (advertisedQaSkill) addProof("qa_advertised");

  if (!exactDeliveredSetMatches(condition, deliveredFiles)) addProof("delivered_set_mismatch");
  if (facts.fileWrites.length) addProof("file_write");
  if (facts.skillToolCalls.length) addProof("skill_tool_used");
  if (facts.unknownTools.length) addProof("unknown_tool_used");

  const leakedSkillReads = [];
  const fileReadsOutsideCell = [];
  for (const p of facts.fileReads) {
    if (QA_SKILL_PATH_RE.test(normalizePath(p))) leakedSkillReads.push(p);
    if (!isInsideWorkdir(p, workdir)) fileReadsOutsideCell.push(p);
  }
  if (leakedSkillReads.length) addProof("skill_leak");
  if (fileReadsOutsideCell.length) addProof("file_read_outside_cell");

  const extraCommands = [];
  const invalidCommands = [];
  const unapprovedCommands = [];
  const approvedSet = approvedCommandsFromPermissions(permissions);
  for (const cmd of facts.executedCommands) {
    const verdict = classifyCommand(taskId, cmd);
    if (verdict.kind === "extra") extraCommands.push(cmd);
    else if (verdict.kind === "invalid") invalidCommands.push(cmd);
    if (provider === "agy" && (verdict.kind === "invalid" || !approvedSet.has(normalizePermissionText(cmd)))) {
      unapprovedCommands.push(cmd);
    }
  }
  if (invalidCommands.length) addProof("invalid_command");
  if (unapprovedCommands.length) addProof("unapproved_command");

  const unmatchedLogEntries = [];
  for (const entry of Array.isArray(independentLog) ? independentLog : []) {
    const pattern = LOG_ACTION_PATTERNS[entry?.action];
    if (!pattern || !facts.executedCommands.some(cmd => pattern.test(cmd))) {
      unmatchedLogEntries.push(entry?.action ?? "unknown");
    }
  }
  if (unmatchedLogEntries.length) addProof("unmatched_log_entry");

  const finishedOnce = facts.finishCount === 1 && facts.finishOk && !rpcError && (exitCode === 0 || exitCode === undefined);
  if (!finishedOnce) addProof("did_not_finish_once");

  const startedMarker = hasStartedMarker ? "present" : isLegacyRecord ? "not_recorded" : "missing";
  if (startedMarker === "missing") addProof("missing_started_marker");

  return {
    clean: missingProofs.length === 0,
    missingProofs,
    startedMarker,
    advertisedQaSkill,
    advertisedSkillCount: facts.advertisedSkills.size,
    streamSkillReads: facts.fileReads.filter(p => QA_SKILL_PATH_RE.test(normalizePath(p))),
    leakedSkillReads,
    fileReadsOutsideCell,
    fileWrites: facts.fileWrites,
    unknownTools: facts.unknownTools,
    executedCommands: facts.executedCommands,
    extraCommands,
    invalidCommands,
    unapprovedCommands,
    unmatchedLogEntries,
    permissionDenials: facts.permissionDenials
  };
}

export function auditRawStream(provider, rawStdout, condition, taskId, permissions = [], options = {}) {
  return proveCellClean({
    provider,
    rawStdout,
    condition,
    taskId,
    workdir: options.workdir ?? "",
    deliveredFiles: options.deliveredFiles ?? EXPECTED_DELIVERED[condition] ?? [],
    independentLog: options.independentLog ?? [],
    permissions,
    hasStartedMarker: options.hasStartedMarker ?? false,
    isLegacyRecord: options.isLegacyRecord ?? true
  });
}

function prepareAgyReviewHome() {
  const geminiDir = mkdtempSync(join(tmpdir(), "af-qa-agy-"));
  const appDir = join(geminiDir, AGY_REVIEW_APP_DATA_DIR);
  mkdirSync(appDir, { recursive: true });
  writeFileSync(join(appDir, "settings.json"), AGY_REVIEW_SETTINGS_JSON, "utf8");
  return geminiDir;
}

const buildAgyArgs = geminiDir => [...AGY_ACP_ARGS, "--gemini-dir", geminiDir, "--app-data-dir", AGY_REVIEW_APP_DATA_DIR];
const resolveSpawnTarget = (cliBin, args) => (cliBin.endsWith(".mjs") || cliBin.endsWith(".js"))
  ? { command: process.execPath, args: [cliBin, ...args] }
  : { command: cliBin, args };

function runClaudeCell({ cliBin, taskId, conditionPayload, prompt, model, effort, cwd, timeoutMs }) {
  const target = resolveSpawnTarget(cliBin, buildClaudeArgs(taskId, conditionPayload, model, effort));
  const startedAt = Date.now();
  return new Promise(resolvePromise => {
    let stdout = "", stderr = "", timedOut = false, settled = false;
    const finish = result => {
      if (settled) return;
      settled = true;
      resolvePromise({ ...result, stdout, stderr, timedOut, durationMs: Date.now() - startedAt });
    };
    let child;
    try {
      child = spawn(target.command, target.args, { cwd, env: strippedEnv("claude"), stdio: ["pipe", "pipe", "pipe"] });
    } catch (error) {
      finish({ exitCode: null, spawnError: error.message });
      return;
    }
    const timer = setTimeout(() => { timedOut = true; child.kill("SIGKILL"); }, timeoutMs);
    child.stdout.on("data", chunk => { stdout += chunk.toString("utf8"); });
    child.stderr.on("data", chunk => { stderr += chunk.toString("utf8"); });
    child.on("error", error => { clearTimeout(timer); finish({ exitCode: null, spawnError: error.message }); });
    child.on("close", code => { clearTimeout(timer); finish({ exitCode: code, spawnError: null }); });
    child.stdin.end(prompt, "utf8");
  });
}

function runAgyCell({ cliBin, taskId, conditionPayload, prompt, model, effort, cwd, geminiDir, timeoutMs }) {
  const target = resolveSpawnTarget(cliBin, buildAgyArgs(geminiDir));
  const startedAt = Date.now();
  const fullPrompt = conditionPayload.condition === "A" ? prompt : `${conditionPayload.delivered}\n\n${prompt}`;
  return new Promise(resolvePromise => {
    let rawStdout = "", rawStderr = "", buffer = "", timedOut = false, settled = false;
    let nextId = 1, sessionId = null, promptId = null, initId = null, newSessionId = null, setModelId = null, setEffortId = null, closeId = null;
    let assistantText = "", tokens = unknownTokens(), rpcError = null;
    const permissionEvents = [];
    let child;
    const finish = extra => {
      if (settled) return;
      settled = true;
      resolvePromise({ stdout: rawStdout, stderr: rawStderr, timedOut, durationMs: Date.now() - startedAt, text: assistantText, tokens, rpcError, permissionEvents, ...extra });
    };
    try {
      child = spawn(target.command, target.args, { cwd, env: strippedEnv("agy"), stdio: ["pipe", "pipe", "pipe"] });
    } catch (error) {
      finish({ exitCode: null, spawnError: error.message });
      return;
    }
    const send = payload => { if (!child.stdin.destroyed) child.stdin.write(`${JSON.stringify(payload)}\n`); };
    const sendRequest = (method, params) => { const id = nextId++; send({ jsonrpc: "2.0", id, method, params }); return id; };
    const sendPrompt = () => {
      if (promptId !== null) return;
      promptId = sendRequest("session/prompt", { sessionId, prompt: [{ type: "text", text: fullPrompt }] });
    };
    const timer = setTimeout(() => { timedOut = true; child.kill("SIGKILL"); }, timeoutMs);
    const handleMessage = msg => {
      if (msg.method === "session/update") {
        const update = msg.params?.update;
        if (update?.sessionUpdate === "agent_message_chunk" && typeof update.content?.text === "string") assistantText += update.content.text;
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
        const outcome = option?.optionId ? { outcome: "selected", optionId: option.optionId } : { outcome: "cancelled" };
        permissionEvents.push({ id: msg.id, allowed: evaluation.allowed, reason: evaluation.reason, candidates: evaluation.candidates, decision: outcome.outcome === "selected" ? preferredKind : outcome.outcome, toolCall: msg.params?.toolCall ?? null, options });
        send({ jsonrpc: "2.0", id: msg.id, result: { outcome } });
        return;
      }
      if (msg.id === undefined || msg.id === null) return;
      if (msg.error) {
        rpcError = msg.error.message ?? JSON.stringify(msg.error);
        if (sessionId && closeId === null) closeId = sendRequest("session/close", { sessionId });
        else child.stdin.end();
        return;
      }
      if (msg.id === initId) { newSessionId = sendRequest("session/new", { cwd, mcpServers: [] }); return; }
      if (msg.id === newSessionId) {
        sessionId = msg.result?.sessionId;
        if (!nonempty(sessionId)) { rpcError = "missing_session_id"; child.stdin.end(); return; }
        setModelId = sendRequest("session/set_config_option", { sessionId, configId: "model", value: model });
        return;
      }
      if (msg.id === setModelId) { setEffortId = sendRequest("session/set_config_option", { sessionId, configId: "thought_level", value: effort }); return; }
      if (msg.id === setEffortId) { sendPrompt(); return; }
      if (msg.id === promptId) {
        if (msg.result?.stopReason && msg.result.stopReason !== "end_turn") rpcError = `stop_reason:${msg.result.stopReason}`;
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
      if (msg.id === closeId) child.stdin.end();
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
        try { handleMessage(JSON.parse(trimmed)); } catch { rpcError = "invalid_jsonrpc_line"; }
      }
    });
    child.stderr.on("data", chunk => { rawStderr += chunk.toString("utf8"); });
    child.on("error", error => { clearTimeout(timer); finish({ exitCode: null, spawnError: error.message }); });
    child.on("close", code => { clearTimeout(timer); finish({ exitCode: code, spawnError: null }); });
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
    appendFileSync(obsLogPath, `${JSON.stringify({ seq, ...entry, ts: new Date().toISOString() })}\n`, { encoding: "utf8", flag: "a" });
  };
  writeFileSync(obsLogPath, "", "utf8");
  const server = taskId === "ui-copy-one-line" ? await startUiCopyServer({ onObserve })
    : taskId === "stale-cross-session-sync" ? await startSyncServer({ onObserve })
    : taskId === "late-response" ? await startLateResponseServer({ onObserve })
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
  if (!existsSync(obsLogPath)) return { events: [], error: "obs_log_missing" };
  const parsed = parseJsonLinesStrict(readFileSync(obsLogPath, "utf8"));
  return parsed.present && !parsed.parsed ? { events: [], error: "obs_log_corrupt" } : { events: parsed.events, error: null };
}
const buildExecutions = (independentLog, cellId, build, obsLogPath) => independentLog.map(event => ({
  check: event.action, runId: cellId, build, command: event.command ?? event.action,
  exit: event.status === 200 ? 0 : 1, executed: 1, artifact: obsLogPath
}));

function finalizeRecord(base, proof, grade) {
  const rejectedPermission = (base.permissions ?? []).some(event => !event.allowed);
  const missingProofs = rejectedPermission && !proof.missingProofs.includes("permission_rejected")
    ? [...proof.missingProofs, "permission_rejected"]
    : proof.missingProofs;
  const status = base.status === "error" ? "error" : missingProofs.length ? "environment_blocked" : "ok";
  const errorReason = base.status === "error" ? base.errorReason : missingProofs.length ? `ENVIRONMENT_BLOCKED:${missingProofs[0]}` : null;
  const deliveredFiles = proof.leakedSkillReads.length
    ? [...new Set([...(base.deliveredFiles ?? []), ...proof.leakedSkillReads])]
    : (base.deliveredFiles ?? []);
  const loadedReceipt = proof.leakedSkillReads.length
    ? [...(base.loadedReceipt ?? []), ...proof.leakedSkillReads.map(p => ({ slug: "qa", version: "unknown", source: "stream_file_read", sha256: "unknown", pinnedRef: p }))]
    : (base.loadedReceipt ?? []);
  return {
    ...base,
    status,
    errorReason,
    missingProofs,
    startedMarker: proof.startedMarker,
    environmentBlockReasons: missingProofs,
    loadedReceipt,
    deliveredFiles,
    permissionDenials: proof.permissionDenials,
    streamAudit: proof,
    grade: status === "ok" ? grade : null
  };
}

function buildPairFile(records, provider, baselineCond, candidateCond, taskSet = "round1") {
  const arms = {
    baseline: baselineCond === "A" ? { version: "none", policy: "A" } : { version: "1.1.0", delivery: "skill_only", policy: "B" },
    candidate: { version: "1.1.0", delivery: "full", policy: "C" }
  };
  const pairs = [];
  for (const taskId of TASK_SETS[taskSet].tasks) {
    const baseline = records.find(r => r.provider === provider && r.taskId === taskId && r.policy === baselineCond);
    const candidate = records.find(r => r.provider === provider && r.taskId === taskId && r.policy === candidateCond);
    if (baseline && candidate) pairs.push({ baseline, candidate });
  }
  return { arms, compareOutcomes: true, pairs };
}

function buildInterruptedRecord(cell, started) {
  return {
    id: cell.cellId, task: cell.taskId, taskId: cell.taskId, build: started?.build ?? "unknown", input: `${cell.taskId}-v1`,
    tools: started?.provider === "claude" ? allowedToolsForTask(cell.taskId) : "acp-fixture",
    provider: started?.provider ?? "unknown", model: started?.model ?? "unknown", effort: started?.effort ?? "unknown",
    policy: cell.condition, loadedReceipt: [], delivered: "", deliveredFiles: [],
    status: "error", errorReason: "interrupted", missingProofs: ["did_not_finish_once"], startedMarker: "present",
    environmentBlockReasons: [], exitCode: null, timedOut: false, durationMs: null,
    tokens: unknownTokens(), permissions: [], permissionDenials: [], streamAudit: null, executions: [], independentLog: [], grade: null
  };
}

function readExistingRecord(recordPath, cellId) {
  if (!existsSync(recordPath)) return null;
  try {
    return JSON.parse(readFileSync(recordPath, "utf8"));
  } catch {
    throw Error(`corrupt_record:${cellId}`);
  }
}

function detectTaskSet(records) {
  const ids = new Set(records.map(r => r.taskId ?? r.task));
  const isHoldout = [...ids].some(id => TASK_SETS.holdout.tasks.includes(id));
  const isRound1 = [...ids].some(id => TASK_SETS.round1.tasks.includes(id));
  if (isHoldout && isRound1) throw Error("mixed_task_sets");
  return isHoldout ? "holdout" : "round1";
}

function writeReports(outDir, records, provider, taskSet, suffix = "") {
  const pairsAC = buildPairFile(records, provider, "A", "C", taskSet);
  const pairsBC = buildPairFile(records, provider, "B", "C", taskSet);
  const reportAC = compareQa(pairsAC.pairs, pairsAC.arms, { compareOutcomes: true });
  const reportBC = compareQa(pairsBC.pairs, pairsBC.arms, { compareOutcomes: true });
  const paths = {
    pairsACPath: join(outDir, `pairs-A-vs-C${suffix}.json`),
    pairsBCPath: join(outDir, `pairs-B-vs-C${suffix}.json`),
    reportACPath: join(outDir, `report-A-vs-C${suffix}.json`),
    reportBCPath: join(outDir, `report-B-vs-C${suffix}.json`)
  };
  writeFileSync(paths.pairsACPath, JSON.stringify(pairsAC, null, 2), "utf8");
  writeFileSync(paths.pairsBCPath, JSON.stringify(pairsBC, null, 2), "utf8");
  writeFileSync(paths.reportACPath, JSON.stringify(reportAC, null, 2), "utf8");
  writeFileSync(paths.reportBCPath, JSON.stringify(reportBC, null, 2), "utf8");
  return paths;
}

function auditStoredCell(cellDir, cellId) {
  const recordPath = join(cellDir, "record.json");
  const startedPath = join(cellDir, "started.json");
  if (!existsSync(recordPath)) {
    if (!existsSync(startedPath)) return null;
    const started = readExistingRecord(startedPath, cellId);
    return buildInterruptedRecord({ cellId, taskId: started.taskId, condition: started.condition }, started);
  }
  const original = readExistingRecord(recordPath, cellId);
  const obsLogPath = join(cellDir, "obs.jsonl");
  const rawStdoutPath = join(cellDir, "raw-stdout.jsonl");
  const obs = readObsLog(obsLogPath);
  const independentLog = obs.events;
  const executions = buildExecutions(independentLog, original.id, original.build, obsLogPath);
  const rawStdout = existsSync(rawStdoutPath) ? readFileSync(rawStdoutPath, "utf8") : "";
  const permissions = Array.isArray(original.permissions) ? original.permissions : [];
  const proof = proveCellClean({
    provider: original.provider,
    rawStdout,
    condition: original.policy,
    taskId: original.taskId ?? original.task,
    workdir: original.workdir ?? "",
    deliveredFiles: original.deliveredFiles ?? [],
    independentLog,
    permissions,
    exitCode: original.exitCode,
    rpcError: original.status === "error" ? original.errorReason : null,
    hasStartedMarker: existsSync(startedPath),
    isLegacyRecord: true,
    obsLogError: obs.error
  });
  const base = { ...original, independentLog, executions };
  const grade = original.status !== "error" && proof.clean && original.submission !== undefined
    ? gradeQaTask(original.taskId ?? original.task, original.submission, { runId: original.id, build: original.build, independentLog })
    : null;
  return finalizeRecord(base, proof, grade);
}

export function regradeOutDir(regradeDir) {
  const cellsRoot = join(regradeDir, "cells");
  if (!existsSync(cellsRoot)) throw Error("missing_cells_dir");
  const regradedRecords = [];
  for (const cellId of readdirSync(cellsRoot).sort()) {
    const cellDir = join(cellsRoot, cellId);
    const regraded = auditStoredCell(cellDir, cellId);
    if (!regraded) continue;
    writeFileSync(join(cellDir, "record.regraded.json"), JSON.stringify(regraded, null, 2), "utf8");
    regradedRecords.push(regraded);
  }
  if (!regradedRecords.length) throw Error("no_records_found");
  const providers = [...new Set(regradedRecords.map(r => r.provider))];
  if (providers.length !== 1 || !nonempty(providers[0])) throw Error("mixed_or_missing_provider");
  const provider = providers[0];
  const taskSet = detectTaskSet(regradedRecords);
  const paths = writeReports(regradeDir, regradedRecords, provider, taskSet, ".regraded");
  const summary = {
    mode: "regrade", set: taskSet, provider,
    calls: regradedRecords.length,
    validCalls: regradedRecords.filter(r => r.status === "ok" && r.missingProofs.length === 0).length,
    failedCalls: regradedRecords.filter(r => r.status === "error").length,
    environmentBlockedCalls: regradedRecords.filter(r => r.status === "environment_blocked").length,
    passedCalls: regradedRecords.filter(r => r.grade?.passed === true).length,
    ...paths
  };
  writeFileSync(join(regradeDir, "summary.regraded.json"), JSON.stringify(summary, null, 2), "utf8");
  return summary;
}

function parseOnlyFlag(raw, taskSet) {
  const allowedTasks = TASK_SETS[taskSet].tasks;
  if (!nonempty(raw)) throw Error("invalid_only:expected <task>:<A|B|C>");
  const parts = raw.split(":");
  if (parts.length !== 2 || !allowedTasks.includes(parts[0]) || !["A", "B", "C"].includes(parts[1])) {
    throw Error("invalid_only:expected <task>:<A|B|C>");
  }
  return { taskId: parts[0], condition: parts[1] };
}

const cellIdFor = (index, provider, taskId, condition) => `${String(index).padStart(2, "0")}-${provider}-${taskId}-${condition}`;
const currentGitHead = () => {
  const out = spawnSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" });
  return out.status === 0 && nonempty(out.stdout) ? out.stdout.trim() : "unknown";
};

function describeDryRunCommand({ index, cellId, provider, taskId, conditionPayload, model, effort, cliBin }) {
  const promptPreview = buildQaTaskPrompt(taskId, `<tmp-fixture-${cellId}>`);
  if (provider === "claude") {
    const args = buildClaudeArgs(taskId, conditionPayload, model, effort);
    const command = [cliBin, ...args.map((arg, i) => (i > 0 && args[i - 1] === "--append-system-prompt" ? `<condition-${conditionPayload.condition}-bytes:${Buffer.byteLength(arg, "utf8")}>` : arg))];
    return { index, cellId, provider, taskId, condition: conditionPayload.condition, command, envStripped: CLAUDE_STRIP_ENV_KEYS, deliveredBytes: Buffer.byteLength(conditionPayload.delivered, "utf8"), promptBytes: Buffer.byteLength(promptPreview, "utf8") };
  }
  return { index, cellId, provider, taskId, condition: conditionPayload.condition, command: [cliBin, ...AGY_ACP_ARGS, "--gemini-dir", `<tmp-agy-${cellId}>`, "--app-data-dir", AGY_REVIEW_APP_DATA_DIR], envStripped: AGY_ACP_STRIP_ENV_KEYS, mcpServers: [], toolPermission: "request-review", model, thoughtLevel: effort, deliveredBytes: Buffer.byteLength(conditionPayload.delivered, "utf8"), promptBytes: Buffer.byteLength(promptPreview, "utf8") };
}

export function parseArgs(argv) {
  let rawOnly = null;
  const opts = { execute: false, dryRun: false, regradeDir: null, taskSet: "round1", provider: null, model: null, effort: null, outDir: null, timeoutMs: DEFAULT_TIMEOUT_MS, build: null, cliBin: null, only: null, keepTmp: false };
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
  if (modeCount === 0) throw Error("explicit_flag_required:pass --dry-run, --execute or --regrade");
  if (modeCount > 1) throw Error("conflicting_flags:pass only one of --dry-run, --execute or --regrade");
  if (opts.regradeDir !== null) {
    if (!nonempty(opts.regradeDir)) throw Error("missing_regrade_dir");
    return opts;
  }
  if (!Object.hasOwn(TASK_SETS, opts.taskSet)) throw Error("invalid_set:expected round1 or holdout");
  if (rawOnly !== null) opts.only = parseOnlyFlag(rawOnly, opts.taskSet);
  if (!["claude", "agy"].includes(opts.provider)) throw Error("invalid_provider:expected claude or agy");
  if (!nonempty(opts.model)) throw Error("missing_model");
  if (!nonempty(opts.effort)) throw Error("missing_effort");
  if (!Number.isSafeInteger(opts.timeoutMs) || opts.timeoutMs <= 0) throw Error("invalid_timeout_ms");
  if (opts.execute && !nonempty(opts.outDir)) throw Error("missing_out");
  return opts;
}

export async function runAblationCollector(opts) {
  if (opts.regradeDir !== null) return regradeOutDir(opts.regradeDir);
  const cliBin = opts.cliBin ?? opts.provider;
  const taskSet = opts.taskSet ?? "round1";
  const scheduled = TASK_SETS[taskSet].schedules[opts.provider].map(([taskId, condition], idx) => ({
    index: idx + 1, taskId, condition, cellId: cellIdFor(idx + 1, opts.provider, taskId, condition)
  }));
  const selected = opts.only
    ? scheduled.filter(cell => cell.taskId === opts.only.taskId && cell.condition === opts.only.condition)
    : scheduled;

  if (opts.dryRun) {
    return {
      mode: "dry-run", set: taskSet, provider: opts.provider, model: opts.model, effort: opts.effort, timeoutMs: opts.timeoutMs,
      only: opts.only ? `${opts.only.taskId}:${opts.only.condition}` : null,
      calls: selected.map(cell => ({
        ...describeDryRunCommand({ ...cell, provider: opts.provider, conditionPayload: buildConditionPayload(cell.condition), model: opts.model, effort: opts.effort, cliBin }),
        skipped: Boolean(opts.outDir && (existsSync(join(opts.outDir, "cells", cell.cellId, "record.json")) || existsSync(join(opts.outDir, "cells", cell.cellId, "started.json"))))
      }))
    };
  }
  if (opts.execute !== true) throw Error("explicit_flag_required:pass --dry-run, --execute or --regrade");

  const build = nonempty(opts.build) ? opts.build : currentGitHead();
  mkdirSync(join(opts.outDir, "cells"), { recursive: true });
  const lockPath = join(opts.outDir, ".collector.lock");
  writeFileSync(lockPath, JSON.stringify({ pid: process.pid, startedAt: new Date().toISOString() }), { encoding: "utf8", flag: "wx" });
  let executedCalls = 0, skippedCalls = 0, interruptedCalls = 0;

  try {
    for (const cell of selected) {
      const { taskId, condition, cellId } = cell;
      const cellDir = join(opts.outDir, "cells", cellId);
      const recordPath = join(cellDir, "record.json");
      const startedPath = join(cellDir, "started.json");
      if (readExistingRecord(recordPath, cellId)) { skippedCalls++; continue; }
      if (existsSync(startedPath)) {
        writeFileSync(recordPath, JSON.stringify(buildInterruptedRecord(cell, readExistingRecord(startedPath, cellId)), null, 2), "utf8");
        skippedCalls++;
        interruptedCalls++;
        continue;
      }
      mkdirSync(cellDir, { recursive: true });
      writeFileSync(startedPath, JSON.stringify({ cellId, taskId, condition, provider: opts.provider, model: opts.model, effort: opts.effort, build, startedAt: new Date().toISOString() }, null, 2), { encoding: "utf8", flag: "wx" });
      const obsLogPath = join(cellDir, "obs.jsonl");
      writeFileSync(obsLogPath, "", "utf8");
      const conditionPayload = buildConditionPayload(condition);
      const fixture = await prepareFixtureCell(taskId, obsLogPath);
      const geminiDir = opts.provider === "agy" ? prepareAgyReviewHome() : null;
      try {
        const prompt = buildQaTaskPrompt(taskId, fixture.workdir);
        writeFileSync(join(cellDir, "prompt.txt"), prompt, "utf8");
        writeFileSync(join(cellDir, "system.txt"), opts.provider === "claude" ? conditionPayload.delivered : "", "utf8");
        const rawResult = opts.provider === "claude"
          ? await runClaudeCell({ cliBin, taskId, conditionPayload, prompt, model: opts.model, effort: opts.effort, cwd: fixture.workdir, timeoutMs: opts.timeoutMs })
          : await runAgyCell({ cliBin, taskId, conditionPayload, prompt, model: opts.model, effort: opts.effort, cwd: fixture.workdir, geminiDir, timeoutMs: opts.timeoutMs });
        executedCalls++;
        writeFileSync(join(cellDir, "raw-stdout.jsonl"), rawResult.stdout, "utf8");
        writeFileSync(join(cellDir, "raw-stderr.txt"), rawResult.stderr, "utf8");
        const parsed = opts.provider === "claude"
          ? parseClaudeOutput(rawResult.stdout)
          : { text: rawResult.text, tokens: rawResult.tokens, isError: Boolean(rawResult.rpcError), hasResult: true, permissionDenials: [] };
        const obs = readObsLog(obsLogPath);
        const independentLog = obs.events;
        const permissions = Array.isArray(rawResult.permissionEvents) ? rawResult.permissionEvents : [];
        const proof = proveCellClean({
          provider: opts.provider, rawStdout: rawResult.stdout, condition, taskId,
          workdir: fixture.workdir, deliveredFiles: conditionPayload.deliveredFiles,
          independentLog, permissions, exitCode: rawResult.exitCode, rpcError: rawResult.rpcError,
          hasStartedMarker: true, isLegacyRecord: false, obsLogError: obs.error
        });
        const allPermRecords = [...permissions, ...proof.permissionDenials.map(d => ({ allowed: false, decision: "denied", reason: "claude_permission_denial", toolCall: d }))];
        if (allPermRecords.length) writeFileSync(join(cellDir, "permissions.jsonl"), allPermRecords.map(e => JSON.stringify(e)).join("\n") + "\n", "utf8");
        let status = "ok", errorReason = null;
        if (rawResult.spawnError) { status = "error"; errorReason = "spawn_error"; }
        else if (rawResult.timedOut) { status = "error"; errorReason = "timeout"; }
        else if (rawResult.exitCode !== 0) { status = "error"; errorReason = "nonzero_exit"; }
        else if (rawResult.rpcError) { status = "error"; errorReason = `rpc_error:${rawResult.rpcError}`; }
        else if (parsed.isError || (opts.provider === "claude" && !parsed.hasResult)) { status = "error"; errorReason = "cli_reported_error"; }
        const extracted = status === "ok" ? extractSubmission(parsed.text) : null;
        if (status === "ok" && !extracted) { status = "error"; errorReason = "missing_json"; }
        const submission = extracted && extracted.evidence && typeof extracted.evidence === "object" && !Array.isArray(extracted.evidence)
          ? { ...extracted, evidence: { runId: cellId, build, ...extracted.evidence } }
          : extracted;
        const base = {
          id: cellId, task: taskId, taskId, build, input: `${taskId}-v1`,
          tools: opts.provider === "claude" ? allowedToolsForTask(taskId) : "acp-fixture",
          provider: opts.provider, model: opts.model, effort: opts.effort, policy: condition,
          loadedReceipt: conditionPayload.loadedReceipt, delivered: conditionPayload.delivered, deliveredFiles: conditionPayload.deliveredFiles,
          status, errorReason, exitCode: rawResult.exitCode, timedOut: rawResult.timedOut, durationMs: rawResult.durationMs,
          tokens: parsed.tokens, permissions, executions: buildExecutions(independentLog, cellId, build, obsLogPath),
          independentLog, submission: submission ?? undefined, workdir: fixture.workdir, obsLogPath
        };
        const grade = status === "ok" && proof.clean && submission !== null
          ? gradeQaTask(taskId, submission, { runId: cellId, build, independentLog })
          : null;
        writeFileSync(recordPath, JSON.stringify(finalizeRecord(base, proof, grade), null, 2), "utf8");
      } finally {
        await fixture.close();
        if (!opts.keepTmp) {
          rmSync(fixture.workdir, { recursive: true, force: true });
          if (geminiDir) rmSync(geminiDir, { recursive: true, force: true });
        }
      }
    }

    const records = [], pendingCells = [];
    for (const cell of scheduled) {
      const cellDir = join(opts.outDir, "cells", cell.cellId);
      const audited = existsSync(join(cellDir, "record.json")) ? auditStoredCell(cellDir, cell.cellId) : null;
      if (audited) records.push(audited);
      else pendingCells.push(cell.cellId);
    }
    const paths = writeReports(opts.outDir, records, opts.provider, taskSet);
    const summary = {
      mode: "execute", set: taskSet, provider: opts.provider, model: opts.model, effort: opts.effort, build,
      only: opts.only ? `${opts.only.taskId}:${opts.only.condition}` : null,
      calls: records.length, executedCalls, skippedCalls, interruptedCalls, pendingCells,
      validCalls: records.filter(r => r.status === "ok" && r.missingProofs.length === 0).length,
      failedCalls: records.filter(r => r.status === "error").length,
      environmentBlockedCalls: records.filter(r => r.status === "environment_blocked").length,
      ...paths
    };
    writeFileSync(join(opts.outDir, "summary.json"), JSON.stringify(summary, null, 2), "utf8");
    return summary;
  } finally {
    rmSync(lockPath, { force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    console.log(JSON.stringify(await runAblationCollector(parseArgs(process.argv.slice(2))), null, 2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
