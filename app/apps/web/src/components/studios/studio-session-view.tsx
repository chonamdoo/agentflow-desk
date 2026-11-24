import { cn } from "cn";
import {
  AlertTriangle,
  CheckCircle2,
  FileText,
  ImagePlus,
  Lock,
  RotateCcw,
  Send,
  ShieldAlert,
  Square,
} from "lucide-react";
import { type ChangeEvent, useRef, useState } from "react";
import { Button } from "../ui/button";

export type StudioCategory =
  | "shorts"
  | "longform"
  | "blog_cardnews"
  | "sns_marketing"
  | "research_ops"
  | "development"
  | "custom";

export type StudioSessionStatus =
  | "idle"
  | "running"
  | "needs_review"
  | "completed"
  | "stopped"
  | "failed";

export type StudioEffortLevel = "low" | "medium" | "high";

export type VerificationStatus = "verified" | "unverified" | "recheck_requested";

export type StudioSignOffDecision = "approved" | "recheck_requested";

export interface StudioSignOffEntry {
  decision: StudioSignOffDecision;
  reviewer: string;
  note?: string;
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
  contextUsedPct: number;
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
  readOnly?: boolean;
  onSendMessage?: (payload: { text: string; model: string; effort: StudioEffortLevel }) => void;
  onStopSession?: (sessionId: string) => void;
  onAttachImage?: (file: File) => void;
  onSignOff?: (artifactId: string, decision: StudioSignOffDecision) => void;
  onSelectDeliverable?: (artifact: StudioDeliverableItem) => void;
}

