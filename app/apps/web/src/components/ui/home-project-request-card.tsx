import { useRouter } from "@tanstack/react-router";
import { AlertCircle, CheckCircle2, ExternalLink, Loader2, Send, X } from "lucide-react";
import { type MouseEvent, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { CoreChoiceSurface } from "@/components/ui/core-choice-surface";
import type { HomeProjectCandidate, HomeProjectChoiceSurface } from "@/lib/api/feature-apis";
import { resolveHomeProjectChoiceSurface } from "@/lib/home-project-choice";
import { useI18n } from "@/lib/i18n";
import {
  isClientDisconnected,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "@/lib/offline-guard";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";

export interface HomeProjectTargetOption {
  id: string;
  name: string;
  createdAt?: string;
}

export interface ParsedHomeProjectDirective {
  projectName: string;
  content: string;
}

export type HomeProjectRequestUiState =
  | { phase: "idle" }
  | { phase: "sending"; targetLabel: string; content: string }
  | {
      phase: "ambiguous";
      bindingId: string;
      reason: string;
      content: string;
      candidates: HomeProjectCandidate[];
      a2ui?: HomeProjectChoiceSurface;
      error: string | null;
      errorFailedAt?: string | null;
    }
  | {
      phase: "delivered";
      bindingId: string;
      homeMessageId?: string;
      projectId: string;
      projectName: string;
      sessionId: string;
      provenance?: string | null;
      deliveredAt?: string;
      content: string;
    }
  | {
      phase: "error";
      targetLabel: string;
      projectId?: string | null;
      content: string;
      message: string;
      errorCode?: string | null;
      failedAt?: string;
      canRetry?: boolean;
    };

const DEFAULT_PROJECT_ROLE_LABEL = "프로젝트 담당자";

interface ConfirmingSelection {
  readonly bindingId: string;
  readonly candidate: HomeProjectCandidate;
}

function formatHomeTargetLabel(label: string): string {
  const trimmed = label.trim();
  if (!trimmed || trimmed === DEFAULT_PROJECT_ROLE_LABEL) {
    return DEFAULT_PROJECT_ROLE_LABEL;
  }
  if (trimmed.endsWith(DEFAULT_PROJECT_ROLE_LABEL)) {
    return trimmed;
  }
  return `${trimmed} ${DEFAULT_PROJECT_ROLE_LABEL}`;
}

function formatHomeProvenanceLabel(provenance?: string | null): string {
  switch (provenance?.trim().toLowerCase()) {
    case "user":
      return "사용자 (홈 직접 요청)";
    case "transition_notice":
      return "작업 상태 전환 알림";
    case "relay":
      return "홈에서 전달";
    case "system":
      return "시스템";
    case "orchestrator":
      return "홈에서 전달";
    case "pm":
      return "프로젝트 담당자";
    case "scheduler":
      return "자동화";
    default:
      return provenance?.trim() ? provenance.trim() : "미확인";
  }
}

function isSafePathSegment(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed || trimmed !== value || trimmed === "." || trimmed === "..") {
    return false;
  }
  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f || trimmed[i] === "/" || trimmed[i] === "\\") {
      return false;
    }
  }
  return true;
}

function isPrimaryUnmodifiedClick(event: MouseEvent<HTMLAnchorElement>): boolean {
  return event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;
}

