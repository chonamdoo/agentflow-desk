import type {
  InboxItem,
  ItemOf,
  SessionToolApprovalRecord,
  ToolApprovalTargetCell,
} from "@codeden/contracts";
import { ChevronDown, ChevronRight, FileText } from "lucide-react";
import { useState } from "react";
import {
  type ApprovalFileChange,
  isToolInput,
  readGivenArguments,
  readToolFileChanges,
  type ToolFileChanges,
} from "@/lib/approval-tool-changes";
import { formatVisibleApprovalText } from "@/lib/invisible-chars";
import { isUnknownTool } from "@/lib/tool-approvals";

export type ApprovalLifecyclePhase =
  | "received"
  | "approved"
  | "applied"
  | "completed"
  | "denied"
  | "stale_resync";

export interface ApprovalFileEvidence {
  readonly path: string;
  readonly changes: readonly ApprovalFileChange[];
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
  readonly hasUnusedArguments: boolean;
  readonly needsAllArguments: boolean;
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

const CELL_BLOCKED_REASON: Readonly<
  Record<Extract<ToolApprovalTargetCell, { status: "unavailable" }>["reason"], string>
> = {
  outside_workspace:
    "노트북 파일이 작업 폴더 밖에 있어 지워질 셀을 읽지 않았습니다. 내용을 확인할 수 없어 승인을 진행할 수 없습니다.",
  file_unreadable:
    "노트북 파일이 없거나 읽을 수 없어 지워질 셀을 확인할 수 없습니다. 승인을 진행할 수 없습니다.",
  cell_not_found:
    "노트북에서 이 셀을 찾지 못해 지워질 내용을 확인할 수 없습니다. 승인을 진행할 수 없습니다.",
  cell_too_large:
    "셀이 너무 커서 지워질 내용을 모두 보여 줄 수 없습니다. 승인을 진행할 수 없습니다.",
};

const NO_EVIDENCE_REASON =
  "변경 파일 경로와 확인 가능한 변경 전후 원문이 없어 승인을 진행할 수 없습니다.";
const NO_CONTENT_REASON =
  "이 수정 요청에는 파일에 쓸 내용이 없어 무엇이 바뀌는지 확인할 수 없습니다. 승인을 진행할 수 없습니다.";

const CELL_TYPE_NAMES: ReadonlyMap<string, string> = new Map([
  ["code", "코드"],
  ["markdown", "마크다운"],
  ["raw", "원문"],
]);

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
  record: Readonly<Record<string, unknown>>,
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

function readGenericChanges(toolInput: unknown): readonly ApprovalFileChange[] {
  if (!isToolInput(toolInput)) return [];
  const before = readOptionalString(toolInput, ["before", "old_string", "oldText", "original"]);
  const after = readOptionalString(toolInput, ["after", "new_string", "newText", "content"]);
  const diff = readOptionalString(toolInput, ["diff", "patch"]);
  if (!before && !after && !diff) return [];
  return [{ position: 1, before, after, diff, outcome: null, replacesAll: false }];
}

function listChangedFiles(
  toolChanges: ToolFileChanges | null,
  paths: readonly string[],
  genericChanges: readonly ApprovalFileChange[],
): readonly ApprovalFileEvidence[] {
  if (!toolChanges) return paths.map((path) => ({ path, changes: genericChanges }));
  return toolChanges.path ? [{ path: toolChanges.path, changes: toolChanges.changes }] : [];
}

const ACTION_HASH_RE = /^(?:sha256:)?[0-9a-f]{64}$/i;
const LIVE_ACTION_HASH_RE = /^[0-9a-f]{64}$/i;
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

function isLiveToolApproval(
  requestId: string,
  serverActionHash: string | null | undefined,
): boolean {
  return requestId.trim().length > 0 && LIVE_ACTION_HASH_RE.test(serverActionHash ?? "");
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
    readonly toolApproval?: SessionToolApprovalRecord;
    readonly disconnected?: boolean;
    readonly requireStrictEvidence?: boolean;
  } = {},
): ApprovalEvidenceSummary {
  const paths = (item.paths ?? []).map((p) => p.trim()).filter((p) => p.length > 0);
  const live = isLiveToolApproval(item.requestId, opts.actionHash);
  const actionHash =
    opts.actionHash?.trim() ||
    (isToolInput(item.toolInput)
      ? readOptionalString(item.toolInput, ["actionHash", "action_hash"])
      : null);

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

  const record = opts.toolApproval;
  const targetCell = record?.targetCell;
  const toolChanges =
    item.action === "file_change"
      ? readToolFileChanges(item.toolName, item.toolInput, targetCell)
      : null;
  const given =
    live && item.action === "file_change" && !toolChanges
      ? readGivenArguments(item.toolInput, record?.toolKind)
      : null;
  const genericChanges =
    given?.changes ??
    (live && requiresStrictEvidenceGate ? [] : readGenericChanges(item.toolInput));
  const files = listChangedFiles(toolChanges, paths, genericChanges);
  const hasCommand = Boolean(item.command?.trim());
  const hasDiffOrVerbatim =
    toolChanges?.complete ?? given?.complete ?? (genericChanges.length > 0 || hasCommand);
  const hasVerifiableEvidence = requiresStrictEvidenceGate
    ? files.length > 0 && hasDiffOrVerbatim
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
      toolChanges && targetCell?.status === "unavailable"
        ? CELL_BLOCKED_REASON[targetCell.reason]
        : given?.complete === false
          ? NO_CONTENT_REASON
          : NO_EVIDENCE_REASON;
  } else if (requiresStrictEvidenceGate && !hasConfirmedFileVersion && !live) {
    approvalBlockedReason =
      "최신 파일·요청 버전을 확인할 수 없어 승인을 차단했습니다 (actionHash는 파일 버전이 아닙니다).";
  }

  return {
    originalRequest: record
      ? (record.requestText ?? null)
      : opts.session?.title?.trim() || opts.session?.purpose?.trim() || null,
    executor: opts.session?.provider?.trim() || null,
    projectName: opts.projectName?.trim() || null,
    files,
    scopeMismatchNotice,
    requiresStrictEvidenceGate,
    hasVerifiableEvidence,
    hasConfirmedFileVersion,
    hasUnusedArguments: toolChanges?.hasUnusedFields ?? false,
    needsAllArguments: given !== null || (record !== undefined && isUnknownTool(record)),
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

function ChangeExcerpt({ label, text }: { readonly label: string; readonly text: string }) {
  return (
    <div>
      <div className="mb-[var(--s1u)] font-semibold text-[var(--fg3,var(--muted-foreground))]">
        {label}
      </div>
      <pre className="overflow-x-auto whitespace-pre-wrap break-all rounded border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s2u)] font-mono text-2xs">
        {text}
      </pre>
    </div>
  );
}

function removedNotice(before: string | null): string {
  if (before === null) return "지움 · 지워질 글을 확인하지 못했습니다.";
  return before === "" ? "지움 · 비어 있는 셀입니다." : "지움";
}

function cellNotice(change: ApprovalFileChange): string | null {
  if (change.cell?.status === "read") {
    return `지금 셀 종류: ${CELL_TYPE_NAMES.get(change.cell.cellType) ?? change.cell.cellType}`;
  }
  return change.cell && change.outcome === null
    ? "지금 셀을 확인하지 못해 바뀌기 전 글은 보여 줄 수 없습니다."
    : null;
}

function FileChangeView({
  change,
  total,
}: {
  readonly change: ApprovalFileChange;
  readonly total: number;
}) {
  const removed = change.outcome === "removed";
  const notice = cellNotice(change);
  return (
    <div data-testid="approval-file-change" className="flex flex-col gap-[var(--s2u)]">
      {total > 1 ? (
        <div className="font-semibold">
          {change.position} / {total}
        </div>
      ) : null}
      {change.replacesAll ? <p>파일 안의 같은 글을 모두 바꿉니다.</p> : null}
      {removed ? (
        <p
          data-testid="approval-file-change-removed"
          className="font-semibold text-[var(--failed,var(--status-failed))]"
        >
          {removedNotice(change.before)}
        </p>
      ) : null}
      {notice ? <p data-testid="approval-cell-notice">{notice}</p> : null}
      {change.before ? (
        <ChangeExcerpt
          label={removed ? "지워질 글" : "변경 전 원문"}
          text={formatVisibleApprovalText(change.before)}
        />
      ) : null}
      {change.after ? (
        <ChangeExcerpt
          label={change.outcome === "blank" ? "변경 후 원문 (공백만 남음)" : "변경 후 원문"}
          text={formatVisibleApprovalText(change.after)}
        />
      ) : null}
      {change.outcome === "empty" ? (
        <p data-testid="approval-file-change-empty">
          빈 파일을 만들어요. 같은 이름의 파일이 이미 있으면 그 내용이 모두 지워져요.
        </p>
      ) : null}
      {change.lacksDestination ? (
        <p data-testid="approval-move-destination-missing" className="font-semibold">
          옮길 곳이 어디인지 확인하지 못했습니다. 파일 경로와 요청 인수를 확인하세요.
        </p>
      ) : null}
      {change.given?.map((argument) => (
        <ChangeExcerpt
          key={argument.name}
          label={
            argument.text === ""
              ? `${formatVisibleApprovalText(argument.name)} (비어 있음)`
              : formatVisibleApprovalText(argument.name)
          }
          text={formatVisibleApprovalText(argument.text)}
        />
      ))}
      {change.diff ? (
        <ChangeExcerpt label="확인된 변경 diff" text={formatVisibleApprovalText(change.diff)} />
      ) : null}
    </div>
  );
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
              <span className="min-w-0 flex-1 break-all font-mono text-2xs">
                {formatVisibleApprovalText(file.path)}
              </span>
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
                {file.changes.length > 0 ? (
                  <div className="flex flex-col gap-[var(--s3u)]">
                    {file.changes.map((change) => (
                      <FileChangeView
                        key={change.position}
                        change={change}
                        total={file.changes.length}
                      />
                    ))}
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
