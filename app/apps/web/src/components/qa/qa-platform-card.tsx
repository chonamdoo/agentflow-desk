import type { QaArtifact, QaAttempt, QaPlatform, QaRequest } from "@codeden/contracts";
import {
  AlertCircle,
  Check,
  Clock,
  FileText,
  FolderOpen,
  HelpCircle,
  Loader2,
  RotateCcw,
  Smartphone,
  Square,
  X,
} from "lucide-react";
import type { CSSProperties } from "react";
import {
  formatBytes,
  listPlatformAttempts,
  QA_JOB_STATE_LABELS,
  QA_PLATFORM_LABELS,
  QA_VERDICT_LABELS,
  selectPlatformAttempt,
  shortSha,
} from "./qa-helpers";

interface QaPlatformCardProps {
  readonly request: QaRequest;
  readonly platform: QaPlatform;
  readonly selectedAttemptNumber: number | undefined;
  readonly onSelectAttempt: (platform: QaPlatform, attempt: number) => void;
  readonly onOpenArtifact: (platform: QaPlatform, attempt: number, artifact: QaArtifact) => void;
  readonly canMutate: boolean;
  readonly canStartPlatform: boolean;
  readonly onCancelAttempt?: (platform: QaPlatform, attempt: number) => void;
  readonly onRerunPlatform?: (platform: QaPlatform) => void;
  readonly pendingAction?: string | null;
}

function toneForAttempt(attempt: QaAttempt | null): {
  readonly tone?: string;
  readonly open?: boolean;
  readonly label: string;
  readonly kind: "pass" | "fail" | "blocked" | "unknown" | "running" | "queued" | "cancelled";
} {
  if (!attempt) {
    return { tone: "var(--idle)", label: QA_JOB_STATE_LABELS.queued, kind: "queued" };
  }
  if (attempt.state === "unknown") {
    return { open: true, label: QA_VERDICT_LABELS.unknown, kind: "unknown" };
  }
  if (attempt.state === "running") {
    return { tone: "var(--running)", label: QA_JOB_STATE_LABELS.running, kind: "running" };
  }
  if (attempt.state === "queued" || attempt.state === "leased") {
    return { tone: "var(--idle)", label: QA_JOB_STATE_LABELS[attempt.state], kind: "queued" };
  }
  if (attempt.state === "cancelled") {
    return { tone: "var(--refusal)", label: QA_JOB_STATE_LABELS.cancelled, kind: "cancelled" };
  }
  const status = attempt.result?.status;
  if (status === "PASS") {
    return { tone: "var(--done)", label: QA_VERDICT_LABELS.PASS, kind: "pass" };
  }
  if (status === "FAIL") {
    return { tone: "var(--failed)", label: QA_VERDICT_LABELS.FAIL, kind: "fail" };
  }
  if (status === "BLOCKED") {
    return { tone: "var(--refusal)", label: QA_VERDICT_LABELS.BLOCKED, kind: "blocked" };
  }
  return { open: true, label: QA_VERDICT_LABELS.unknown, kind: "unknown" };
}

function VerdictIcon({ kind }: { readonly kind: ReturnType<typeof toneForAttempt>["kind"] }) {
  if (kind === "pass") return <Check className="size-3.5" />;
  if (kind === "fail") return <X className="size-3.5" />;
  if (kind === "blocked") return <AlertCircle className="size-3.5" />;
  if (kind === "unknown") return <HelpCircle className="size-3.5" />;
  if (kind === "running") return <Loader2 className="size-3.5 animate-spin" />;
  return <Clock className="size-3.5" />;
}

