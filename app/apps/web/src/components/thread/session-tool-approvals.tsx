import {
  type ApprovalDecision,
  DecideSessionToolApprovalResponseSchema,
  type InboxItem,
  type ItemOf,
  type JsonValue,
  type SessionToolApprovalRecord,
  SessionToolApprovalsListResponseSchema,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { isMockMode } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { useI18n } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";
import { ApprovalCard } from "./cards/approval-card";

const FILE_CHANGE_TOOLS = new Set([
  "edit",
  "write",
  "multiedit",
  "notebookedit",
  "replace_file_content",
  "write_to_file",
  "move",
  "delete",
]);

const COMMAND_TOOLS = new Set(["bash", "execute", "shell", "terminal", "run_command"]);

const PATH_KEYS = ["file_path", "filepath", "path", "target_file", "target_path"] as const;
const COMMAND_KEYS = ["command", "cmd", "script", "shell_command"] as const;

export const sessionToolApprovalsKey = (sessionId: string) =>
  ["session-tool-approvals", sessionId] as const;

export const pendingToolApprovalsKey = () => ["tool-approvals", "pending"] as const;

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

export function sessionToolApprovalToInboxItem(
  rec: SessionToolApprovalRecord,
  projectId: string | null = null,
): InboxItem {
  const paths = extractPathsFromInput(rec.toolInput);
  const command = extractCommandFromInput(rec.toolInput);
  const summaryParts = [rec.decisionReason?.trim(), command, paths.join(", ")].filter(
    (v): v is string => Boolean(v && v.trim().length > 0),
  );
  return {
    id: `tool-approval:${rec.approvalId}`,
    kind: "approval",
    status: rec.status === "pending" ? "open" : "resolved",
    priority: "high",
    notify: "needs_you",
    title: `${rec.toolName} (${rec.riskLevel})`,
    body: summaryParts[0] ?? null,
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

function extractPathsFromInput(toolInput: unknown): string[] {
  if (typeof toolInput !== "object" || toolInput === null || Array.isArray(toolInput)) {
    return [];
  }
  const rec = toolInput as Record<string, unknown>;
  const out: string[] = [];
  for (const key of PATH_KEYS) {
    const val = rec[key];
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

function mapToolAction(toolName: string): ItemOf<"approval_request">["action"] {
  const normalized = toolName.trim().toLowerCase();
  if (FILE_CHANGE_TOOLS.has(normalized)) return "file_change";
  if (COMMAND_TOOLS.has(normalized)) return "command";
  return "tool";
}

export function toApprovalRequestItem(rec: SessionToolApprovalRecord): ItemOf<"approval_request"> {
  const action = mapToolAction(rec.toolName);
  const paths = extractPathsFromInput(rec.toolInput);
  const command = extractCommandFromInput(rec.toolInput);
  const status: ItemOf<"approval_request">["status"] =
    rec.status === "pending" ? "in_progress" : rec.status === "denied" ? "declined" : "completed";
  const decision: ApprovalDecision | undefined =
    rec.decision === "approve" ? "allow_once" : rec.decision === "deny" ? "deny" : undefined;
  const decidedBy: ItemOf<"approval_request">["decidedBy"] =
    rec.decidedBy === "policy" || rec.decidedBy === "pm"
      ? rec.decidedBy
      : rec.decidedBy
        ? "user"
        : undefined;

  return {
    id: rec.approvalId,
    kind: "approval_request",
    status,
    requestId: rec.requestId,
    action,
    title: `${rec.toolName} (${rec.riskLevel})`,
    reason: rec.decisionReason ?? undefined,
    command,
    paths: paths.length > 0 ? paths : undefined,
    toolName: rec.toolName,
    toolInput: (rec.toolInput ?? undefined) as JsonValue | undefined,
    options: ["allow_once", "deny"],
    decision,
    decidedBy,
  };
}

export function SessionToolApprovalsList({
  sessionId,
  className,
}: {
  readonly sessionId: string;
  readonly className?: string;
}) {
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const approvalsQuery = useQuery({
    queryKey: sessionToolApprovalsKey(sessionId),
    queryFn: () => fetchSessionToolApprovals(sessionId),
    enabled: Boolean(sessionId) && !isMockMode,
    refetchOnWindowFocus: true,
  });
  const approvals = approvalsQuery.data ?? [];
  const failed = listQueryFailed(approvalsQuery);

  if (approvals.length === 0 && !failed) return null;

  return (
    <div
      data-testid="session-tool-approvals-list"
      className={className ?? "mt-[var(--s3u)] flex flex-col gap-[var(--s3u)]"}
    >
      {failed && (
        <QueryErrorAlert
          testId="session-tool-approvals-error"
          title={t("inbox.approvalsError")}
          hint={t("inbox.approvalsErrorHint")}
          retryLabel={t("inbox.retryApprovals")}
          retrying={approvalsQuery.isFetching}
          onRetry={() => void approvalsQuery.refetch()}
        />
      )}
      {approvals.map((rec) => (
        <ApprovalCard
          key={rec.approvalId}
          item={toApprovalRequestItem(rec)}
          sessionId={sessionId}
          approvalId={rec.approvalId}
          actionHash={rec.actionHash}
          onDecide={async (decision) => {
            const mapped = decision === "deny" ? "deny" : "approve";
            try {
              const updated = await decideSessionToolApproval(sessionId, rec.approvalId, {
                decision: mapped,
                actionHash: rec.actionHash,
              });
              queryClient.setQueryData<SessionToolApprovalRecord[]>(
                sessionToolApprovalsKey(sessionId),
                (prev) =>
                  prev
                    ? prev.map((entry) =>
                        entry.approvalId === updated.approvalId ? updated : entry,
                      )
                    : [updated],
              );
              return updated;
            } finally {
              void queryClient.invalidateQueries({ queryKey: sessionToolApprovalsKey(sessionId) });
              void queryClient.invalidateQueries({ queryKey: pendingToolApprovalsKey() });
            }
          }}
        />
      ))}
    </div>
  );
}
