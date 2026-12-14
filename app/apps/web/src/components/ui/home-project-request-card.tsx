import { AlertCircle, CheckCircle2, FolderKanban, Loader2, Send, X } from "lucide-react";
import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import type { HomeProjectCandidate } from "@/lib/api/feature-apis";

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
      error: string | null;
    }
  | {
      phase: "delivered";
      bindingId: string;
      projectId: string;
      projectName: string;
      sessionId: string;
      content: string;
    }
  | {
      phase: "error";
      targetLabel: string;
      content: string;
      message: string;
    };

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
  if (projects.length === 0 && !selectedProjectId) return null;
  const selected = selectedProjectId
    ? (projects.find((p) => p.id === selectedProjectId) ?? null)
    : null;
  return (
    <div className="inline-flex items-center gap-1.5" data-testid="home-project-target-picker">
      <label className="inline-flex items-center gap-1.5 rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2.5 py-0.5 text-2xs font-medium text-[var(--fg2,var(--foreground))]">
        <FolderKanban className="size-3 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
        <select
          aria-label="프로젝트 대상 선택"
          data-testid="home-project-target-select"
          value={selectedProjectId ?? ""}
          disabled={disabled}
          onChange={(e) => onSelect(e.target.value || null)}
          className="max-w-44 cursor-pointer bg-transparent text-2xs font-medium text-[var(--fg,var(--foreground))] outline-none disabled:cursor-not-allowed disabled:opacity-60"
        >
          <option value="">홈 전체</option>
          {selectedProjectId && !selected && (
            <option value={selectedProjectId} disabled>
              프로젝트 다시 선택
            </option>
          )}
          {projects.map((project) => (
            <option key={project.id} value={project.id}>
              {project.name} · PM 직접 요청
            </option>
          ))}
        </select>
      </label>
      {selectedProjectId ? (
        <button
          type="button"
          aria-label="프로젝트 지정 해제"
          data-testid="home-project-target-clear"
          disabled={disabled}
          onClick={() => onSelect(null)}
          className="inline-flex size-5 items-center justify-center rounded-full text-[var(--fg3,var(--muted-foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] hover:text-[var(--fg,var(--foreground))] disabled:opacity-50"
        >
          <X className="size-3" />
        </button>
      ) : null}
    </div>
  );
}

export function HomeProjectRequestCard({
  state,
  onConfirmCandidate,
  onDismiss,
  onOpenSession,
}: {
  state: HomeProjectRequestUiState;
  onConfirmCandidate: (candidate: HomeProjectCandidate) => Promise<void>;
  onDismiss: () => void;
  onOpenSession?: (projectId: string, sessionId: string) => void;
}) {
  const inFlightRef = useRef(false);
  const [confirmingProjectId, setConfirmingProjectId] = useState<string | null>(null);

  if (state.phase === "idle") return null;

  const handleCandidateClick = async (candidate: HomeProjectCandidate) => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    setConfirmingProjectId(candidate.projectId);
    try {
      await onConfirmCandidate(candidate);
    } finally {
      inFlightRef.current = false;
      setConfirmingProjectId(null);
    }
  };

  if (state.phase === "sending") {
    return (
      <div
        className="mx-auto w-full max-w-[46rem] px-3 pb-2.5 sm:px-6"
        data-testid="home-project-request-sending"
        role="status"
      >
        <div className="flex items-start gap-2.5 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5 shadow-[var(--lift-1)]">
          <Loader2 className="mt-0.5 size-4 shrink-0 animate-spin text-[var(--running,var(--status-running))]" />
          <div className="min-w-0 flex-1 space-y-0.5">
            <div className="flex flex-wrap items-center gap-1.5 text-xs font-semibold text-[var(--fg,var(--foreground))]">
              <span>{state.targetLabel} PM에게 요청 전달 중</span>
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
    const busy = confirmingProjectId !== null;
    return (
      <section
        className="mx-auto w-full max-w-[46rem] px-3 pb-2.5 sm:px-6"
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
              <p className="text-xs leading-relaxed text-[var(--fg,var(--foreground))]">
                {homeProjectAmbiguityMessage(state.reason)}
              </p>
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

          {state.candidates.length > 0 ? (
            <div className="flex flex-wrap gap-2" data-testid="home-project-ambiguity-candidates">
              {state.candidates.map((candidate) => {
                const isSelected = confirmingProjectId === candidate.projectId;
                return (
                  <Button
                    key={`${candidate.projectId}:${candidate.targetEpoch}`}
                    type="button"
                    size="sm"
                    variant="secondary"
                    disabled={busy}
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

          {state.error ? (
            <p
              role="alert"
              data-testid="home-project-ambiguity-error"
              className="flex items-center gap-1.5 text-2xs text-[var(--failed,var(--destructive))]"
            >
              <AlertCircle className="size-3.5 shrink-0" />
              <span>{state.error}</span>
            </p>
          ) : null}
        </div>
      </section>
    );
  }

  if (state.phase === "delivered") {
    return (
      <div
        className="mx-auto w-full max-w-[46rem] px-3 pb-2.5 sm:px-6"
        data-testid="home-project-request-delivered"
        role="status"
      >
        <div className="flex items-start justify-between gap-3 rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--done,var(--status-done))_36%,transparent)] bg-[var(--s1,var(--card))] px-3.5 py-2.5 shadow-[var(--lift-1)]">
          <div className="flex min-w-0 flex-1 items-start gap-2.5">
            <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-[var(--done,var(--status-done))]" />
            <div className="min-w-0 flex-1 space-y-0.5">
              <div className="flex flex-wrap items-center gap-1.5 text-xs font-semibold text-[var(--fg,var(--foreground))]">
                <span>{state.projectName} PM에게 요청을 전달했어요</span>
              </div>
              <p className="truncate text-2xs text-[var(--fg3,var(--muted-foreground))]">
                {state.content}
              </p>
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {onOpenSession ? (
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={() => onOpenSession(state.projectId, state.sessionId)}
                className="h-7 px-2.5 text-2xs text-[var(--fg2,var(--foreground))]"
              >
                PM 대화 보기
              </Button>
            ) : null}
            <button
              type="button"
              aria-label="결과 닫기"
              onClick={onDismiss}
              className="inline-flex size-6 items-center justify-center rounded-md text-[var(--fg3,var(--muted-foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] hover:text-[var(--fg,var(--foreground))]"
            >
              <X className="size-3.5" />
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div
      className="mx-auto w-full max-w-[46rem] px-3 pb-2.5 sm:px-6"
      data-testid="home-project-request-error"
      role="alert"
    >
      <div className="flex items-start justify-between gap-3 rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--failed,var(--destructive))_38%,transparent)] bg-[var(--s1,var(--card))] px-3.5 py-2.5 shadow-[var(--lift-1)]">
        <div className="flex min-w-0 flex-1 items-start gap-2.5">
          <AlertCircle className="mt-0.5 size-4 shrink-0 text-[var(--failed,var(--destructive))]" />
          <div className="min-w-0 flex-1 space-y-0.5">
            <div className="text-xs font-semibold text-[var(--fg,var(--foreground))]">
              {state.targetLabel} 요청을 전달하지 못했어요
            </div>
            <p className="text-2xs text-[var(--fg3,var(--muted-foreground))]">{state.message}</p>
          </div>
        </div>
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
  );
}
