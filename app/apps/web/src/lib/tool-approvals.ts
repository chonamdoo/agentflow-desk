import {
  type ApprovalDecision,
  DecideSessionToolApprovalResponseSchema,
  type InboxItem,
  type ItemOf,
  type JsonValue,
  type SessionToolApprovalRecord,
  SessionToolApprovalsListResponseSchema,
  type ToolApprovalKind,
} from "@codeden/contracts";
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import { isMockMode } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";

const ACTION_BY_KIND: Readonly<
  Record<
    ToolApprovalKind,
    Extract<ItemOf<"approval_request">["action"], "file_change" | "command" | "tool">
  >
> = {
  edit: "file_change",
  delete: "file_change",
  move: "file_change",
  execute: "command",
  read: "tool",
  search: "tool",
  fetch: "tool",
  think: "tool",
  other: "tool",
};

export const PATH_KEYS: readonly string[] = [
  "file_path",
  "filepath",
  "path",
  "target_file",
  "target_path",
  "notebook_path",
];
const COMMAND_KEYS = ["command", "cmd", "script", "shell_command"] as const;

export const sessionToolApprovalsKey = (sessionId: string) =>
  ["session-tool-approvals", sessionId] as const;

export const pendingToolApprovalsKey = () => ["tool-approvals", "pending"] as const;

const attentionPendingToolApprovalsRootKey = ["attention", "pendingToolApprovals"] as const;

export const attentionPendingToolApprovalsKey = (scopeKey: string) =>
  [...attentionPendingToolApprovalsRootKey, scopeKey] as const;

async function reloadApprovalList(queryClient: QueryClient, queryKey: QueryKey): Promise<void> {
  await queryClient.cancelQueries({ queryKey });
  await queryClient.invalidateQueries({ queryKey });
}

export function invalidateSessionToolApprovals(queryClient: QueryClient, sessionId: string): void {
  void reloadApprovalList(queryClient, sessionToolApprovalsKey(sessionId));
}

export function invalidatePendingToolApprovals(queryClient: QueryClient): void {
  void reloadApprovalList(queryClient, pendingToolApprovalsKey());
  void reloadApprovalList(queryClient, attentionPendingToolApprovalsRootKey);
}

async function parseToolApprovalResponse<T>(
  res: Response,
  parse: (data: unknown) => T,
): Promise<T> {
  const text = await res.text();
  let json: unknown = null;
  if (text) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  if (!res.ok) {
    const errObj =
      typeof json === "object" && json !== null && "error" in json
        ? (json as { error?: { code?: string; message?: string } }).error
        : undefined;
    throw new ApiRequestError(
      res.status,
      errObj?.code || "tool_approval_request_failed",
      errObj?.message || `Tool approval request failed (${res.status})`,
    );
  }
  return parse(json);
}

