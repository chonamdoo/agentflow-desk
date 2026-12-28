import type { ProviderInfo } from "@codeden/contracts";
import { cn } from "cn";
import {
  AlertTriangle,
  CheckCircle2,
  FileText,
  Lock,
  RotateCcw,
  ShieldAlert,
  Square,
} from "lucide-react";
import { type ChangeEvent, useMemo, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { ComposerBox } from "../composer/composer-box";
import { ComposerAttachButton, ComposerSubmitButton } from "../composer/composer-frame";
import { ModelPicker } from "../composer/model-picker/model-picker";
import { Button } from "../ui/button";

export type StudioCategory =
  | "shorts"
  | "longform"
  | "blog_cardnews"
  | "sns_marketing"
  | "research_ops"
  | "development"
  | "custom";

export type StudioPaletteKey =
  | "sunset"
  | "ocean"
  | "forest"
  | "berry"
  | "slate"
  | "violet"
  | "stone";

export type StudioSessionStatus =
  | "idle"
  | "not_executed"
  | "running"
  | "needs_review"
  | "stopped"
  | "failed";

export type StudioEffortLevel = "low" | "medium" | "high";

export type VerificationStatus = "verified" | "unverified" | "recheck_requested";

export type StudioSignOffDecision = "approved" | "recheck_requested";

export interface StudioSignOffPayload {
  decision: StudioSignOffDecision;
  reviewer: string;
  note?: string;
  expectedSha256: string;
  confirmedHuman: true;
}

export interface StudioSignOffEntry {
  decision: StudioSignOffDecision;
  reviewer: string;
  note?: string;
  artifactSha256: string;
  signedAt: string;
  confirmedHuman: true;
}

export interface StudioVisualEvidenceItem {
  id: string;
  filename: string;
  mimeType: string;
  sizeBytes: number;
  sha256: string;
  src: string;
  caption?: string;
  timestampLabel?: string;
  gridPosition?: number;
  createdAt: string;
}

export interface StudioDeliverableItem {
  id: string;
  studioId: string;
  sessionId?: string;
  filename: string;
  kind: string;
  mimeType: string;
  sizeBytes: number;
  sha256: string;
  verificationStatus: VerificationStatus;
  verified: boolean;
  unverifiedReason: string | null;
  signOffHistory: StudioSignOffEntry[];
  createdAt: string;
  updatedAt: string;
}

export interface StudioSessionItem {
  id: string;
  studioId: string;
  title: string;
  status: StudioSessionStatus;
  model: string;
  provider: string;
  effort: StudioEffortLevel;
  contextUsedPct?: number | null;
  activeCount: number;
  updatedAt: string;
}

export interface StudioModelOption {
  id: string;
  label: string;
  provider: string;
}

export interface StudioSessionViewProps {
  studioName: string;
  session: StudioSessionItem;
  evidence: readonly StudioVisualEvidenceItem[];
  deliverables: readonly StudioDeliverableItem[];
  availableModels?: readonly StudioModelOption[];
  defaultReviewer?: string;
  readOnly?: boolean;
  allowRecheck?: boolean;
  onSendMessage?: (payload: { text: string; model: string; effort: StudioEffortLevel }) => void;
  onStopSession?: (sessionId: string) => void;
  onAttachImage?: (file: File) => void;
  onSignOff?: (artifactId: string, payload: StudioSignOffPayload) => void | Promise<void>;
  onSelectDeliverable?: (artifact: StudioDeliverableItem) => void;
}

const ALLOWED_IMAGE_MIMES = new Set(["image/png", "image/jpeg", "image/webp"]);
const SAFE_DATA_IMAGE_URL_RE = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+=*$/;
const SAFE_RELATIVE_URL_RE = /^\/(?![/\\])[^\s"'<>\\]+$/;

export function isSafeVisualEvidenceSrc(mimeType: string, src: string): boolean {
  if (!ALLOWED_IMAGE_MIMES.has(mimeType)) return false;
  if (SAFE_DATA_IMAGE_URL_RE.test(src)) return true;
  if (SAFE_RELATIVE_URL_RE.test(src)) {
    const lower = src.toLowerCase();
    return !lower.endsWith(".svg") && !lower.endsWith(".html") && !lower.endsWith(".htm");
  }
  return false;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

const NO_MODELS: readonly StudioModelOption[] = [];

const EFFORT_LABELS: Record<StudioEffortLevel, string> = {
  low: "빠름",
  medium: "표준",
  high: "심층",
};

const SESSION_STATUS_LABELS: Record<StudioSessionStatus, string> = {
  idle: "대기",
  not_executed: "실행되지 않음",
  running: "진행 중",
  needs_review: "검수 필요",
  stopped: "중지됨",
  failed: "오류",
};

const BOT_COMPOSER_HINTS: ReadonlyArray<{ label: string; template: string }> = [
  { label: "/bot recipes", template: "/bot recipes" },
  { label: "/bot run", template: "/bot run " },
  { label: "/bot status", template: "/bot status" },
  { label: "/bot vault", template: "/bot vault" },
  { label: "/bot approve", template: "/bot approve " },
];

interface PendingSignOffDraft {
  artifact: StudioDeliverableItem;
  decision: StudioSignOffDecision;
}

export function StudioSessionView({
  studioName,
  session,
  evidence,
  deliverables,
  availableModels = NO_MODELS,
  defaultReviewer = "",
  readOnly = false,
  allowRecheck = true,
  onSendMessage,
  onStopSession,
  onAttachImage,
  onSignOff,
  onSelectDeliverable,
}: StudioSessionViewProps) {
  const { t } = useI18n();
  const [draft, setDraft] = useState("");
  const [selectedModel, setSelectedModel] = useState(session.model);
  const [selectedEffort, setSelectedEffort] = useState<StudioEffortLevel>(session.effort);
  const [gridMode, setGridMode] = useState<"contact_sheet" | "cardnews_4x2">("contact_sheet");
  const [selectedArtifactId, setSelectedArtifactId] = useState<string | null>(
    deliverables[0]?.id ?? null,
  );
  const [selectedEvidenceId, setSelectedEvidenceId] = useState<string | null>(null);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [pendingSignOff, setPendingSignOff] = useState<PendingSignOffDraft | null>(null);
  const [reviewerName, setReviewerName] = useState(defaultReviewer);
  const [signOffNote, setSignOffNote] = useState("");
  const [signOffError, setSignOffError] = useState<string | null>(null);
  const [submittingSignOff, setSubmittingSignOff] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const unverifiedDeliverables = deliverables.filter((item) => !item.verified);
  const selectedArtifact =
    deliverables.find((item) => item.id === selectedArtifactId) ?? deliverables[0] ?? null;
  const selectedEvidence = evidence.find((item) => item.id === selectedEvidenceId) ?? null;

  const isNotExecuted = session.status === "not_executed";
  const clampedContextPct =
    !isNotExecuted &&
    typeof session.contextUsedPct === "number" &&
    Number.isFinite(session.contextUsedPct)
      ? Math.max(0, Math.min(100, Math.round(session.contextUsedPct)))
      : null;
  const contextToneClass =
    clampedContextPct !== null && clampedContextPct >= 90
      ? "bg-status-failed/12 text-status-failed"
      : clampedContextPct !== null && clampedContextPct >= 75
        ? "bg-status-waiting/12 text-status-waiting"
        : "bg-[var(--s2,var(--muted))] text-muted-foreground";

  const canSignOff = !readOnly && Boolean(onSignOff);
  const canSend = !readOnly && Boolean(onSendMessage);
  const canStop = !readOnly && Boolean(onStopSession);
  const canAttach = !readOnly && Boolean(onAttachImage);

  const handleSend = () => {
    if (!canSend || !onSendMessage) return;
    const trimmed = draft.trim();
    if (!trimmed) return;
    onSendMessage({
      text: trimmed,
      model: selectedModel,
      effort: selectedEffort,
    });
    setDraft("");
  };

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file || !canAttach || !onAttachImage) return;
    if (!ALLOWED_IMAGE_MIMES.has(file.type)) {
      setAttachmentError("PNG, JPEG, WebP 이미지만 첨부할 수 있습니다.");
      return;
    }
    setAttachmentError(null);
    onAttachImage(file);
  };

  const beginSignOff = (artifact: StudioDeliverableItem, decision: StudioSignOffDecision) => {
    if (!canSignOff || submittingSignOff) return;
    setSignOffError(null);
    setPendingSignOff({ artifact, decision });
    setSignOffNote("");
  };

  const confirmSignOff = async () => {
    if (!canSignOff || !onSignOff || !pendingSignOff || submittingSignOff) return;
    const reviewer = reviewerName.trim();
    if (!reviewer) return;
    const note = signOffNote.trim();
    setSubmittingSignOff(true);
    setSignOffError(null);
    try {
      await onSignOff(pendingSignOff.artifact.id, {
        decision: pendingSignOff.decision,
        reviewer,
        ...(note ? { note } : {}),
        expectedSha256: pendingSignOff.artifact.sha256,
        confirmedHuman: true,
      });
      setPendingSignOff(null);
      setSignOffNote("");
    } catch (error) {
      setSignOffError(
        error instanceof Error ? error.message : "검수 확정에 실패했습니다. 다시 시도해 주세요.",
      );
    } finally {
      setSubmittingSignOff(false);
    }
  };

  const hasSelectedModel = !isNotExecuted && selectedModel.trim().length > 0;
  const scopedModels = availableModels.filter(
    (item) => !item.provider || item.provider === session.provider,
  );
  const effectiveModels = scopedModels.length > 0 ? scopedModels : availableModels;
  const modelChoices = isNotExecuted
    ? []
    : !hasSelectedModel || effectiveModels.some((item) => item.id === selectedModel)
      ? effectiveModels
      : [
          { id: selectedModel, label: selectedModel, provider: session.provider },
          ...effectiveModels,
        ];
  const studioProviders = useMemo<ProviderInfo[]>(() => {
    const groups = new Map<string, ProviderInfo>();
    const entries =
      modelChoices.length > 0
        ? modelChoices
        : [
            {
              id: selectedModel || "default",
              label: selectedModel || "기본 모델",
              provider: session.provider,
            },
          ];
    for (const choice of entries) {
      const pid = choice.provider || session.provider;
      const existing = groups.get(pid);
      const model = {
        id: choice.id,
        label: choice.label,
        efforts: ["low", "medium", "high"] as StudioEffortLevel[],
        defaultEffort: selectedEffort,
      };
      if (existing) {
        existing.models.push(model);
      } else {
        groups.set(pid, {
          id: pid,
          displayName: pid,
          capabilities: {
            resume: false,
            steer: false,
            interrupt: false,
            approvals: false,
            userQuestions: false,
            subagents: false,
            rollback: false,
            fork: false,
            images: false,
            planMode: false,
            reasoningEffort: true,
            mcp: false,
            skills: false,
          },
          models: [model],
        });
      }
    }
    return [...groups.values()];
  }, [modelChoices, selectedEffort, selectedModel, session.provider]);

  return (
    <section
      data-testid="studio-session-view"
      className="flex flex-col gap-4 rounded-[var(--r-xl,16px)] border border-border bg-card p-4 text-card-foreground shadow-[var(--lift-1)]"
    >
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
        <div className="min-w-0">
          <p className="text-xs font-medium text-muted-foreground">{studioName}</p>
          <h2 className="truncate text-base font-semibold tracking-[-0.012em]">{session.title}</h2>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span
            className={cn(
              "inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium",
              session.status === "running"
                ? "bg-status-done/12 text-status-done shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-done)_28%,transparent)]"
                : session.status === "needs_review"
                  ? "bg-status-waiting/12 text-status-waiting shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-waiting)_28%,transparent)]"
                  : session.status === "failed"
                    ? "bg-status-failed/12 text-status-failed shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-failed)_28%,transparent)]"
                    : "bg-[var(--s2,var(--muted))] text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]",
            )}
          >
            {SESSION_STATUS_LABELS[session.status]}
          </span>
          {readOnly && (
            <span
              data-testid="studio-readonly-badge"
              className="inline-flex items-center gap-1 rounded-full border border-[color-mix(in_oklch,var(--status-waiting)_40%,transparent)] bg-status-waiting/10 px-2.5 py-0.5 text-xs font-medium text-status-waiting"
            >
              <Lock className="size-3" />
              읽기 전용
            </span>
          )}
        </div>
      </header>

      {unverifiedDeliverables.length > 0 && (
        <div
          role="status"
          aria-label="미검증 산출물 확인 필요"
          data-testid="unverified-warning-banner"
          className="flex flex-col gap-3 rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--status-waiting)_45%,transparent)] bg-[color-mix(in_oklch,var(--status-waiting)_8%,var(--s1,var(--card)))] p-3.5 text-foreground"
        >
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-status-waiting" />
            <div className="min-w-0 flex-1">
              <p className="text-sm font-semibold text-status-waiting">미검증 / 확인 필요</p>
              <p className="text-xs text-muted-foreground">
                아래 산출물의 수치·라이선스·출처는 자동 확인되지 않았습니다. 게시 전 사람이 직접
                검수자 이름과 함께 확인 완료를 확정해야 검증됨으로 전환됩니다.
              </p>
            </div>
          </div>
          <ul className="flex flex-col gap-2">
            {unverifiedDeliverables.map((item) => (
              <li
                key={item.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--status-waiting)_28%,var(--border))] bg-card/85 px-3 py-2 text-xs"
              >
                <div className="min-w-0 flex-1">
                  <span className="font-semibold text-foreground">{item.filename}</span>
                  <span className="ml-2 text-muted-foreground">
                    {item.unverifiedReason ?? "사람의 최종 확인이 필요합니다."}
                  </span>
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="xs"
                    variant="default"
                    disabled={
                      !canSignOff || submittingSignOff || !/^[0-9a-f]{64}$/.test(item.sha256)
                    }
                    onClick={() => beginSignOff(item, "approved")}
                  >
                    <CheckCircle2 className="size-3" />
                    확인 완료
                  </Button>
                  {allowRecheck && (
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      disabled={!canSignOff || submittingSignOff}
                      onClick={() => beginSignOff(item, "recheck_requested")}
                    >
                      <RotateCcw className="size-3" />
                      재검수 요청
                    </Button>
                  )}
                </div>
              </li>
            ))}
          </ul>

          {pendingSignOff && canSignOff && (
            <div
              data-testid="human-signoff-confirm-panel"
              className="flex flex-col gap-2 rounded-md border border-border bg-background p-3 text-xs text-foreground"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="font-semibold">
                  {pendingSignOff.decision === "approved"
                    ? `사람 확인 확정 — ${pendingSignOff.artifact.filename}`
                    : `재검수 요청 확정 — ${pendingSignOff.artifact.filename}`}
                </p>
                <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                  SHA-256: {pendingSignOff.artifact.sha256.slice(0, 16)}
                </span>
              </div>
              <div className="grid gap-2 sm:grid-cols-2">
                <input
                  type="text"
                  aria-label="검수자 이름"
                  value={reviewerName}
                  onChange={(e) => setReviewerName(e.target.value)}
                  disabled={submittingSignOff}
                  placeholder="검수자 이름 (필수)"
                  className="h-8 rounded-md border border-border bg-background px-2.5 text-xs outline-none focus-visible:border-ring"
                />
                <input
                  type="text"
                  aria-label="검수 메모"
                  value={signOffNote}
                  onChange={(e) => setSignOffNote(e.target.value)}
                  disabled={submittingSignOff}
                  placeholder={
                    pendingSignOff.decision === "approved"
                      ? "확인 메모 (선택)"
                      : "재검수 사유 (권장)"
                  }
                  className="h-8 rounded-md border border-border bg-background px-2.5 text-xs outline-none focus-visible:border-ring"
                />
              </div>
              {signOffError && (
                <p role="alert" className="text-xs text-status-failed">
                  {signOffError}
                </p>
              )}
              <div className="flex items-center justify-end gap-2">
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  disabled={submittingSignOff}
                  onClick={() => setPendingSignOff(null)}
                >
                  취소
                </Button>
                <Button
                  type="button"
                  size="xs"
                  disabled={submittingSignOff || reviewerName.trim().length === 0}
                  onClick={() => {
                    void confirmSignOff();
                  }}
                >
                  {pendingSignOff.decision === "approved" ? "사람 확인 확정" : "재검수 확정"}
                </Button>
              </div>
            </div>
          )}
        </div>
      )}

      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            시각 근거 콘택트시트 ({evidence.length})
          </h3>
          <div className="inline-flex items-center gap-0.5 rounded-full bg-[var(--sunk,var(--muted))] p-[var(--s0_5u)] shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
            <button
              type="button"
              aria-pressed={gridMode === "contact_sheet"}
              onClick={() => setGridMode("contact_sheet")}
              className={cn(
                "rounded-full px-2.5 py-0.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                gridMode === "contact_sheet"
                  ? "bg-[var(--s2,var(--card))] text-foreground shadow-[var(--lift-1)]"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              프레임 QA 시트
            </button>
            <button
              type="button"
              aria-pressed={gridMode === "cardnews_4x2"}
              onClick={() => setGridMode("cardnews_4x2")}
              className={cn(
                "rounded-full px-2.5 py-0.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                gridMode === "cardnews_4x2"
                  ? "bg-[var(--s2,var(--card))] text-foreground shadow-[var(--lift-1)]"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              4x2 카드뉴스 그리드
            </button>
          </div>
        </div>
        {evidence.length === 0 ? (
          <div className="rounded-[var(--r-lg,12px)] border border-dashed border-border px-4 py-6 text-center text-xs text-muted-foreground">
            등록된 시각 근거 이미지가 없습니다. PNG, JPEG, WebP 이미지를 첨부해 검수할 수 있습니다.
          </div>
        ) : (
          <div
            data-testid="visual-evidence-grid"
            data-grid-mode={gridMode}
            className={cn(
              "grid gap-3",
              gridMode === "cardnews_4x2"
                ? "grid-cols-2 sm:grid-cols-4"
                : "grid-cols-2 sm:grid-cols-3 lg:grid-cols-4",
            )}
          >
            {evidence.map((item) => {
              const safe = isSafeVisualEvidenceSrc(item.mimeType, item.src);
              const isSelected = selectedEvidence?.id === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setSelectedEvidenceId(isSelected ? null : item.id)}
                  className={cn(
                    "group relative flex flex-col overflow-hidden rounded-[var(--r-lg,12px)] border text-left transition-colors",
                    isSelected
                      ? "border-[color-mix(in_oklch,var(--ember,var(--primary))_60%,transparent)] ring-2 ring-[color-mix(in_oklch,var(--ember,var(--primary))_25%,transparent)]"
                      : "border-border",
                  )}
                >
                  {safe ? (
                    <img
                      src={item.src}
                      alt={item.caption ?? item.filename}
                      className={cn(
                        "w-full bg-muted object-cover",
                        gridMode === "cardnews_4x2" ? "aspect-[4/5]" : "aspect-video",
                      )}
                    />
                  ) : (
                    <div
                      data-testid={`blocked-evidence-${item.id}`}
                      className="flex aspect-video w-full flex-col items-center justify-center gap-1 bg-status-failed/10 p-2 text-center text-xs text-status-failed"
                    >
                      <ShieldAlert className="size-4" />
                      <span>허용되지 않은 형식 차단됨</span>
                    </div>
                  )}
                  {item.timestampLabel && (
                    <span
                      data-testid={`evidence-timestamp-${item.id}`}
                      className="absolute left-1.5 top-1.5 rounded bg-black/75 px-1.5 py-0.5 font-mono text-[length:var(--t-2xs)] font-medium text-white"
                    >
                      {item.timestampLabel}
                    </span>
                  )}
                  <div className="flex flex-col gap-0.5 p-2">
                    <span className="truncate text-xs font-medium">{item.filename}</span>
                    <span className="truncate text-[length:var(--t-2xs)] text-muted-foreground">
                      {item.caption ?? `${item.mimeType} · ${formatBytes(item.sizeBytes)}`}
                    </span>
                  </div>
                </button>
              );
            })}
          </div>
        )}
        {selectedEvidence &&
          isSafeVisualEvidenceSrc(selectedEvidence.mimeType, selectedEvidence.src) && (
            <div className="rounded-lg border border-border bg-muted/30 p-3 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold">
                  {selectedEvidence.filename}
                  {selectedEvidence.timestampLabel ? ` (${selectedEvidence.timestampLabel})` : ""}
                </span>
                <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                  sha256: {selectedEvidence.sha256.slice(0, 16)}
                </span>
              </div>
              {selectedEvidence.caption && (
                <p className="mt-1 text-muted-foreground">{selectedEvidence.caption}</p>
              )}
            </div>
          )}
      </div>

      <div className="flex flex-col gap-2">
        <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          파이프라인 산출물 창고 ({deliverables.length})
        </h3>
        <div data-testid="deliverable-chip-list" className="flex flex-wrap gap-2">
          {deliverables.map((artifact) => {
            const active = selectedArtifact?.id === artifact.id;
            return (
              <button
                key={artifact.id}
                type="button"
                onClick={() => {
                  setSelectedArtifactId(artifact.id);
                  onSelectDeliverable?.(artifact);
                }}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs font-medium transition-colors",
                  active
                    ? "border-[color-mix(in_oklch,var(--ember,var(--primary))_52%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_10%,var(--s1,var(--card)))] text-foreground"
                    : "border-border bg-[var(--s1,var(--card))] text-foreground hover:bg-[var(--s2,var(--accent))]",
                )}
              >
                <FileText className="size-3.5 text-muted-foreground" />
                <span>{artifact.filename}</span>
                <span
                  className={cn(
                    "rounded-full px-1.5 py-0.5 text-[length:var(--t-2xs)]",
                    artifact.verified
                      ? "bg-status-done/12 text-status-done"
                      : artifact.verificationStatus === "recheck_requested"
                        ? "bg-status-failed/12 text-status-failed"
                        : "bg-status-waiting/12 text-status-waiting",
                  )}
                >
                  {artifact.verified
                    ? "검증됨"
                    : artifact.verificationStatus === "recheck_requested"
                      ? "재검수"
                      : "미검증"}
                </span>
              </button>
            );
          })}
        </div>
        {selectedArtifact && (
          <div
            data-testid="selected-deliverable-meta"
            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md,9px)] bg-[var(--sunk,var(--muted))] px-3 py-2 text-xs shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
          >
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <span className="font-semibold">{selectedArtifact.filename}</span>
              <span className="text-muted-foreground">종류: {selectedArtifact.kind}</span>
              <span className="text-muted-foreground">
                크기: {formatBytes(selectedArtifact.sizeBytes)}
              </span>
              <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                SHA-256: {selectedArtifact.sha256.slice(0, 12)}
              </span>
            </div>
            {selectedArtifact.unverifiedReason && (
              <span className="text-status-waiting">사유: {selectedArtifact.unverifiedReason}</span>
            )}
          </div>
        )}
      </div>

      <ComposerBox
        label={t("composer.boxAria")}
        frameTestId="studio-composer"
        notice={
          <div
            data-testid="bot-command-hints"
            className="mb-[var(--s2u)] flex flex-wrap items-center gap-1.5 text-[length:var(--t-2xs)]"
          >
            <span className="text-muted-foreground">봇 명령:</span>
            {BOT_COMPOSER_HINTS.map((hint) => (
              <button
                key={hint.label}
                type="button"
                disabled={!canSend}
                onClick={() => setDraft(hint.template)}
                className="rounded-full bg-[var(--s2,var(--muted))] px-2.5 py-0.5 font-mono text-[length:var(--t-2xs)] text-foreground transition-colors hover:bg-[var(--hov)] disabled:cursor-not-allowed disabled:opacity-50"
              >
                {hint.label}
              </button>
            ))}
          </div>
        }
        field={
          <>
            <textarea
              aria-label="스튜디오 지시 입력"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              disabled={!canSend}
              rows={3}
              placeholder={
                readOnly
                  ? "읽기 전용 세션에서는 메시지를 보낼 수 없습니다."
                  : !canSend
                    ? t("studios.command.unavailable")
                    : "대본 수정, 컷 검수, 카드뉴스 시안 요청 또는 /bot 명령을 입력하세요..."
              }
              className="message-body disabled:cursor-not-allowed disabled:opacity-60"
            />

            {attachmentError && (
              <p role="alert" className="text-xs text-status-failed">
                {attachmentError}
              </p>
            )}
          </>
        }
        tools={
          <>
            <input
              ref={fileInputRef}
              type="file"
              accept="image/png,image/jpeg,image/webp"
              aria-label="이미지 파일 첨부"
              className="hidden"
              disabled={!canAttach}
              onChange={handleFileChange}
            />
            <ComposerAttachButton
              aria-label={t("composer.attachImageAria")}
              disabled={!canAttach}
              onClick={() => fileInputRef.current?.click()}
            />
          </>
        }
        options={
          !isNotExecuted && (
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <ModelPicker
                providers={studioProviders}
                accounts={[]}
                lockedProvider={session.provider}
                value={{
                  provider: session.provider,
                  model: selectedModel || null,
                  effort: selectedEffort,
                }}
                disabled={!canSend}
                triggerAriaLabel="모델 선택"
                emptyState={{ message: "선택할 모델이 없어요.", hideConnectShortcut: true }}
                onChange={(next) => {
                  if (next.model) setSelectedModel(next.model);
                  if (next.effort === "low" || next.effort === "medium" || next.effort === "high") {
                    setSelectedEffort(next.effort);
                  }
                }}
              />

              {clampedContextPct !== null && (
                <span
                  data-testid="context-window-pill"
                  className={cn(
                    "inline-flex items-center rounded-full px-2.5 py-0.5 text-xs font-medium",
                    contextToneClass,
                  )}
                >
                  문맥 {clampedContextPct}%
                </span>
              )}
            </div>
          )
        }
      >
        {session.status === "running" && (
          <Button
            type="button"
            size="icon-sm"
            variant="secondary"
            data-composer-stop=""
            className="rounded-full"
            aria-label={t("thread.stop")}
            disabled={!canStop}
            onClick={() => onStopSession?.(session.id)}
          >
            <Square className="size-3 fill-current" />
          </Button>
        )}
        {(session.status !== "running" || draft.trim().length > 0) && (
          <ComposerSubmitButton
            disabled={!canSend || draft.trim().length === 0}
            onClick={handleSend}
          />
        )}
      </ComposerBox>
    </section>
  );
}
