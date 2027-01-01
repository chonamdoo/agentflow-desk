import type { InboxItem, ItemOf } from "@codeden/contracts";
import { ChevronDown, ChevronRight, FileText } from "lucide-react";
import { useState } from "react";

export type ApprovalLifecyclePhase =
  | "received"
  | "approved"
  | "applied"
  | "completed"
  | "denied"
  | "stale_resync";

export interface ApprovalFileEvidence {
  readonly path: string;
  readonly beforeExcerpt: string | null;
  readonly afterExcerpt: string | null;
  readonly diffExcerpt: string | null;
}

export interface ApprovalEvidenceSummary {
  readonly originalRequest: string | null;
  readonly executor: string | null;
  readonly projectName: string | null;
  readonly files: readonly ApprovalFileEvidence[];
  readonly scopeMismatchNotice: string | null;
  readonly requiresStrictEvidenceGate: boolean;
  readonly hasVerifiableEvidence: boolean;
  readonly hasConfirmedFileVersion: boolean;
  readonly actionHash: string | null;
  readonly approvalBlockedReason: string | null;
}

export interface ApprovalScopeDescriptor {
  readonly hostInstanceId?: string | null;
  readonly accountId?: string | null;
  readonly projectId?: string | null;
  readonly sessionId: string;
  readonly requestId: string;
  readonly revision?: string | number | null;
}

export type SafeApprovalNavigationTarget =
  | {
      readonly kind: "detail";
      readonly sessionId: string;
      readonly requestId: string;
      readonly projectId: string | null;
    }
  | {
      readonly kind: "fallback_list";
      readonly reason: string;
    };

const DOC_PATH_RE = /\.(?:md|mdx|txt|rst|adoc)$/i;
const UI_OR_CODE_PATH_RE = /\.(?:tsx|ts|jsx|js|css|scss|rs|kt|swift|html)$/i;

export function buildApprovalScopeKey(scope: ApprovalScopeDescriptor): string {
  const host = scope.hostInstanceId?.trim() || "local";
  const account = scope.accountId?.trim() || "default";
  const project = scope.projectId?.trim() || "global";
  const rev =
    scope.revision !== undefined && scope.revision !== null ? String(scope.revision) : "v0";
  return `${host}::${account}::${project}::${scope.sessionId}::${scope.requestId}::${rev}`;
}

export function dedupeApprovalInboxItems(items: readonly InboxItem[]): InboxItem[] {
  const seen = new Map<string, InboxItem>();
  const order: string[] = [];
  for (const item of items) {
    const key =
      item.kind === "approval" && item.sessionId && item.requestId
        ? `approval::${item.sessionId}::${item.requestId}`
        : `id::${item.id}`;
    const existing = seen.get(key);
    if (!existing) {
      seen.set(key, item);
      order.push(key);
      continue;
    }
    const existingOpen = existing.status === "open";
    const incomingOpen = item.status === "open";
    if (
      (incomingOpen && !existingOpen) ||
      (incomingOpen === existingOpen && item.updatedAt > existing.updatedAt)
    ) {
      seen.set(key, item);
    }
  }
  return order.map((key) => seen.get(key)).filter((item): item is InboxItem => item !== undefined);
}

export function prioritizeActionableItems(items: readonly InboxItem[]): InboxItem[] {
  const deduped = dedupeApprovalInboxItems(items);
  const rank = (item: InboxItem): number => {
    if (item.status !== "open") return 3;
    if (item.kind === "approval" || item.kind === "spec_approval") return 0;
    if (item.kind === "question" || item.kind === "conflict" || item.kind === "run_failed") {
      return 1;
    }
    return 2;
  };
  return [...deduped].sort((a, b) => rank(a) - rank(b));
}

export function resolveSafeApprovalTarget(
  item: InboxItem | undefined | null,
  sessions: readonly { id: string; projectId: string | null }[],
): SafeApprovalNavigationTarget {
  if (!item) {
    return { kind: "fallback_list", reason: "missing_item" };
  }
  const sessionId = item.sessionId?.trim();
  const requestId = item.requestId?.trim();
  if (!sessionId || !requestId) {
    return { kind: "fallback_list", reason: "ambiguous_identifier" };
  }
  const matched = sessions.filter((s) => s.id === sessionId);
  if (matched.length !== 1) {
    return { kind: "fallback_list", reason: "session_not_uniquely_resolved" };
  }
  const targetSession = matched[0];
  if (
    targetSession &&
    item.projectId &&
    targetSession.projectId &&
    targetSession.projectId !== item.projectId
  ) {
    return { kind: "fallback_list", reason: "project_session_mismatch" };
  }
  return {
    kind: "detail",
    sessionId,
    requestId,
    projectId: targetSession?.projectId ?? item.projectId ?? null,
  };
}

export function shouldDeferSuggestionsForDraft(
  draftText: string,
  attachmentCount: number,
): boolean {
  return draftText.trim().length > 0 || attachmentCount > 0;
}