function formatHomeTimestamp(iso?: string | null): string {
  if (!iso) return "";
  const parsed = new Date(iso);
  if (Number.isNaN(parsed.getTime())) return iso;
  const hh = String(parsed.getHours()).padStart(2, "0");
  const mm = String(parsed.getMinutes()).padStart(2, "0");
  const ss = String(parsed.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

export function parseHomeProjectDirective(text: string): ParsedHomeProjectDirective | null {
  const trimmed = text.trim();
  const commandMatch = trimmed.match(/^\/(?:pm|project)\s+([\s\S]+)$/);
  if (!commandMatch?.[1]) return null;
  const rest = commandMatch[1].trim();
  if (!rest) return null;
  if (rest.startsWith('"') || rest.startsWith("'")) {
    const quote = rest.charAt(0);
    const endQuote = rest.indexOf(quote, 1);
    if (endQuote <= 1) return null;
    const projectName = rest.slice(1, endQuote).trim();
    const content = rest.slice(endQuote + 1).trim();
    if (!projectName || !content) return null;
    return { projectName, content };
  }
  const splitIdx = rest.search(/\s/);
  if (splitIdx <= 0) return null;
  const projectName = rest.slice(0, splitIdx).trim();
  const content = rest.slice(splitIdx + 1).trim();
  if (!projectName || !content) return null;
  return { projectName, content };
}

export function homeProjectAmbiguityMessage(reason: string): string {
  switch (reason) {
    case "multiple_matches":
      return "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요.";
    case "released_name":
      return "이미 정리된 프로젝트 이름이에요. 활성 프로젝트 중에서 선택해 주세요.";
    default:
      return "일치하는 프로젝트를 찾지 못했어요. 요청을 전달할 프로젝트를 아래에서 선택해 주세요.";
  }
}

export function HomeProjectTargetPicker({
  projects,
  selectedProjectId,
  disabled = false,
  onSelect,
}: {
  projects: HomeProjectTargetOption[];
  selectedProjectId: string | null;
  disabled?: boolean;
  onSelect: (projectId: string | null) => void;
}) {
  const { t } = useI18n();
  const locked = useConnectionStore(draftsLocked);
  if (projects.length === 0 && !selectedProjectId) return null;
  const selected = selectedProjectId
    ? (projects.find((p) => p.id === selectedProjectId) ?? null)
    : null;
  const isDisabled = disabled || locked;
  const placeholderLabel = t("home.targetSelectPlaceholder");
  const reselectLabel = t("home.targetReselect");
  const visibleLabel = selected?.name ?? (selectedProjectId ? reselectLabel : placeholderLabel);
  return (
    <div
      className="home-target"
      data-selected={Boolean(selectedProjectId)}
      data-testid="home-project-target-picker"
    >
      <label
        className="home-target-control"
        data-disabled={isDisabled ? "true" : undefined}
        data-touch-target="true"
      >
        <span
          aria-hidden="true"
          className="home-target-label"
          data-testid="home-project-target-label"
        >
          {visibleLabel}
        </span>
        <select
          aria-label={t("home.targetSelectAria")}
          data-testid="home-project-target-select"
          value={selectedProjectId ?? ""}
          disabled={isDisabled}
          onChange={(e) => onSelect(e.target.value || null)}
          title={visibleLabel}
          className="home-target-select appearance-none"
        >
          <option value="">{placeholderLabel}</option>
          {selectedProjectId && !selected && (
            <option value={selectedProjectId} disabled>
              {reselectLabel}
            </option>
          )}
          {projects.map((project) => (
            <option key={project.id} value={project.id}>
              {project.name} · 프로젝트 담당자
            </option>
          ))}
        </select>
      </label>
      {selectedProjectId ? (
        <button
          type="button"
          aria-label={t("home.targetClearAria")}
          data-testid="home-project-target-clear"
          data-touch-target="true"
          disabled={isDisabled}
          onClick={() => onSelect(null)}
          className="home-target-clear"
        >
          <X className="size-3.5" aria-hidden="true" />
        </button>
      ) : null}
    </div>
  );
}

export function HomeProjectRequestCard({
  state,
  isLocked = false,
  onConfirmCandidate,
  onDismiss,
  onOpenSession,
}: {
  state: HomeProjectRequestUiState;
  isLocked?: boolean;
  onConfirmCandidate: (candidate: HomeProjectCandidate) => Promise<void>;
  onDismiss: () => void;
  onOpenSession?: (projectId: string, sessionId: string) => void;
}) {
  const router = useRouter({ warn: false });
  const { lang } = useI18n();
  const epoch = useComposerDraftAuthEpoch();
  const authLocked = useConnectionStore(draftsLocked);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const inFlightRef = useRef<ConfirmingSelection | null>(null);
  const [confirming, setConfirming] = useState<ConfirmingSelection | null>(null);
  const ambiguousA2Ui = state.phase === "ambiguous" ? state.a2ui : undefined;
  const ambiguousCandidates = state.phase === "ambiguous" ? state.candidates : undefined;
  const resolvedSurface = useMemo(
    () =>
      ambiguousA2Ui !== undefined && ambiguousCandidates
        ? resolveHomeProjectChoiceSurface(ambiguousA2Ui, ambiguousCandidates)
        : null,
    [ambiguousA2Ui, ambiguousCandidates],
  );

  if (authLocked || state.phase === "idle") return null;

  const canAct = () =>
    epoch === getComposerDraftAuthEpoch() && !draftsLocked(useConnectionStore.getState());

  if (state.phase === "sending") {
    return (
      <div
        className="mx-auto w-full max-w-[46rem] shrink-0 border-t border-[var(--line,var(--border))] bg-[var(--bg,var(--background))] px-[var(--s3u)] pt-[var(--s2_5u)] pb-[var(--s2_5u)] sm:border-t-0 sm:bg-transparent sm:px-[var(--s6u)] sm:pt-0"
        data-testid="home-project-request-sending"
        role="status"
      >
        <div className="flex items-start gap-2.5 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5 shadow-[var(--lift-1)]">
          <Loader2 className="mt-0.5 size-4 shrink-0 animate-spin text-[var(--running,var(--status-running))]" />
          <div className="min-w-0 flex-1 space-y-0.5">
            <div className="flex flex-wrap items-center gap-[var(--s1_5u)] text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))]">
              <span>{formatHomeTargetLabel(state.targetLabel)}에게 요청 전달 중</span>
            </div>
            <p className="truncate text-2xs text-[var(--fg3,var(--muted-foreground))]">
              {state.content}
            </p>
          </div>
        </div>
      </div>
    );
  }

  if (state.phase === "ambiguous") {
    const activeBindingId = state.bindingId;
    const hasSurface = state.a2ui !== undefined;
    const busy =
      confirming !== null &&
      confirming.bindingId === activeBindingId &&
      state.candidates.some(
        (c) =>
          c.projectId === confirming.candidate.projectId &&
          c.targetEpoch === confirming.candidate.targetEpoch,
      );
    const locked = isLocked || viewOnly;
    const surfaceOffline = resolvedSurface !== null && disconnected;
    const legacyDisabled = busy || locked;
    const surfaceDisabled = busy || locked || disconnected;
    const errorMessage = surfaceOffline ? offlineActionErrorMessage(lang) : state.error;
    const errorFailedAt = surfaceOffline ? null : state.errorFailedAt;
    const handleCandidateClick = async (candidate: HomeProjectCandidate) => {
      const connection = useConnectionStore.getState();
      if (
        !canAct() ||
        isLocked ||
        connection.viewOnly ||
        connection.hostMode !== "normal" ||
        (inFlightRef.current !== null && inFlightRef.current.bindingId === activeBindingId)
      ) {
        return;
      }
      const selection: ConfirmingSelection = { bindingId: activeBindingId, candidate };
      inFlightRef.current = selection;
      setConfirming(selection);
      try {
        await onConfirmCandidate(candidate);
      } finally {
        if (inFlightRef.current === selection) {
          inFlightRef.current = null;
          setConfirming(null);
        }
      }
    };
    const handleSurfaceOptionConfirm = (optionId: string) => {
      if (!resolvedSurface || isClientDisconnected()) return;
      const candidate = resolvedSurface.candidatesByOptionId.get(optionId);
      if (!candidate) return;
      void handleCandidateClick(candidate);
    };
    return (
      <section
        className="mx-auto w-full max-w-[46rem] shrink-0 border-t border-[var(--line,var(--border))] bg-[var(--bg,var(--background))] px-[var(--s3u)] pt-[var(--s2_5u)] pb-[var(--s2_5u)] sm:border-t-0 sm:bg-transparent sm:px-[var(--s6u)] sm:pt-0"
        data-testid="home-project-ambiguity-card"
        aria-label="프로젝트 선택 확인"
      >
        <div className="space-y-2.5 rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_42%,transparent)] bg-[var(--s1,var(--card))] px-4 py-3 shadow-[var(--lift-1)]">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex flex-wrap items-center gap-2">
                <span
                  className="inline-flex shrink-0 items-center rounded-full px-2 py-0.5 text-3xs font-semibold"
                  style={{
                    color: "var(--needs, var(--status-waiting))",
                    background:
                      "color-mix(in oklch, var(--needs, var(--status-waiting)) 14%, transparent)",
                  }}
                >
                  프로젝트 선택 필요
                </span>
                <span className="truncate text-2xs text-[var(--fg3,var(--muted-foreground))]">
                  {state.content}
                </span>
              </div>
              {!resolvedSurface ? (
                <p className="text-xs leading-relaxed text-[var(--fg,var(--foreground))]">
                  {homeProjectAmbiguityMessage(state.reason)}
                </p>
              ) : null}
            </div>
            <button
              type="button"
              aria-label="선택 취소"
              disabled={busy}
              onClick={onDismiss}
              className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-[var(--fg3,var(--muted-foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] hover:text-[var(--fg,var(--foreground))] disabled:opacity-50"
            >
              <X className="size-3.5" />
            </button>
          </div>

          {hasSurface ? (
            resolvedSurface ? (
              <div data-testid="home-project-ambiguity-surface">
                <CoreChoiceSurface
                  key={activeBindingId}
                  indexedSurface={resolvedSurface.indexed}
                  selectable={!surfaceDisabled}
                  pending={busy && !disconnected}
                  submitted={false}
                  error={false}
                  strictSurface
                  onConfirmOptionId={handleSurfaceOptionConfirm}
                />
              </div>
            ) : (
              <div
                role="alert"
                data-testid="home-project-ambiguity-surface-error"
                className="flex items-center gap-[var(--s2u)] text-2xs text-[var(--failed,var(--destructive))]"
              >
                <AlertCircle className="size-3.5 shrink-0" />
                <span>프로젝트 선택 화면을 불러오지 못했어요. 요청을 다시 보내 주세요.</span>
              </div>
            )
          ) : state.candidates.length > 0 ? (
            <div className="flex flex-wrap gap-2" data-testid="home-project-ambiguity-candidates">
              {state.candidates.map((candidate) => {
                const isSelected =
                  busy &&
                  confirming?.candidate.projectId === candidate.projectId &&
                  confirming?.candidate.targetEpoch === candidate.targetEpoch;
                return (
                  <Button
                    key={`${candidate.projectId}:${candidate.targetEpoch}`}
                    type="button"
                    size="sm"
                    variant="secondary"
                    disabled={legacyDisabled}
                    data-testid={`home-project-candidate-${candidate.projectId}`}
                    onClick={() => void handleCandidateClick(candidate)}
                    className="h-8 gap-1.5 rounded-[var(--r-md,9px)] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] px-3 text-xs font-medium text-[var(--fg,var(--foreground))] hover:bg-[var(--s3,var(--accent))]"
                  >
                    {isSelected ? (
                      <Loader2 className="size-3.5 animate-spin" />
                    ) : (
                      <Send className="size-3" />
                    )}
                    <span>{candidate.projectName}</span>
                  </Button>
                );
              })}
            </div>
          ) : (
            <p className="text-2xs text-[var(--fg3,var(--muted-foreground))]">
              선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.
            </p>
          )}

          {errorMessage ? (
            <div
              role="alert"
              data-testid="home-project-ambiguity-error"
              data-failed-at={errorFailedAt ?? ""}
              className="flex flex-wrap items-center gap-[var(--s2u)] text-2xs text-[var(--failed,var(--destructive))]"
            >
              <AlertCircle className="size-3.5 shrink-0" />
              <span>{errorMessage}</span>
              {errorFailedAt ? (
                <time
                  dateTime={errorFailedAt}
                  data-testid="home-project-ambiguity-error-time"
                  className="font-mono text-3xs text-[var(--fg3,var(--muted-foreground))]"
                >
                  실패 시각 {formatHomeTimestamp(errorFailedAt)}
                </time>
              ) : null}
            </div>
          ) : null}
        </div>
      </section>
    );
  }

  if (state.phase === "delivered") {
    const hasSafeSessionId = isSafePathSegment(state.sessionId);
    const hasSafeProjectId = isSafePathSegment(state.projectId);
    const sessionHref = hasSafeSessionId
      ? `/sessions/${encodeURIComponent(state.sessionId)}`
      : null;
    const pmHref = hasSafeProjectId ? `/projects/${encodeURIComponent(state.projectId)}/pm` : null;
    const handleProjectLinkClick = (event: MouseEvent<HTMLAnchorElement>) => {
      if (!canAct()) return event.preventDefault();
      if (!router || !hasSafeProjectId || !isPrimaryUnmodifiedClick(event)) return;
      event.preventDefault();
      void router.navigate({
        to: "/projects/$projectId/pm",
        params: { projectId: state.projectId },
      });
    };
    const handleSessionLinkClick = (event: MouseEvent<HTMLAnchorElement>) => {
      if (!canAct()) return event.preventDefault();
      if (!router || !hasSafeSessionId || !isPrimaryUnmodifiedClick(event)) return;
      event.preventDefault();
      void router.navigate({
        to: "/sessions/$sessionId",
        params: { sessionId: state.sessionId },
      });
    };
    return (
      <div
        className="mx-auto w-full max-w-[46rem] shrink-0 border-t border-[var(--line,var(--border))] bg-[var(--bg,var(--background))] px-[var(--s3u)] pt-[var(--s2_5u)] pb-[var(--s2_5u)] sm:border-t-0 sm:bg-transparent sm:px-[var(--s6u)] sm:pt-0"
        data-testid="home-project-request-delivered"
        data-project-id={state.projectId}
        data-session-id={state.sessionId}
        data-binding-id={state.bindingId}
        data-provenance={state.provenance ?? "unknown"}
        role="status"
      >
        <div className="flex items-start justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--done,var(--status-done))_36%,transparent)] bg-[var(--s1,var(--card))] px-[var(--s3_5u)] py-[var(--s2_5u)] shadow-[var(--lift-1)]">
          <div className="flex min-w-0 flex-1 items-start gap-[var(--s2u)]">
            <CheckCircle2 className="mt-[var(--s0_5u)] size-4 shrink-0 text-[var(--done,var(--status-done))]" />
            <div className="min-w-0 flex-1 space-y-[var(--s1u)]">
              <div className="flex flex-wrap items-center justify-between gap-x-[var(--s2u)] gap-y-[var(--s1u)]">
                <div className="min-w-0 text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))]">
                  <span>{formatHomeTargetLabel(state.projectName)}에게 요청을 전달했어요</span>
                </div>
                {onOpenSession && hasSafeProjectId && hasSafeSessionId ? (
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid="home-project-evidence-link"
                    data-project-id={state.projectId}
                    data-session-id={state.sessionId}
                    data-binding-id={state.bindingId}
                    onClick={() => {
                      if (canAct()) onOpenSession(state.projectId, state.sessionId);
                    }}
                    className="h-[var(--sz-control-sm)] shrink-0 px-[var(--s2_5u)] text-[length:var(--t-2xs)] text-[var(--fg2,var(--foreground))]"
                  >
                    담당자 대화 보기
                  </Button>
                ) : sessionHref ? (
                  <a
                    href={sessionHref}
                    onClick={handleSessionLinkClick}
                    data-testid="home-project-evidence-link"
                    data-project-id={state.projectId}
                    data-session-id={state.sessionId}
                    data-binding-id={state.bindingId}
                    className="inline-flex h-[var(--sz-control-sm)] shrink-0 items-center gap-[var(--s1u)] rounded-[var(--r-md)] px-[var(--s2u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg2,var(--foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] hover:text-[var(--fg,var(--foreground))]"
                  >
                    <span>담당자 대화 보기</span>
                    <ExternalLink className="size-3" />
                  </a>
                ) : null}
              </div>
              <p className="truncate text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]">
                {state.content}
              </p>
              <div className="flex flex-wrap items-center gap-[var(--s1_5u)] text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
                {pmHref ? (
                  <a
                    href={pmHref}
                    onClick={handleProjectLinkClick}
                    data-testid="home-project-delivered-project"
                    data-project-id={state.projectId}
                    className="inline-flex max-w-full items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-[var(--s2u)] py-[var(--s0_5u)] font-medium text-[var(--fg2,var(--foreground))] hover:underline"
                  >
                    <span className="truncate">
                      수신: {formatHomeTargetLabel(state.projectName)}
                    </span>
                  </a>
                ) : (
                  <span
                    data-testid="home-project-delivered-project"
                    data-project-id={state.projectId}
                    className="inline-flex max-w-full items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-[var(--s2u)] py-[var(--s0_5u)] font-medium text-[var(--fg2,var(--foreground))]"
                  >
                    <span className="truncate">
                      수신: {formatHomeTargetLabel(state.projectName)}
                    </span>
                  </span>
                )}
                <span
                  data-testid="home-project-delivered-provenance"
                  data-provenance={state.provenance ?? "unknown"}
                  className="inline-flex max-w-full items-center rounded-[var(--r-pill)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-[var(--s2u)] py-[var(--s0_5u)]"
                >
                  발신: {formatHomeProvenanceLabel(state.provenance)}
                </span>
                {state.deliveredAt ? (
                  <time
                    dateTime={state.deliveredAt}
                    data-testid="home-project-delivered-time"
                    className="font-mono"
                  >
                    전달 {formatHomeTimestamp(state.deliveredAt)}
                  </time>
                ) : null}
              </div>
            </div>
          </div>
          <button
            type="button"
            aria-label="결과 닫기"
            onClick={onDismiss}
            className="inline-flex size-6 shrink-0 items-center justify-center rounded-[var(--r-sm)] text-[var(--fg3,var(--muted-foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] hover:text-[var(--fg,var(--foreground))]"
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>
    );
  }

  return (
    <div
      className="mx-auto w-full max-w-[46rem] shrink-0 border-t border-[var(--line,var(--border))] bg-[var(--bg,var(--background))] px-[var(--s3u)] pt-[var(--s2_5u)] pb-[var(--s2_5u)] sm:border-t-0 sm:bg-transparent sm:px-[var(--s6u)] sm:pt-0"
      data-testid="home-project-request-error"
      data-error-code={state.errorCode ?? ""}
      data-failed-at={state.failedAt ?? ""}
      role="alert"
    >
      <div className="flex items-start justify-between gap-[var(--s3u)] rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--failed,var(--destructive))_38%,transparent)] bg-[var(--s1,var(--card))] px-3.5 py-2.5 shadow-[var(--lift-1)]">
        <div className="flex min-w-0 flex-1 items-start gap-[var(--s2u)]">
          <AlertCircle className="mt-0.5 size-4 shrink-0 text-[var(--failed,var(--destructive))]" />
          <div className="min-w-0 flex-1 space-y-[var(--s1u)]">
            <div className="flex flex-wrap items-center gap-[var(--s2u)] text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))]">
              <span>{formatHomeTargetLabel(state.targetLabel)} 요청을 전달하지 못했어요</span>
              {state.failedAt ? (
                <time
                  dateTime={state.failedAt}
                  data-testid="home-project-error-time"
                  className="font-mono text-3xs font-normal text-[var(--fg3,var(--muted-foreground))]"
                >
                  실패 시각 {formatHomeTimestamp(state.failedAt)}
                </time>
              ) : null}
            </div>
            <p className="text-2xs text-[var(--fg3,var(--muted-foreground))]">{state.message}</p>
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-[var(--s1u)]">
          <button
            type="button"
            aria-label="오류 닫기"
            onClick={onDismiss}
            className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-[var(--fg3,var(--muted-foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] hover:text-[var(--fg,var(--foreground))]"
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
}