const ALLOWED_IMAGE_MIMES = new Set(["image/png", "image/jpeg", "image/webp"]);
const SAFE_DATA_IMAGE_URL_RE = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+=*$/;
const SAFE_RELATIVE_URL_RE = /^\/(?!\/)[^\s"'<>]+$/;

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

const DEFAULT_MODELS: readonly StudioModelOption[] = [
  { id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6", provider: "anthropic" },
  { id: "claude-opus-4-6", label: "Claude Opus 4.6", provider: "anthropic" },
  { id: "gpt-5.4", label: "GPT-5.4", provider: "openai" },
];

const EFFORT_LABELS: Record<StudioEffortLevel, string> = {
  low: "빠름",
  medium: "표준",
  high: "심층",
};

const SESSION_STATUS_LABELS: Record<StudioSessionStatus, string> = {
  idle: "대기",
  running: "진행 중",
  needs_review: "검수 필요",
  completed: "완료",
  stopped: "중지됨",
  failed: "오류",
};

export function StudioSessionView({
  studioName,
  session,
  evidence,
  deliverables,
  availableModels = DEFAULT_MODELS,
  readOnly = false,
  onSendMessage,
  onStopSession,
  onAttachImage,
  onSignOff,
  onSelectDeliverable,
}: StudioSessionViewProps) {
  const [draft, setDraft] = useState("");
  const [selectedModel, setSelectedModel] = useState(session.model);
  const [selectedEffort, setSelectedEffort] = useState<StudioEffortLevel>(session.effort);
  const [selectedArtifactId, setSelectedArtifactId] = useState<string | null>(
    deliverables[0]?.id ?? null,
  );
  const [selectedEvidenceId, setSelectedEvidenceId] = useState<string | null>(null);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const unverifiedDeliverables = deliverables.filter((item) => !item.verified);
  const selectedArtifact =
    deliverables.find((item) => item.id === selectedArtifactId) ?? deliverables[0] ?? null;
  const selectedEvidence = evidence.find((item) => item.id === selectedEvidenceId) ?? null;

  const clampedContextPct = Math.max(0, Math.min(100, Math.round(session.contextUsedPct)));
  const contextToneClass =
    clampedContextPct >= 90
      ? "border-red-500/40 bg-red-500/15 text-red-700 dark:text-red-300"
      : clampedContextPct >= 75
        ? "border-amber-500/40 bg-amber-500/15 text-amber-800 dark:text-amber-300"
        : "border-border bg-muted/60 text-muted-foreground";

  const handleSend = () => {
    if (readOnly) return;
    const trimmed = draft.trim();
    if (!trimmed) return;
    onSendMessage?.({
      text: trimmed,
      model: selectedModel,
      effort: selectedEffort,
    });
    setDraft("");
  };

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file || readOnly) return;
    if (!ALLOWED_IMAGE_MIMES.has(file.type)) {
      setAttachmentError("PNG, JPEG, WebP 이미지만 첨부할 수 있습니다.");
      return;
    }
    setAttachmentError(null);
    onAttachImage?.(file);
  };

  const modelChoices = availableModels.some((item) => item.id === selectedModel)
    ? availableModels
    : [{ id: selectedModel, label: selectedModel, provider: session.provider }, ...availableModels];

  return (
    <section
      data-testid="studio-session-view"
      className="flex flex-col gap-4 rounded-xl border border-border bg-card p-4 text-card-foreground shadow-xs"
    >
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
        <div className="min-w-0">
          <p className="text-xs font-medium text-muted-foreground">{studioName}</p>
          <h2 className="truncate text-base font-semibold">{session.title}</h2>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span
            className={cn(
              "inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium",
              session.status === "running"
                ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300"
                : session.status === "needs_review"
                  ? "bg-amber-500/15 text-amber-800 dark:text-amber-300"
                  : "bg-muted text-muted-foreground",
            )}
          >
            {SESSION_STATUS_LABELS[session.status]}
          </span>
          {readOnly && (
            <span
              data-testid="studio-readonly-badge"
              className="inline-flex items-center gap-1 rounded-full border border-amber-500/40 bg-amber-500/10 px-2.5 py-0.5 text-xs font-medium text-amber-800 dark:text-amber-300"
            >
              <Lock className="size-3" />
              읽기 전용
            </span>
          )}
        </div>
      </header>

      {unverifiedDeliverables.length > 0 && (
        <div
          role="alert"
          data-testid="unverified-warning-banner"
          className="flex flex-col gap-3 rounded-lg border border-amber-500/50 bg-amber-500/10 p-3.5 text-amber-950 dark:border-amber-400/40 dark:bg-amber-950/30 dark:text-amber-100"
        >
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />
            <div className="min-w-0 flex-1">
              <p className="text-sm font-semibold">미검증 / 확인 필요</p>
              <p className="text-xs opacity-90">
                아래 산출물의 수치·라이선스·출처는 자동 확인되지 않았습니다. 게시 전 사람이 직접
                확인 완료를 눌러야 검증됨으로 전환됩니다.
              </p>
            </div>
          </div>
          <ul className="flex flex-col gap-2">
            {unverifiedDeliverables.map((item) => (
              <li
                key={item.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-amber-500/30 bg-background/70 px-3 py-2 text-xs"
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
                    disabled={readOnly}
                    onClick={() => onSignOff?.(item.id, "approved")}
                  >
                    <CheckCircle2 className="size-3" />
                    확인 완료
                  </Button>
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    disabled={readOnly}
                    onClick={() => onSignOff?.(item.id, "recheck_requested")}
                  >
                    <RotateCcw className="size-3" />
                    재검수 요청
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between">
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            시각 근거 콘택트시트 ({evidence.length})
          </h3>
        </div>
        {evidence.length === 0 ? (
          <div className="rounded-lg border border-dashed border-border px-4 py-6 text-center text-xs text-muted-foreground">
            등록된 시각 근거 이미지가 없습니다. PNG, JPEG, WebP 이미지를 첨부해 검수할 수 있습니다.
          </div>
        ) : (
          <div
            data-testid="visual-evidence-grid"
            className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4"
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
                    "group flex flex-col overflow-hidden rounded-lg border text-left transition-colors",
                    isSelected ? "border-primary ring-2 ring-primary/30" : "border-border",
                  )}
                >
                  {safe ? (
                    <img
                      src={item.src}
                      alt={item.caption ?? item.filename}
                      className="aspect-video w-full bg-muted object-cover"
                    />
                  ) : (
                    <div
                      data-testid={`blocked-evidence-${item.id}`}
                      className="flex aspect-video w-full flex-col items-center justify-center gap-1 bg-red-500/10 p-2 text-center text-xs text-red-700 dark:text-red-300"
                    >
                      <ShieldAlert className="size-4" />
                      <span>허용되지 않은 형식 차단됨</span>
                    </div>
                  )}
                  <div className="flex flex-col gap-0.5 p-2">
                    <span className="truncate text-xs font-medium">{item.filename}</span>
                    <span className="truncate text-[11px] text-muted-foreground">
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
                <span className="font-semibold">{selectedEvidence.filename}</span>
                <span className="font-mono text-[11px] text-muted-foreground">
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
          산출물 창고 ({deliverables.length})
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
                    ? "border-primary bg-primary/10 text-foreground"
                    : "border-border bg-background text-foreground hover:bg-muted/60",
                )}
              >
                <FileText className="size-3.5 text-muted-foreground" />
                <span>{artifact.filename}</span>
                <span
                  className={cn(
                    "rounded-full px-1.5 py-0.5 text-[10px]",
                    artifact.verified
                      ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300"
                      : artifact.verificationStatus === "recheck_requested"
                        ? "bg-red-500/15 text-red-700 dark:text-red-300"
                        : "bg-amber-500/15 text-amber-800 dark:text-amber-300",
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
            className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-muted/30 px-3 py-2 text-xs"
          >
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <span className="font-semibold">{selectedArtifact.filename}</span>
              <span className="text-muted-foreground">종류: {selectedArtifact.kind}</span>
              <span className="text-muted-foreground">
                크기: {formatBytes(selectedArtifact.sizeBytes)}
              </span>
              <span className="font-mono text-[11px] text-muted-foreground">
                SHA-256: {selectedArtifact.sha256.slice(0, 12)}
              </span>
            </div>
            {selectedArtifact.unverifiedReason && (
              <span className="text-amber-800 dark:text-amber-300">
                사유: {selectedArtifact.unverifiedReason}
              </span>
            )}
          </div>
        )}
      </div>

      <div
        data-testid="studio-composer"
        className="flex flex-col gap-2.5 rounded-lg border border-border bg-background p-3"
      >
        <textarea
          aria-label="스튜디오 지시 입력"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          disabled={readOnly}
          rows={3}
          placeholder={
            readOnly
              ? "읽기 전용 세션에서는 메시지를 보낼 수 없습니다."
              : "대본 수정, 컷 검수, 카드뉴스 시안 요청 등을 입력하세요..."
          }
          className="w-full resize-none rounded-md border border-border bg-transparent px-3 py-2 text-sm outline-none focus-visible:border-ring disabled:cursor-not-allowed disabled:opacity-60"
        />

        {attachmentError && (
          <p role="alert" className="text-xs text-red-600 dark:text-red-400">
            {attachmentError}
          </p>
        )}

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <select
              aria-label="모델 선택"
              value={selectedModel}
              disabled={readOnly}
              onChange={(e) => setSelectedModel(e.target.value)}
              className="h-7 rounded-md border border-border bg-background px-2 text-xs disabled:opacity-50"
            >
              {modelChoices.map((option) => (
                <option key={option.id} value={option.id}>
                  {option.label}
                </option>
              ))}
            </select>

            <select
              aria-label="추론 강도"
              value={selectedEffort}
              disabled={readOnly}
              onChange={(e) => setSelectedEffort(e.target.value as StudioEffortLevel)}
              className="h-7 rounded-md border border-border bg-background px-2 text-xs disabled:opacity-50"
            >
              {(Object.keys(EFFORT_LABELS) as StudioEffortLevel[]).map((level) => (
                <option key={level} value={level}>
                  {EFFORT_LABELS[level]}
                </option>
              ))}
            </select>

            <span
              data-testid="context-window-pill"
              className={cn(
                "inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs font-medium",
                contextToneClass,
              )}
            >
              문맥 {clampedContextPct}%
            </span>

            <input
              ref={fileInputRef}
              type="file"
              accept="image/png,image/jpeg,image/webp"
              aria-label="이미지 파일 첨부"
              className="hidden"
              disabled={readOnly}
              onChange={handleFileChange}
            />
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={readOnly}
              onClick={() => fileInputRef.current?.click()}
            >
              <ImagePlus className="size-3.5" />
              이미지 첨부
            </Button>
          </div>

          <div className="flex items-center gap-2">
            {session.status === "running" && (
              <Button
                type="button"
                size="sm"
                variant="destructive"
                disabled={readOnly}
                onClick={() => onStopSession?.(session.id)}
              >
                <Square className="size-3" />
                중지
              </Button>
            )}
            <Button
              type="button"
              size="sm"
              disabled={readOnly || draft.trim().length === 0}
              onClick={handleSend}
            >
              <Send className="size-3.5" />
              전송
            </Button>
          </div>
        </div>
      </div>
    </section>
  );
}
