import { readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import type { ItemOf, RuntimeResponse, UserQuestion } from "@codeden/contracts";
import { select } from "../acp/approvals";
import type { AcpExtensionHost, AcpExtensions } from "../acp/extensions";
import type { AcpToolFacts, AcpToolState } from "../acp/items";
import type { AcpPermissionRequest, AcpPermissionResult, AcpToolCall } from "../acp/protocol";
import { isSecretPath } from "../policy/paths";
import { isProviderLoginFile } from "../policy/provider-logins";
import { shorten, str } from "../util/text";

export const GROK_KEEP_PLANNING =
  "The user wants you to keep planning. Revise the plan and present it again.";

const MAX_PLAN_BYTES = 256 * 1024;
const CANCELLED_EXT = { outcome: { outcome: "cancelled" } };
const CANCELLED_PERM: AcpPermissionResult = { outcome: { outcome: "cancelled" } };

const ASK_USER_METHODS = new Set([
  "AskUserQuestion",
  "xai/AskUserQuestion",
  "grok/AskUserQuestion",
  "xai/ask_user_question",
  "grok/ask_user_question",
]);

const EXIT_PLAN_METHODS = new Set([
  "ExitPlanMode",
  "xai/ExitPlanMode",
  "grok/ExitPlanMode",
  "xai/exit_plan_mode",
  "grok/exit_plan_mode",
]);

const MCP_TITLE_PATTERN = /^mcp__([^_\s][^/\s]*?)__(.+)$/;

type Params = Record<string, unknown>;

export interface GrokQuestionOption {
  id: string;
  label: string;
  description?: string;
}

export interface GrokQuestion {
  id: string;
  header?: string;
  question: string;
  options: GrokQuestionOption[];
  multiSelect: boolean;
}

export const grokExtensions: AcpExtensions = {
  request(method, params, host) {
    const record = asRecord(params);
    if (ASK_USER_METHODS.has(method)) {
      return askUserQuestion(record, host);
    }
    if (EXIT_PLAN_METHODS.has(method)) {
      return exitPlanModeRequest(record, host);
    }
    return undefined;
  },
  toolCall: grokToolFacts,
  permission(req, call, host) {
    if (!host.planning) return undefined;
    const kind = typeof call.kind === "string" && call.kind ? call.kind : "other";
    if (kind !== "other" || call.mcp) return undefined;
    if (!isExitPlanPermission(call)) return undefined;
    return approvePlanPermission(req, call, host);
  },
};

export function grokToolFacts(call: AcpToolCall): AcpToolFacts | undefined {
  const facts: AcpToolFacts = {};
  const meta = call._meta ?? undefined;
  const vendor =
    asOptionalRecord(meta?.xai) ??
    asOptionalRecord(meta?.grok) ??
    asOptionalRecord(meta?.["grok-cli"]) ??
    asOptionalRecord(meta);

  const mcpMeta = asOptionalRecord(vendor?.mcp);
  const server =
    str(mcpMeta, "server_name") ??
    str(mcpMeta, "server") ??
    str(vendor, "serverName") ??
    str(vendor, "mcpServer");
  const tool =
    str(mcpMeta, "tool_name") ??
    str(mcpMeta, "tool") ??
    str(vendor, "toolName") ??
    str(vendor, "mcpTool");

  if (server && tool) {
    facts.mcp = { server, tool };
  } else if ((call.kind ?? "other") === "other" && typeof call.title === "string") {
    const matched = MCP_TITLE_PATTERN.exec(call.title.trim());
    if (matched?.[1] && matched[2]) {
      facts.mcp = { server: matched[1], tool: matched[2] };
    }
  }

  const cwd =
    str(vendor, "cwd") ??
    str(vendor, "workdir") ??
    str(vendor, "workingDirectory") ??
    (call.kind === "execute"
      ? (str(call.rawInput, "cwd") ?? str(call.rawInput, "workdir"))
      : undefined);
  if (cwd?.trim()) {
    facts.cwd = cwd.trim();
  }

  return facts.mcp || facts.cwd ? facts : undefined;
}

export function normalizeGrokQuestions(params: Params): GrokQuestion[] {
  if (!Array.isArray(params.questions)) return [];
  const out: GrokQuestion[] = [];
  for (let i = 0; i < params.questions.length; i++) {
    const raw = asRecord(params.questions[i]);
    const question = (str(raw, "question") ?? str(raw, "prompt") ?? "").trim();
    if (!question) continue;
    const id = (str(raw, "id") ?? `q-${i + 1}`).trim() || `q-${i + 1}`;
    const header = str(raw, "header")?.trim();
    const options = normalizeOptions(raw.options);
    out.push({
      id,
      ...(header ? { header: shorten(header, 40) } : {}),
      question,
      options,
      multiSelect: raw.multiSelect === true || raw.allowMultiple === true,
    });
  }
  return out;
}

export function grokQuestionAnswer(
  questions: readonly GrokQuestion[],
  response: RuntimeResponse,
): Record<string, unknown> {
  if (response.kind !== "answer") return CANCELLED_EXT;
  const answers: Record<string, string> = {};
  const selected: Array<{ questionId: string; values: string[]; optionIds: string[] }> = [];
  for (const question of questions) {
    const rawValues = response.answers[question.id] ?? [];
    const values: string[] = [];
    const optionIds: string[] = [];
    for (const rawValue of rawValues) {
      const value = rawValue.trim();
      if (!value) continue;
      const option = question.options.find(
        (candidate) => candidate.label === value || candidate.id === value,
      );
      if (option) {
        values.push(option.label);
        optionIds.push(option.id);
      } else {
        values.push(value);
      }
    }
    if (values.length > 0) {
      answers[question.question] = values.join(", ");
      selected.push({ questionId: question.id, values, optionIds });
    }
  }
  if (selected.length === 0) {
    return { outcome: { outcome: "skipped" }, answers: {} };
  }
  return {
    outcome: { outcome: "answered" },
    answers,
    selected,
  };
}

export function grokPlanMarkdown(params: Params, cwd: string): string {
  const title = (str(params, "title") ?? str(params, "name") ?? "").trim();
  const overview = (str(params, "overview") ?? "").trim();
  const inline = (
    str(params, "plan") ??
    str(params, "planMarkdown") ??
    str(params, "markdown") ??
    str(params, "content") ??
    ""
  ).trim();
  if (inline || overview) {
    return [title ? `# ${title}` : "", overview, inline].filter(Boolean).join("\n\n");
  }
  const file = (
    str(params, "planFile") ??
    str(params, "filePath") ??
    str(params, "path") ??
    ""
  ).trim();
  if (!file) return "";
  return readSafePlanFile(file, cwd);
}

async function askUserQuestion(params: Params, host: AcpExtensionHost): Promise<unknown> {
  const ctx = host.ctx();
  const questions = normalizeGrokQuestions(params);
  if (!ctx || questions.length === 0) return CANCELLED_EXT;
  const title = str(params, "title")?.trim();
  const toolCallId = str(params, "toolCallId") ?? "grok";
  const requestId = `question-${toolCallId}-${Math.random().toString(36).slice(2, 8)}`;
  const response = await host.broker.request(ctx, {
    id: requestId,
    kind: "user_question",
    status: "in_progress",
    requestId,
    questions: questions.map(
      (q): UserQuestion => ({
        id: q.id,
        ...(q.header
          ? { header: q.header }
          : title && questions.length === 1
            ? { header: shorten(title, 40) }
            : {}),
        question: q.question,
        options: q.options.map((option) => ({
          label: option.label,
          ...(option.description ? { description: option.description } : {}),
        })),
        multiSelect: q.multiSelect,
        allowFreeText: true,
      }),
    ) as [UserQuestion, ...UserQuestion[]],
  });
  return grokQuestionAnswer(questions, response);
}

async function exitPlanModeRequest(params: Params, host: AcpExtensionHost): Promise<unknown> {
  const ctx = host.ctx();
  if (!ctx) return { ...CANCELLED_EXT, approved: false };
  const toolCallId = str(params, "toolCallId") ?? "plan";
  const planId = host.mapper.toolItemId(`plan-${toolCallId}`);
  const text = grokPlanMarkdown(params, host.cwd);
  if (text) {
    const item: ItemOf<"plan"> = {
      id: planId,
      kind: "plan",
      status: "completed",
      text,
    };
    host.mapper.emitItem(item);
  }
  if (!host.planning) {
    return { outcome: { outcome: "accepted" }, approved: true };
  }
  const title = (str(params, "title") ?? str(params, "name") ?? "").trim();
  const requestId = `plan-${toolCallId}-${Math.random().toString(36).slice(2, 8)}`;
  const response = await host.broker.request(ctx, {
    id: `approval-${requestId}`,
    kind: "approval_request",
    status: "in_progress",
    requestId,
    action: "plan",
    title: title ? `Implement the plan: ${shorten(title, 80)}` : "Implement the plan",
    reason: "Grok finished planning",
    toolName: "ExitPlanMode",
    toolCallItemId: planId,
    options: ["allow_once", "deny"],
  });
  if (response.kind === "approval" && response.decision !== "deny") {
    await host.exitPlanMode();
    return { outcome: { outcome: "accepted" }, approved: true };
  }
  if (response.kind === "approval") {
    const reason = response.message?.trim() || GROK_KEEP_PLANNING;
    return { outcome: { outcome: "rejected", reason }, approved: false, feedback: reason };
  }
  return { ...CANCELLED_EXT, approved: false };
}

async function approvePlanPermission(
  req: AcpPermissionRequest,
  call: AcpToolState,
  host: AcpExtensionHost,
): Promise<AcpPermissionResult> {
  const ctx = host.ctx();
  if (!ctx) return CANCELLED_PERM;
  const planId = host.mapper.toolItemId(`plan-${call.toolCallId || "grok"}`);
  const text = grokPlanMarkdown(asRecord(call.rawInput), host.cwd);
  if (text) {
    const item: ItemOf<"plan"> = {
      id: planId,
      kind: "plan",
      status: "completed",
      text,
    };
    host.mapper.emitItem(item);
  }
  const requestId = `plan-${call.toolCallId || "grok"}-${Math.random().toString(36).slice(2, 8)}`;
  const response = await host.broker.request(ctx, {
    id: `approval-${requestId}`,
    kind: "approval_request",
    status: "in_progress",
    requestId,
    action: "plan",
    title: "Implement the plan",
    reason: "Grok finished planning",
    toolName: "ExitPlanMode",
    toolCallItemId: planId,
    options: ["allow_once", "deny"],
  });
  if (response.kind === "approval" && response.decision !== "deny") {
    await host.exitPlanMode();
    return select(req.options, "allow");
  }
  if (response.kind === "approval") {
    return select(req.options, "reject");
  }
  return CANCELLED_PERM;
}

function isExitPlanPermission(call: AcpToolState): boolean {
  const name = call.name?.trim() ?? "";
  const title = call.title?.trim() ?? "";
  return (
    EXIT_PLAN_METHODS.has(name) ||
    EXIT_PLAN_METHODS.has(title) ||
    /^exit_?plan_?mode$/i.test(name) ||
    /^exit_?plan_?mode$/i.test(title)
  );
}

function normalizeOptions(value: unknown): GrokQuestionOption[] {
  if (!Array.isArray(value)) return [];
  const out: GrokQuestionOption[] = [];
  for (let i = 0; i < value.length; i++) {
    const entry = value[i];
    if (typeof entry === "string" && entry.trim()) {
      const label = entry.trim();
      out.push({ id: `opt-${i + 1}`, label });
      continue;
    }
    const record = asOptionalRecord(entry);
    if (!record) continue;
    const label = (str(record, "label") ?? str(record, "name") ?? "").trim();
    if (!label) continue;
    const id = (str(record, "id") ?? `opt-${i + 1}`).trim() || `opt-${i + 1}`;
    const description = str(record, "description")?.trim();
    out.push({ id, label, ...(description ? { description } : {}) });
  }
  return out;
}

function readSafePlanFile(file: string, cwd: string): string {
  const resolved = path.resolve(cwd, file);
  const fallback = `Grok's plan is in \`${resolved}\`.`;
  if (!/\.md$/i.test(resolved)) return fallback;
  if (!isWithinDir(resolved, cwd)) return fallback;
  if (isSecretPath(resolved) || isProviderLoginFile(resolved)) return fallback;
  try {
    const realCwd = realpathSync(cwd);
    const realFile = realpathSync(resolved);
    if (!/\.md$/i.test(realFile)) return fallback;
    if (!isWithinDir(realFile, realCwd)) return fallback;
    if (isSecretPath(realFile) || isProviderLoginFile(realFile)) return fallback;
    const stat = statSync(realFile);
    if (!stat.isFile() || stat.size > MAX_PLAN_BYTES) return fallback;
    return readFileSync(realFile, "utf8").trim() || fallback;
  } catch {
    return fallback;
  }
}

function isWithinDir(file: string, dir: string): boolean {
  const rel = path.relative(dir, file);
  return !!rel && !rel.startsWith("..") && !path.isAbsolute(rel);
}

function asOptionalRecord(value: unknown): Params | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Params)
    : undefined;
}

function asRecord(value: unknown): Params {
  return asOptionalRecord(value) ?? {};
}