export function QaPlatformCard({
  request,
  platform,
  selectedAttemptNumber,
  onSelectAttempt,
  onOpenArtifact,
  canMutate,
  canStartPlatform,
  onCancelAttempt,
  onRerunPlatform,
  pendingAction,
}: QaPlatformCardProps) {
  const attempts = listPlatformAttempts(request, platform);
  const activeAttempt = selectPlatformAttempt(request, platform, selectedAttemptNumber);
  const latestAttemptNumber = attempts[0]?.attempt;
  const isHistoricalAttempt =
    activeAttempt !== null &&
    latestAttemptNumber !== undefined &&
    activeAttempt.attempt !== latestAttemptNumber;

  const verdict = toneForAttempt(activeAttempt);
  const result = activeAttempt?.result ?? null;
  const passedCount = result ? result.tests.filter((item) => item.status === "PASS").length : 0;
  const requiredCount = result?.requiredTestIds.length ?? 0;

  const artifactSha = result?.artifactSha256 ?? null;
  const installedSha = result?.installedSha256 ?? null;
  const hashMismatch = Boolean(artifactSha && installedSha && artifactSha !== installedSha);

  const canCancelThisAttempt =
    canMutate &&
    activeAttempt !== null &&
    !isHistoricalAttempt &&
    (activeAttempt.state === "queued" ||
      activeAttempt.state === "leased" ||
      activeAttempt.state === "running" ||
      activeAttempt.state === "unknown");

  const canRerunThisPlatform =
    canMutate &&
    request.state === "approved" &&
    (activeAttempt === null ||
      activeAttempt.state === "reported" ||
      activeAttempt.state === "cancelled" ||
      activeAttempt.state === "unknown");

  const cancelPending =
    activeAttempt !== null && pendingAction === `cancel:${platform}:${activeAttempt.attempt}`;
  const rerunPending = pendingAction === `rerun:${platform}`;

  return (
    <article
      data-testid={`qa-platform-card-${platform}`}
      data-open={verdict.open ? "" : undefined}
      className="qp rise"
    >
      <div className="h">
        <span className="pg">
          <Smartphone className="size-4" />
        </span>
        <div className="min-w-0 flex-1">
          <p className="t-ui truncate text-[var(--fg)]">
            {result?.deviceName
              ? `${platform === "android" ? "Android" : "iOS"} · ${result.deviceName}`
              : QA_PLATFORM_LABELS[platform]}
          </p>
          <p className="t-3xs ink4 truncate font-mono">
            {result?.deviceId ?? (platform === "android" ? "전용 AVD 대기" : "전용 Simulator 대기")}
          </p>
        </div>
        <span
          data-testid={`qa-platform-verdict-${platform}`}
          data-open={verdict.open ? "" : undefined}
          style={verdict.tone ? ({ "--qt": verdict.tone } as CSSProperties) : undefined}
          className="qv"
        >
          <VerdictIcon kind={verdict.kind} />
          <span>{verdict.label}</span>
        </span>
      </div>

      <div className="b">
        {attempts.length > 1 && (
          <fieldset
            className="m-0 flex flex-wrap items-center gap-1.5 border-0 p-0"
            aria-label={`${platform} 시도 선택`}
            data-testid={`qa-attempt-selector-${platform}`}
          >
            {attempts.map((item) => {
              const pressed = activeAttempt?.attempt === item.attempt;
              const isLatest = item.attempt === latestAttemptNumber;
              return (
                <button
                  key={`${platform}-${item.attempt}`}
                  type="button"
                  aria-pressed={pressed}
                  data-testid={`qa-attempt-select-${platform}-${item.attempt}`}
                  className="chip t-3xs py-0.5"
                  onClick={() => onSelectAttempt(platform, item.attempt)}
                >
                  <span>attempt {item.attempt}</span>
                  {!isLatest && <span className="opacity-70">· 지난 시도</span>}
                </button>
              );
            })}
          </fieldset>
        )}

        {isHistoricalAttempt && (
          <p className="t-2xs ink3 rounded-[var(--r-md)] bg-[var(--sunk)] px-2.5 py-1.5 [box-shadow:inset_0_0_0_1px_var(--line)]">
            지난 시도의 기록만 따로 보고 있습니다. 현재 전체 판정에는 반영되지 않습니다.
          </p>
        )}

        {verdict.kind === "unknown" && (
          <p className="t-2xs ink2 leading-relaxed">
            노드가 작업을 가져간 뒤 연결이 끊겼습니다. 기기에서 아직 돌고 있을 수 있습니다. 자동으로
            다시 돌리지 않습니다.
          </p>
        )}

        {activeAttempt?.state === "queued" && (
          <p className="t-2xs ink3 leading-relaxed">
            기기가 한 번에 작업 하나만 합니다. 앞선 플랫폼 작업이 끝나면 시작합니다.
          </p>
        )}

        {verdict.kind === "fail" && result?.failedStep && (
          <div className="space-y-1">
            <p className="t-2xs font-medium text-[var(--failed)]">
              필수 테스트가 실패했습니다. 실패 단계의 캡처와 리포트를 확인하세요.
            </p>
            <p className="t-2xs ink2">
              실패 단계 — <span className="font-mono text-[var(--fg)]">{result.failedStep}</span>
            </p>
          </div>
        )}

        {verdict.kind === "blocked" && (
          <div className="space-y-1">
            <p className="t-2xs text-[var(--refusal)]">
              {result?.code === "binding_mismatch"
                ? "기기에 설치된 바이너리가 이번에 빌드한 것과 다릅니다. 앞선 실행의 앱이 지워지지 않았을 때 생깁니다."
                : "기기 또는 빌드 환경 문제로 판정할 수 없었습니다. 코드 실패와 구분됩니다."}
            </p>
            {result?.code && (
              <p className="t-2xs ink2">
                막힌 사유 — <span className="font-mono text-[var(--fg)]">{result.code}</span>
              </p>
            )}
          </div>
        )}

        <dl className="meta">
          <dt>필수 테스트</dt>
          <dd>{result ? `${passedCount} / ${requiredCount}` : "—"}</dd>
          <dt>기기 · OS</dt>
          <dd>{result?.osVersion ?? "—"}</dd>
          <dt>커밋</dt>
          <dd>{shortSha(result?.builtCommitSha ?? request.commitSha, 7)}</dd>
          <dt>산출물 · 설치본</dt>
          <dd>
            {artifactSha ? (
              installedSha ? (
                hashMismatch ? (
                  <>
                    {shortSha(artifactSha, 12)}{" "}
                    <span className="text-[var(--refusal)]">≠ {shortSha(installedSha, 12)}</span>
                  </>
                ) : (
                  `${shortSha(artifactSha, 12)} = 같음`
                )
              ) : (
                `${shortSha(artifactSha, 12)} · 설치 확인 안 됨`
              )
            ) : (
              "아직 빌드 전"
            )}
          </dd>
          <dt>attempt</dt>
          <dd>
            {activeAttempt ? activeAttempt.attempt : "—"}
            {activeAttempt?.cause === "human_rerun" ? " · 다시 실행" : ""}
          </dd>
        </dl>

        {activeAttempt && activeAttempt.artifacts.length > 0 && (
          <div className="space-y-1.5 pt-1" data-testid={`qa-artifacts-${platform}`}>
            <div className="flex flex-wrap gap-1.5">
              {activeAttempt.artifacts.map((artifact) => (
                <button
                  key={`${activeAttempt.attempt}-${artifact.artifactId}`}
                  type="button"
                  data-testid={`qa-artifact-open-${artifact.artifactId}`}
                  className="btn sm"
                  onClick={() => onOpenArtifact(platform, activeAttempt.attempt, artifact)}
                >
                  {artifact.kind === "report" || artifact.kind === "summary_json" ? (
                    <FileText className="size-3.5" />
                  ) : (
                    <FolderOpen className="size-3.5" />
                  )}
                  <span className="max-w-[180px] truncate font-mono">{artifact.artifactId}</span>
                  <span className="t-3xs ink4">{formatBytes(artifact.bytes)}</span>
                </button>
              ))}
            </div>
          </div>
        )}

        {(canCancelThisAttempt || canRerunThisPlatform) && (
          <div className="flex flex-wrap items-center gap-2 border-t border-[var(--line)] pt-2.5">
            {canCancelThisAttempt && activeAttempt && onCancelAttempt && (
              <button
                type="button"
                className="btn sm"
                disabled={cancelPending || activeAttempt.cancelRequestedAt !== null}
                data-pending={cancelPending ? "true" : undefined}
                data-testid={`qa-cancel-btn-${platform}-${activeAttempt.attempt}`}
                onClick={() => onCancelAttempt(platform, activeAttempt.attempt)}
              >
                <Square className="size-3" />
                <span>{activeAttempt.cancelRequestedAt ? "취소 요청됨" : "취소"}</span>
              </button>
            )}
            {canRerunThisPlatform && onRerunPlatform && (
              <button
                type="button"
                className="btn sm"
                disabled={rerunPending || !canStartPlatform}
                data-pending={rerunPending ? "true" : undefined}
                data-testid={`qa-rerun-btn-${platform}`}
                onClick={() => onRerunPlatform(platform)}
              >
                <RotateCcw className="size-3" />
                <span>다시 실행</span>
              </button>
            )}
          </div>
        )}
      </div>
    </article>
  );
}
