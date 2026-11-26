import type { UserQuestion } from "@codeden/contracts";
import type { AcpExtensionHost, AcpExtensions } from "../acp/extensions";
import type { AcpToolFacts, AcpToolState } from "../acp/items";
import type { AcpPermissionRequest, AcpPermissionResult, AcpToolCall } from "../acp/protocol";
import { shorten, str } from "../util/text";

const CANCELLED: AcpPermissionResult = { outcome: { outcome: "cancelled" } };
const MCP_TITLE_RE = /^(?:Run\s+)?mcp_([a-z0-9][a-z0-9-]*)_([a-z0-9_.-]+)$/i;

function extractAgyCwd(call: AcpToolCall): string | undefined {
  return (
    str(call.rawInput, "Cwd") ??
    str(call.rawInput, "WorkingDirectory") ??
    str(call.rawInput, "working_dir") ??
    str(call.rawInput, "workingDir")
  );
}

function extractAgyMcp(call: AcpToolCall): { server: string; tool: string } | undefined {
  const server = str(call.rawInput, "ServerName") ?? str(call.rawInput, "server_name");
  const tool = str(call.rawInput, "ToolName") ?? str(call.rawInput, "tool_name");
  if (server && tool) {
    return { server, tool };
  }
  const label = call.title?.trim();
  if (!label) return undefined;
  const match = MCP_TITLE_RE.exec(label);
  if (!match?.[1] || !match[2]) return undefined;
  return { server: match[1], tool: match[2] };
}

function extractQuestionPrompt(call: AcpToolState): string {
  return (
    str(call.rawInput, "question") ??
    str(call.rawInput, "prompt") ??
    str(call.rawInput, "message") ??
    str(call.rawInput, "text") ??
    call.title?.trim() ??
    "The agent needs your input"
  );
}

async function askInteractionQuestion(
  req: AcpPermissionRequest,
  call: AcpToolState,
  host: AcpExtensionHost,
): Promise<AcpPermissionResult> {
  const ctx = host.ctx();
  if (!ctx) return CANCELLED;
  const options = Array.isArray(req.options) ? req.options : [];
  if (options.length === 0) return CANCELLED;
  const questionText = extractQuestionPrompt(call);
  const requestId = `question-${call.toolCallId}-${Math.random().toString(36).slice(2, 8)}`;
  const question: UserQuestion = {
    id: "q1",
    ...(call.title?.trim() ? { header: shorten(call.title.trim(), 40) } : {}),
    question: questionText,
    options: options.map((option) => ({ label: option.name ?? option.optionId })),
    multiSelect: false,
    allowFreeText: false,
  };
  const response = await host.broker.request(ctx, {
    id: requestId,
    kind: "user_question",
    status: "in_progress",
    requestId,
    questions: [question],
  });
  if (response.kind !== "answer") return CANCELLED;
  const chosenValue = response.answers.q1?.[0];
  if (!chosenValue) return CANCELLED;
  const selected = options.find(
    (option) => option.name === chosenValue || option.optionId === chosenValue,
  );
  if (!selected) return CANCELLED;
  return { outcome: { outcome: "selected", optionId: selected.optionId } };
}

/**
 * Antigravity (`agy`) ACP dialect extensions:
 * - Normalizes `Cwd` / `WorkingDirectory` / `working_dir` / `workingDir` and proxied MCP names.
 * - Routes `interaction_` permission prompts to the user question broker so they are never
 *   auto-approved by autonomy policy.
 */
export const agyExtensions: AcpExtensions = {
  toolCall(call: AcpToolCall): AcpToolFacts | undefined {
    const cwd = extractAgyCwd(call);
    const mcp = extractAgyMcp(call);
    if (!cwd && !mcp) return undefined;
    return {
      ...(cwd ? { cwd } : {}),
      ...(mcp ? { mcp } : {}),
    };
  },
  permission(
    req: AcpPermissionRequest,
    call: AcpToolState,
    host: AcpExtensionHost,
  ): Promise<AcpPermissionResult> | undefined {
    if (!call.toolCallId.startsWith("interaction_")) return undefined;
    return askInteractionQuestion(req, call, host);
  },
};