function readOptionalString(
  record: Record<string, unknown>,
  keys: readonly string[],
): string | null {
  for (const key of keys) {
    const val = record[key];
    if (typeof val === "string" && val.trim().length > 0) {
      return val;
    }
  }
  return null;
}

function extractToolInputExcerpts(toolInput: unknown): {
  beforeExcerpt: string | null;
  afterExcerpt: string | null;
  diffExcerpt: string | null;
} {
  if (typeof toolInput !== "object" || toolInput === null || Array.isArray(toolInput)) {
    return { beforeExcerpt: null, afterExcerpt: null, diffExcerpt: null };
  }
  const rec = toolInput as Record<string, unknown>;
  const beforeExcerpt = readOptionalString(rec, ["before", "old_string", "oldText", "original"]);
  const afterExcerpt = readOptionalString(rec, [
    "after",
    "new_string",
    "newText",
    "content",
    "new_source",
  ]);
  const diffExcerpt = readOptionalString(rec, ["diff", "patch"]);
  return { beforeExcerpt, afterExcerpt, diffExcerpt };
}

const ACTION_HASH_RE = /^(?:sha256:)?[0-9a-f]{64}$/i;
const ISO_TIMESTAMP_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})$/i;

export function isDistinctFileVersion(
  fileVersion: string | number | null | undefined,
  actionHash?: string | null,
): boolean {
  if (fileVersion === undefined || fileVersion === null) return false;
  const trimmed = String(fileVersion).trim();
  if (trimmed.length === 0) return false;
  if (actionHash && trimmed === actionHash.trim()) return false;
  if (ACTION_HASH_RE.test(trimmed)) return false;
  if (ISO_TIMESTAMP_RE.test(trimmed)) return false;
  return true;
}

function isLiveToolApproval(serverActionHash: string | null | undefined): boolean {
  return ACTION_HASH_RE.test(serverActionHash?.trim() ?? "");
}

export function extractApprovalEvidence(
  item: ItemOf<"approval_request">,
  opts: {
    readonly session?: {
      readonly purpose?: string;
      readonly title?: string | null;
      readonly provider?: string;
    } | null;
    readonly projectName?: string | null;
    readonly confirmedFileVersion?: string | number | null;
    readonly actionHash?: string | null;
    readonly disconnected?: boolean;
    readonly requireStrictEvidence?: boolean;
  } = {},
): ApprovalEvidenceSummary {
  const paths = (item.paths ?? []).map((p) => p.trim()).filter((p) => p.length > 0);
  const excerpts = extractToolInputExcerpts(item.toolInput);
  const toolInputRec =
    typeof item.toolInput === "object" && item.toolInput !== null && !Array.isArray(item.toolInput)
      ? (item.toolInput as Record<string, unknown>)
      : null;
  const actionHash =
    opts.actionHash?.trim() ||
    (toolInputRec ? readOptionalString(toolInputRec, ["actionHash", "action_hash"]) : null);
  const files: ApprovalFileEvidence[] = paths.map((path) => ({
    path,
    beforeExcerpt: excerpts.beforeExcerpt,
    afterExcerpt: excerpts.afterExcerpt,
    diffExcerpt: excerpts.diffExcerpt,
  }));

  const hasDocPath = paths.some((p) => DOC_PATH_RE.test(p));
  const hasCodeOrUiPath = paths.some((p) => UI_OR_CODE_PATH_RE.test(p));
  const scopeMismatchNotice =
    item.action === "outside_worktree"
      ? "작업 트리 외부 경로가 포함되어 적용 범위가 일반 프로젝트 파일과 다릅니다."
      : hasDocPath && hasCodeOrUiPath
        ? "문서 수정과 실제 화면·코드 수정이 함께 포함되어 있습니다. 각 파일 변경 범위를 확인하세요."
        : null;

  const requiresStrictEvidenceGate =
    Boolean(opts.requireStrictEvidence) ||
    item.action === "file_change" ||
    item.action === "outside_worktree";

  const hasDiffOrVerbatim = Boolean(
    excerpts.beforeExcerpt ||
      excerpts.afterExcerpt ||
      excerpts.diffExcerpt ||
      (item.command && item.command.trim().length > 0),
  );
  const hasVerifiableEvidence = requiresStrictEvidenceGate
    ? paths.length > 0 && hasDiffOrVerbatim
    : Boolean(
        paths.length > 0 ||
          hasDiffOrVerbatim ||
          item.url ||
          (item.reason && item.reason.trim().length > 0) ||
          item.toolInput !== undefined,
      );

  const hasConfirmedFileVersion =
    item.requestId.trim().length > 0 &&
    (!requiresStrictEvidenceGate || isDistinctFileVersion(opts.confirmedFileVersion, actionHash));

  let approvalBlockedReason: string | null = null;
  if (opts.disconnected) {
    approvalBlockedReason =
      "서버 연결이 끊겨 최신 상태를 확인할 수 없습니다. 재연결 후 다시 확인하세요.";
  } else if (requiresStrictEvidenceGate && !hasVerifiableEvidence) {
    approvalBlockedReason =
      "변경 파일 경로와 확인 가능한 변경 전후 원문이 없어 승인을 진행할 수 없습니다.";
  } else if (
    requiresStrictEvidenceGate &&
    !hasConfirmedFileVersion &&
    !isLiveToolApproval(opts.actionHash)
  ) {
    approvalBlockedReason =
      "최신 파일·요청 버전을 확인할 수 없어 승인을 차단했습니다 (actionHash는 파일 버전이 아닙니다).";
  }

  return {
    originalRequest: opts.session?.title?.trim() || opts.session?.purpose?.trim() || null,
    executor: opts.session?.provider?.trim() || null,
    projectName: opts.projectName?.trim() || null,
    files,
    scopeMismatchNotice,
    requiresStrictEvidenceGate,
    hasVerifiableEvidence,
    hasConfirmedFileVersion,
    actionHash,
    approvalBlockedReason,
  };
}