export async function fetchSessionToolApprovals(
  sessionId: string,
): Promise<SessionToolApprovalRecord[]> {
  if (isMockMode) return [];
  const res = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals`, {
    credentials: "include",
  });
  const parsed = await parseToolApprovalResponse(res, (data) =>
    SessionToolApprovalsListResponseSchema.parse(data),
  );
  return parsed.approvals;
}

export async function fetchPendingToolApprovals(): Promise<SessionToolApprovalRecord[]> {
  if (isMockMode) return [];
  const res = await fetch("/api/tool-approvals?status=pending", {
    credentials: "include",
  });
  const parsed = await parseToolApprovalResponse(res, (data) =>
    SessionToolApprovalsListResponseSchema.parse(data),
  );
  return parsed.approvals;
}

export const TOOL_APPROVAL_INBOX_PREFIX = "tool-approval:";

export function normalizeSecurityWarning(raw?: string | null): string | undefined {
  if (typeof raw !== "string") return undefined;
  return raw.trim().length > 0 ? raw : undefined;
}

export function extractToolApprovalId(inboxItemId: string): string | null {
  return inboxItemId.startsWith(TOOL_APPROVAL_INBOX_PREFIX)
    ? inboxItemId.slice(TOOL_APPROVAL_INBOX_PREFIX.length)
    : null;
}

export function sessionToolApprovalToInboxItem(
  rec: SessionToolApprovalRecord,
  projectId: string | null = null,
): InboxItem {
  const paths = extractPathsFromInput(rec.toolInput);
  const command = extractExecutedCommand(rec);
  const securityWarning = normalizeSecurityWarning(rec.securityWarning);
  const summaryParts = [
    securityWarning,
    rec.decisionReason?.trim(),
    command,
    paths.join(", "),
  ].filter((v): v is string => Boolean(v && v.trim().length > 0));
  return {
    id: `${TOOL_APPROVAL_INBOX_PREFIX}${rec.approvalId}`,
    kind: "approval",
    status: rec.status === "pending" ? "open" : "resolved",
    priority: "high",
    notify: "needs_you",
    title: `${rec.toolName} (${rec.riskLevel})`,
    body: summaryParts[0] ?? null,
    ...(securityWarning ? { securityWarning } : {}),
    projectId,
    sessionId: rec.sessionId,
    threadId: null,
    itemId: null,
    requestId: rec.requestId,
    issue: null,
    pr: null,
    automationRunId: null,
    createdAt: rec.createdAt,
    updatedAt: rec.decidedAt ?? rec.createdAt,
    resolvedAt: rec.decidedAt ?? null,
    resolution: rec.decision
      ? { decision: rec.decision, reason: rec.decisionReason ?? null }
      : null,
  };
}

export async function decideSessionToolApproval(
  sessionId: string,
  approvalId: string,
  body: {
    readonly decision: "approve" | "deny";
    readonly actionHash: string;
    readonly reason?: string;
  },
): Promise<SessionToolApprovalRecord> {
  const res = await fetch(
    `/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals/${encodeURIComponent(approvalId)}/decision`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    },
  );
  const parsed = await parseToolApprovalResponse(res, (data) =>
    DecideSessionToolApprovalResponseSchema.parse(data),
  );
  return parsed.approval;
}

export async function submitSessionToolApprovalDecision(
  queryClient: QueryClient,
  rec: SessionToolApprovalRecord,
  decision: ApprovalDecision,
): Promise<SessionToolApprovalRecord> {
  const mapped = decision === "deny" ? "deny" : "approve";
  try {
    const updated = await decideSessionToolApproval(rec.sessionId, rec.approvalId, {
      decision: mapped,
      actionHash: rec.actionHash,
    });
    queryClient.setQueryData<SessionToolApprovalRecord[]>(
      sessionToolApprovalsKey(rec.sessionId),
      (prev) =>
        prev
          ? prev.map((entry) => (entry.approvalId === updated.approvalId ? updated : entry))
          : [updated],
    );
    return updated;
  } finally {
    invalidateSessionToolApprovals(queryClient, rec.sessionId);
    invalidatePendingToolApprovals(queryClient);
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
  }
}

function extractPathsFromInput(toolInput: unknown): string[] {
  if (typeof toolInput !== "object" || toolInput === null || Array.isArray(toolInput)) {
    return [];
  }
  const rec = toolInput as Record<string, unknown>;
  const out: string[] = [];
  const located = Array.isArray(rec.locations)
    ? rec.locations.map((entry) => (entry as { path?: unknown } | null)?.path)
    : [];
  const named = PATH_KEYS.flatMap((name) =>
    Object.entries(rec)
      .filter(([key]) => key.toLowerCase() === name)
      .map(([, value]) => value),
  );
  for (const val of [...named, ...located]) {
    if (typeof val === "string" && val.trim().length > 0 && !out.includes(val.trim())) {
      out.push(val.trim());
    }
  }
  if (Array.isArray(rec.paths)) {
    for (const entry of rec.paths) {
      if (typeof entry === "string" && entry.trim().length > 0 && !out.includes(entry.trim())) {
        out.push(entry.trim());
      }
    }
  }
  return out;
}

function extractCommandFromInput(toolInput: unknown): string | undefined {
  if (typeof toolInput !== "object" || toolInput === null || Array.isArray(toolInput)) {
    return undefined;
  }
  const rec = toolInput as Record<string, unknown>;
  for (const key of COMMAND_KEYS) {
    const val = rec[key];
    if (typeof val === "string" && val.trim().length > 0) {
      return val;
    }
  }
  return undefined;
}

function extractExecutedCommand(rec: SessionToolApprovalRecord): string | undefined {
  return toolAction(rec) === "file_change" ? undefined : extractCommandFromInput(rec.toolInput);
}

function toolAction(rec: SessionToolApprovalRecord): ItemOf<"approval_request">["action"] {
  return ACTION_BY_KIND[rec.toolKind ?? "other"];
}

export function isUnknownTool(rec: SessionToolApprovalRecord): boolean {
  return (rec.toolKind ?? "other") === "other";
}

export function toApprovalRequestItem(rec: SessionToolApprovalRecord): ItemOf<"approval_request"> {
  const action = toolAction(rec);
  const paths = extractPathsFromInput(rec.toolInput);
  const command = extractExecutedCommand(rec);
  const status: ItemOf<"approval_request">["status"] =
    rec.status === "pending" ? "in_progress" : rec.status === "denied" ? "declined" : "completed";
  const decision: ApprovalDecision | undefined =
    rec.status === "expired"
      ? undefined
      : rec.decision === "approve"
        ? "allow_once"
        : rec.decision === "deny"
          ? "deny"
          : undefined;
  const decidedBy: ItemOf<"approval_request">["decidedBy"] =
    rec.decidedBy === "policy" || rec.decidedBy === "pm"
      ? rec.decidedBy
      : rec.decidedBy
        ? "user"
        : undefined;

  const securityWarning = normalizeSecurityWarning(rec.securityWarning);

  return {
    id: rec.approvalId,
    kind: "approval_request",
    status,
    requestId: rec.requestId,
    action,
    title: `${rec.toolName} (${rec.riskLevel})`,
    reason: rec.notice ?? rec.decisionReason ?? undefined,
    ...(securityWarning ? { securityWarning } : {}),
    command,
    cwd: rec.executionCwd ?? undefined,
    paths: paths.length > 0 ? paths : undefined,
    toolName: rec.toolName,
    toolInput: (rec.toolInput ?? undefined) as JsonValue | undefined,
    options: ["allow_once", "deny"],
    decision,
    decidedBy,
  };
}