export function approvalPhaseLabel(phase: ApprovalLifecyclePhase): string {
  switch (phase) {
    case "received":
      return "접수";
    case "approved":
      return "승인";
    case "applied":
      return "적용 중";
    case "completed":
      return "완료 (run.done)";
    case "denied":
      return "거절됨";
    case "stale_resync":
      return "최신 상태 재조회 필요";
  }
}

export function ApprovalFileEvidenceList({
  files,
  initiallyExpanded = false,
}: {
  readonly files: readonly ApprovalFileEvidence[];
  readonly initiallyExpanded?: boolean;
}) {
  const [expandedPaths, setExpandedPaths] = useState<ReadonlySet<string>>(
    () => new Set(initiallyExpanded ? files.map((file) => file.path) : []),
  );

  if (files.length === 0) return null;

  const togglePath = (path: string) => {
    setExpandedPaths((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  return (
    <div data-testid="approval-file-evidence-list" className="flex flex-col gap-[var(--s1_5u)]">
      {files.map((file) => {
        const expanded = expandedPaths.has(file.path);
        const hasVerbatim = Boolean(file.beforeExcerpt || file.afterExcerpt || file.diffExcerpt);
        return (
          <div
            key={file.path}
            data-testid={`approval-file-row-${file.path}`}
            className="overflow-hidden rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))]"
          >
            <button
              type="button"
              aria-expanded={expanded}
              data-testid={`approval-file-toggle-${file.path}`}
              onClick={() => togglePath(file.path)}
              className="flex w-full items-center gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-left text-xs text-[var(--fg,var(--foreground))] hover:bg-[var(--s2,var(--accent))]/50 focus-visible:outline-2 focus-visible:outline-offset-[calc(-1*var(--border-thick))] focus-visible:outline-[var(--ring)]"
            >
              <FileText className="size-3.5 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
              <span className="min-w-0 flex-1 break-all font-mono text-2xs">{file.path}</span>
              <span
                data-testid={`approval-file-chevron-${file.path}`}
                className="mr-[var(--s3u)] shrink-0 text-[var(--fg3,var(--muted-foreground))]"
              >
                {expanded ? (
                  <ChevronDown className="size-3.5" aria-hidden="true" />
                ) : (
                  <ChevronRight className="size-3.5" aria-hidden="true" />
                )}
              </span>
            </button>
            {expanded ? (
              <div
                data-testid={`approval-file-body-${file.path}`}
                className="border-t border-[var(--line,var(--border))] px-[var(--s3u)] py-[var(--s2u)] text-2xs"
              >
                {hasVerbatim ? (
                  <div className="flex flex-col gap-[var(--s2u)]">
                    {file.beforeExcerpt ? (
                      <div>
                        <div className="mb-[var(--s1u)] font-semibold text-[var(--fg3,var(--muted-foreground))]">
                          변경 전 원문
                        </div>
                        <pre className="overflow-x-auto whitespace-pre-wrap break-all rounded border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s2u)] font-mono text-2xs">
                          {file.beforeExcerpt}
                        </pre>
                      </div>
                    ) : null}
                    {file.afterExcerpt ? (
                      <div>
                        <div className="mb-[var(--s1u)] font-semibold text-[var(--fg3,var(--muted-foreground))]">
                          변경 후 원문
                        </div>
                        <pre className="overflow-x-auto whitespace-pre-wrap break-all rounded border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s2u)] font-mono text-2xs">
                          {file.afterExcerpt}
                        </pre>
                      </div>
                    ) : null}
                    {file.diffExcerpt ? (
                      <div>
                        <div className="mb-[var(--s1u)] font-semibold text-[var(--fg3,var(--muted-foreground))]">
                          확인된 변경 diff
                        </div>
                        <pre className="overflow-x-auto whitespace-pre-wrap break-all rounded border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s2u)] font-mono text-2xs">
                          {file.diffExcerpt}
                        </pre>
                      </div>
                    ) : null}
                  </div>
                ) : (
                  <p className="text-[var(--fg3,var(--muted-foreground))]">
                    서버가 전달한 변경 전후 원문이 없습니다.
                  </p>
                )}
              </div>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}
