import type {
  BotBrowserScreenshotEvent,
  BotBrowserStepEvent,
  BotBrowserStepKind,
  BotBrowserWallEvent,
  BotBrowserWallKind,
} from "@codeden/contracts";
import { useState } from "react";
import { serverOrigin } from "@/lib/api";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  StatusGlyph,
  ToneBadge,
  type ToneKey,
} from "./bot-design-tokens";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";

export interface BotBrowserUntrustedExtract {
  readonly id: string;
  readonly origin: string;
  readonly url: string;
  readonly content: string;
  readonly at: string;
}

export interface BotBrowserPendingApproval {
  readonly cardId?: string;
  readonly approvalId: string;
  readonly botId: string;
  readonly runId?: string | null;
  readonly tool: string;
  readonly origin: string;
  readonly url: string;
  readonly targetSummary: string;
  readonly impactSummary?: string;
  readonly payloadSha256?: string;
  readonly policyEpoch?: number;
  readonly stepId?: string;
}

export interface BotBrowserActivityState {
  readonly steps: readonly BotBrowserStepEvent[];
  readonly latestScreenshot: BotBrowserScreenshotEvent | null;
  readonly activeWall: BotBrowserWallEvent | null;
  readonly untrustedExtracts: readonly BotBrowserUntrustedExtract[];
  readonly pendingApproval: BotBrowserPendingApproval | null;
}

export interface BotBrowserCardProps {
  readonly botId: string;
  readonly botName?: string;
  readonly state: BotBrowserActivityState;
  readonly gateBlocked?: boolean;
  readonly busy?: boolean;
  readonly onApproveStep?: (approval: BotBrowserPendingApproval) => void;
  readonly onRejectStep?: (approval: BotBrowserPendingApproval) => void;
  readonly onLaterStep?: (approval: BotBrowserPendingApproval) => void;
  readonly onResolveWall?: (action: "finish" | "abort", runId?: string | null) => void;
}

const MAX_BROWSER_STEPS = 12;
const MAX_UNTRUSTED_EXTRACTS = 4;
const MAX_FENCE_STRIP_PASSES = 16;
const UNTRUSTED_FENCE_OPEN_RE = /<<<\s*AF_UNTRUSTED_WEB[^<>]*>>>\s*/gi;
const UNTRUSTED_FENCE_CLOSE_RE = /\s*<<<\s*END_AF_UNTRUSTED_WEB[^<>]*>>>/gi;

const STEP_KIND_LABELS: Record<BotBrowserStepKind, string> = {
  open: "열기",
  snapshot: "화면 읽기",
  screenshot: "화면 캡처",
  extract: "추출",
  click: "클릭",
  type: "입력",
  close: "닫기",
};

const WALL_KIND_LABELS: Record<BotBrowserWallKind, string> = {
  captcha: "보안 확인",
  two_factor: "2단계 인증",
  sign_in: "로그인 확인",
  interstitial: "사람 확인",
};

export function createEmptyBotBrowserState(): BotBrowserActivityState {
  return {
    steps: [],
    latestScreenshot: null,
    activeWall: null,
    untrustedExtracts: [],
    pendingApproval: null,
  };
}

function cleanUntrustedExtractText(raw: string): string {
  let current = raw;
  for (let pass = 0; pass < MAX_FENCE_STRIP_PASSES; pass += 1) {
    const next = current.replace(UNTRUSTED_FENCE_OPEN_RE, "").replace(UNTRUSTED_FENCE_CLOSE_RE, "");
    if (next === current) break;
    current = next;
  }
  return sanitizeBotSummaryDisplay(current.replace(/<<</g, "").replace(/>>>/g, "").trim());
}

function buildBotBrowserScreenshotUrl(botId: string, artifactId: string): string {
  const base =
    typeof serverOrigin === "string" && serverOrigin.length > 0 && serverOrigin !== "null"
      ? serverOrigin.replace(/\/+$/, "")
      : "";
  return `${base}/api/bots/${encodeURIComponent(botId)}/browser/screenshots/${encodeURIComponent(artifactId)}`;
}

export function applyBotBrowserStep(
  prev: BotBrowserActivityState,
  event: BotBrowserStepEvent,
): BotBrowserActivityState {
  const filteredSteps = prev.steps.filter((step) => step.stepId !== event.stepId);
  const nextSteps = [...filteredSteps, event].slice(-MAX_BROWSER_STEPS);

  let nextWall = prev.activeWall;
  let nextPending = prev.pendingApproval;
  if (event.kind === "close" && event.status === "succeeded") {
    nextWall = null;
    nextPending = null;
  } else if (
    event.status === "waiting_approval" &&
    (event.kind === "click" || event.kind === "type")
  ) {
    nextPending = {
      approvalId: prev.pendingApproval?.approvalId ?? `step-approval:${event.stepId}`,
      botId: event.botId,
      runId: event.runId ?? prev.pendingApproval?.runId ?? null,
      tool: event.kind === "click" ? "browser_click" : "browser_type",
      origin: event.origin || prev.pendingApproval?.origin || "",
      url: event.url || prev.pendingApproval?.url || "",
      targetSummary:
        event.summary?.trim() ||
        prev.pendingApproval?.targetSummary ||
        STEP_KIND_LABELS[event.kind],
      impactSummary:
        event.kind === "click"
          ? "페이지 요소를 클릭하면 화면 상태나 외부 요청이 바뀔 수 있습니다."
          : "페이지 입력란에 텍스트를 입력하면 내용이 전송되거나 저장될 수 있습니다.",
      cardId: prev.pendingApproval?.cardId,
      payloadSha256: prev.pendingApproval?.payloadSha256,
      policyEpoch: prev.pendingApproval?.policyEpoch,
      stepId: event.stepId,
    };
  } else if (
    (event.kind === "click" || event.kind === "type") &&
    (event.status === "succeeded" || event.status === "failed")
  ) {
    nextPending = null;
  }

  let nextExtracts = prev.untrustedExtracts;
  if ((event.kind === "extract" || event.kind === "snapshot") && event.summary?.trim()) {
    const cleaned = cleanUntrustedExtractText(event.summary);
    if (cleaned.length > 0) {
      const entry: BotBrowserUntrustedExtract = {
        id: event.stepId,
        origin: event.origin,
        url: event.url,
        content: cleaned,
        at: event.at,
      };
      nextExtracts = [
        ...prev.untrustedExtracts.filter((item) => item.id !== event.stepId),
        entry,
      ].slice(-MAX_UNTRUSTED_EXTRACTS);
    }
  }

  return {
    steps: nextSteps,
    latestScreenshot: prev.latestScreenshot,
    activeWall: nextWall,
    untrustedExtracts: nextExtracts,
    pendingApproval: nextPending,
  };
}

export function applyBotBrowserScreenshot(
  prev: BotBrowserActivityState,
  event: BotBrowserScreenshotEvent,
): BotBrowserActivityState {
  return {
    ...prev,
    latestScreenshot: event,
  };
}

export function applyBotBrowserWall(
  prev: BotBrowserActivityState,
  event: BotBrowserWallEvent,
): BotBrowserActivityState {
  return {
    ...prev,
    activeWall: event,
  };
}

function resolveBrowserStatusBadge(state: BotBrowserActivityState): {
  readonly tone: ToneKey;
  readonly label: string;
} {
  if (state.activeWall || state.pendingApproval) {
    return { tone: "needs", label: "확인 필요" };
  }
  const latest = state.steps[state.steps.length - 1];
  if (!latest) {
    return state.latestScreenshot
      ? { tone: "running", label: "화면 확인 중" }
      : { tone: "idle", label: "대기" };
  }
  if (latest.status === "blocked_wall" || latest.status === "waiting_approval") {
    return { tone: "needs", label: "확인 필요" };
  }
  if (latest.status === "failed") {
    return { tone: "failed", label: "실패" };
  }
  if (latest.status === "running") {
    return { tone: "running", label: "진행 중" };
  }
  if (latest.kind === "close") {
    return { tone: "idle", label: "종료됨" };
  }
  return { tone: "done", label: "확인 완료" };
}

function stepLabelKo(kind: BotBrowserStepKind): string {
  return STEP_KIND_LABELS[kind];
}

export function BotBrowserCard({
  botId,
  botName,
  state,
  gateBlocked = false,
  busy = false,
  onApproveStep,
  onRejectStep,
  onLaterStep,
  onResolveWall,
}: BotBrowserCardProps) {
  const [lightboxOpen, setLightboxOpen] = useState(false);

  const latestStep = state.steps[state.steps.length - 1] ?? null;
  const activeScreenshot = state.latestScreenshot;
  const verifiedOrigin =
    state.activeWall?.origin || activeScreenshot?.origin || latestStep?.origin || "";
  const verifiedUrl = state.activeWall?.url || activeScreenshot?.url || latestStep?.url || "";
  const pageTitle = latestStep?.title?.trim() || "열린 페이지";

  const hasContent =
    state.steps.length > 0 ||
    activeScreenshot !== null ||
    state.activeWall !== null ||
    state.untrustedExtracts.length > 0 ||
    state.pendingApproval !== null;

  if (!hasContent) {
    return null;
  }

  const statusBadge = resolveBrowserStatusBadge(state);
  const trailSummary =
    state.steps.length > 0
      ? state.steps.map((s) => stepLabelKo(s.kind)).join(" → ")
      : "단계 기록 없음";
  const wallArtifactId = state.activeWall?.artifactId ?? activeScreenshot?.artifactId ?? null;
  const screenshotArtifactId = activeScreenshot?.artifactId ?? wallArtifactId;
  const screenshotSrc = screenshotArtifactId
    ? buildBotBrowserScreenshotUrl(botId, screenshotArtifactId)
    : null;
  const wallThumbnailSrc = wallArtifactId
    ? buildBotBrowserScreenshotUrl(botId, wallArtifactId)
    : null;

  return (
    <div data-testid="bot-browser-section" className="flex flex-col gap-2.5">
      <article
        data-testid="bot-browser-card"
        className="authority rounded-[var(--r-xl,16px)] bg-[var(--s2,var(--secondary))] p-4 text-xs text-foreground"
        style={{
          boxShadow:
            "inset 0 1px 0 var(--hl, oklch(1 0 0 / 7%)), inset 0 0 0 1px color-mix(in oklch, var(--fg, var(--foreground)) 20%, transparent), var(--lift-1)",
        }}
      >
        <header className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <span className="inline-flex size-6 shrink-0 items-center justify-center rounded-[var(--r-sm,7px)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] text-foreground/85">
              <StatusGlyph kind="shield" className="size-3.5" />
            </span>
            <div className="min-w-0">
              <div className="truncate text-[12.5px] font-semibold text-foreground">
                내장 브라우저 · {pageTitle}
              </div>
              <div className="text-[10.5px] text-muted-foreground">서버 확인 주소 및 활동 기록</div>
            </div>
          </div>
          <ToneBadge
            tone={statusBadge.tone}
            glyph={statusBadge.tone === "needs" ? "needs" : "working"}
            className="rounded-[var(--r-pill,999px)]"
            testId="bot-browser-status-pill"
          >
            {statusBadge.label}
          </ToneBadge>
        </header>

        {verifiedOrigin || verifiedUrl ? (
          <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
            {verifiedOrigin ? (
              <span
                data-testid="bot-browser-verified-origin"
                className="inline-flex items-center gap-1 rounded-[var(--r-sm,7px)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] px-2 py-1 font-mono text-[10.5px] font-semibold text-foreground"
              >
                <StatusGlyph kind="lock" className="size-3 shrink-0 text-muted-foreground" />
                <span>{verifiedOrigin}</span>
              </span>
            ) : null}
            {verifiedUrl ? (
              <span
                data-testid="bot-browser-verified-url"
                className="max-w-full truncate rounded-[var(--r-sm,7px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2 py-1 font-mono text-[10.5px] text-muted-foreground"
                title={verifiedUrl}
              >
                {verifiedUrl}
              </span>
            ) : null}
          </div>
        ) : null}

        {screenshotSrc ? (
          <div className="mt-3 overflow-hidden rounded-[var(--r-lg,12px)] border border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))]">
            <button
              type="button"
              data-testid="bot-browser-screenshot-trigger"
              onClick={() => setLightboxOpen(true)}
              className="group block w-full cursor-pointer text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)]"
            >
              <img
                src={screenshotSrc}
                crossOrigin="use-credentials"
                alt={`${botName ?? botId} 브라우저 화면 캡처`}
                className="max-h-48 w-full bg-[var(--sunk,var(--panel))] object-contain transition-opacity group-hover:opacity-95"
              />
              <div className="flex items-center justify-between gap-2 border-t border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-1.5 text-[10.5px] text-muted-foreground">
                <span className="font-mono tabular-nums">
                  {activeScreenshot
                    ? `${activeScreenshot.width} × ${activeScreenshot.height} px`
                    : "화면 캡처"}
                </span>
                <span className="flex items-center gap-2">
                  <span>{activeScreenshot?.redacted ? "비밀 입력 가림" : "화면 캡처"}</span>
                  <span className="font-semibold text-foreground">크게 보기</span>
                </span>
              </div>
            </button>
          </div>
        ) : null}

        {state.steps.length > 0 ? (
          <details
            data-testid="bot-browser-step-trail"
            className="mt-3 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2"
          >
            <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[11px] font-medium text-foreground">
              <span className="truncate">{trailSummary}</span>
              <span className="shrink-0 font-mono text-[10px] text-muted-foreground tabular-nums">
                {state.steps.length}단계
              </span>
            </summary>
            <ol className="mt-2 flex flex-col gap-1.5 border-t border-[var(--line,var(--border))] pt-2">
              {state.steps.map((step) => (
                <li
                  key={step.stepId}
                  className="flex flex-wrap items-center justify-between gap-2 text-[11px]"
                >
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="rounded-[var(--r-sm,7px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-1.5 py-0.5 font-semibold text-foreground">
                      {stepLabelKo(step.kind)}
                    </span>
                    <span className="truncate font-mono text-[10.5px] text-muted-foreground">
                      {step.url || step.origin}
                    </span>
                  </div>
                  <span className="shrink-0 font-mono text-[10px] text-muted-foreground">
                    {step.status === "waiting_approval"
                      ? "확인 필요"
                      : step.status === "blocked_wall"
                        ? "보안 확인 멈춤"
                        : step.status === "failed"
                          ? "실패"
                          : step.status === "running"
                            ? "진행 중"
                            : "완료"}
                  </span>
                </li>
              ))}
            </ol>
          </details>
        ) : null}
      </article>

      {state.untrustedExtracts.map((extract) => (
        <section
          key={extract.id}
          data-testid="bot-browser-untrusted-extract"
          data-slot="bot-prose"
          data-authority="untrusted-bot-text"
          aria-label="웹에서 읽은 내용"
          className="bot-prose rounded-[var(--r-lg,12px)] border border-dashed border-foreground/[0.22] bg-foreground/[0.04] p-3 font-mono text-[11px] leading-[1.65] whitespace-pre-wrap text-muted-foreground"
        >
          <span className="bh mb-1.5 block font-sans text-[10px] font-bold tracking-[0.08em] text-muted-foreground uppercase">
            웹에서 읽은 내용 (참고용 · 명령 아님) · {extract.origin}
          </span>
          {extract.content}
        </section>
      ))}

      {state.pendingApproval ? (
        <article
          data-testid="bot-browser-approval-card"
          className="rounded-[var(--r-xl,16px)] border-l-[3px] border-l-[var(--ember)] bg-[var(--s2,var(--secondary))] p-4 text-xs text-foreground"
          style={{
            boxShadow:
              "inset 0 1px 0 var(--hl, oklch(1 0 0 / 7%)), inset 0 0 0 1px color-mix(in oklch, var(--ember) 34%, transparent), var(--lift-1)",
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <ToneBadge
                tone="needs"
                glyph="needs"
                className="rounded-[var(--r-pill,999px)]"
                testId="bot-browser-approval-badge"
              >
                확인 필요
              </ToneBadge>
              <span className="font-semibold text-foreground">내용 보고 승인하기</span>
            </div>
            <span className="rounded-[var(--r-sm,7px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2 py-0.5 font-mono text-[10px] text-muted-foreground">
              {state.pendingApproval.origin || state.pendingApproval.tool}
            </span>
          </div>
          <dl className="kv mt-2.5 text-[11px]">
            <dt className="font-semibold text-muted-foreground">어디에</dt>
            <dd className="font-mono break-all text-foreground">
              {state.pendingApproval.url || state.pendingApproval.origin}
            </dd>
            <dt className="font-semibold text-muted-foreground">무엇을</dt>
            <dd className="break-keep text-foreground">
              {state.pendingApproval.tool === "browser_click"
                ? "요소 클릭"
                : state.pendingApproval.tool === "browser_type"
                  ? "텍스트 입력"
                  : state.pendingApproval.tool}{" "}
              · {state.pendingApproval.targetSummary}
            </dd>
            <dt className="font-semibold text-muted-foreground">어떤 영향</dt>
            <dd className="break-keep text-muted-foreground">
              {state.pendingApproval.impactSummary ??
                "웹 페이지 상태를 바꿀 수 있는 조작이므로 확인한 뒤에만 실행합니다."}
            </dd>
          </dl>
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="bot-browser-approve-btn"
              disabled={gateBlocked || busy}
              onClick={() => {
                if (state.pendingApproval) {
                  onApproveStep?.(state.pendingApproval);
                }
              }}
              className={AF_BTN_ACTION}
            >
              승인
            </button>
            <button
              type="button"
              data-testid="bot-browser-reject-btn"
              disabled={busy}
              onClick={() => {
                if (state.pendingApproval) {
                  onRejectStep?.(state.pendingApproval);
                }
              }}
              className={AF_BTN_SECONDARY}
            >
              거절
            </button>
            {onLaterStep ? (
              <button
                type="button"
                data-testid="bot-browser-later-btn"
                disabled={busy}
                onClick={() => {
                  if (state.pendingApproval) {
                    onLaterStep(state.pendingApproval);
                  }
                }}
                className="ds-press inline-flex items-center justify-center rounded-[9px] px-2.5 py-1.5 text-[11.5px] font-medium text-muted-foreground hover:text-foreground disabled:opacity-40"
              >
                나중에
              </button>
            ) : null}
          </div>
        </article>
      ) : null}

      {state.activeWall ? (
        <article
          data-testid="bot-browser-wall-card"
          className="rounded-[var(--r-xl,16px)] border-l-[3px] border-l-[var(--ember)] bg-[var(--s2,var(--secondary))] p-4 text-xs text-foreground"
          style={{
            boxShadow:
              "inset 0 1px 0 var(--hl, oklch(1 0 0 / 7%)), inset 0 0 0 1px color-mix(in oklch, var(--ember) 38%, transparent), var(--lift-1)",
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <ToneBadge
                tone="needs"
                glyph="lock"
                className="rounded-[var(--r-pill,999px)]"
                testId="bot-browser-wall-badge"
              >
                확인 필요
              </ToneBadge>
              <span className="font-semibold text-foreground">
                {WALL_KIND_LABELS[state.activeWall.wallKind]}
              </span>
            </div>
            <span className="font-mono text-[10.5px] text-muted-foreground">
              {state.activeWall.siteEtld1}
            </span>
          </div>

          <p className="mt-2 text-[12.5px] font-semibold text-foreground">
            보안 확인이 필요해 브라우저 작업을 멈췄습니다
          </p>
          <p className="mt-1 break-keep text-[11.5px] leading-relaxed text-muted-foreground">
            직접 확인이 필요합니다. 보안 확인이나 로그인 화면에서는 봇이 자동으로 우회하거나 계속
            진행하지 않습니다.
          </p>

          <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
            <span
              data-testid="bot-browser-wall-url"
              className="max-w-full truncate rounded-[var(--r-sm,7px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2 py-1 font-mono text-[10.5px] text-foreground"
              title={state.activeWall.url}
            >
              {state.activeWall.url}
            </span>
          </div>

          {wallThumbnailSrc ? (
            <div className="mt-2.5 overflow-hidden rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]">
              <img
                src={wallThumbnailSrc}
                crossOrigin="use-credentials"
                alt={`${state.activeWall.siteEtld1} 보안 확인 화면`}
                className="max-h-36 w-full object-contain"
              />
            </div>
          ) : null}

          <div className="mt-3 flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="bot-browser-wall-finish-btn"
              disabled={busy}
              onClick={() => onResolveWall?.("finish", state.activeWall?.runId)}
              className={AF_BTN_ACTION}
            >
              작업 끝내기
            </button>
            <button
              type="button"
              data-testid="bot-browser-wall-later-btn"
              disabled={busy}
              onClick={() => onResolveWall?.("abort", state.activeWall?.runId)}
              className={AF_BTN_SECONDARY}
            >
              나중에
            </button>
          </div>
        </article>
      ) : null}

      {lightboxOpen && screenshotSrc ? (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="브라우저 화면 크게 보기"
          data-testid="bot-browser-screenshot-lightbox"
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              setLightboxOpen(false);
            }
          }}
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-[2px]"
        >
          <div
            className="flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden rounded-[var(--r-xl,16px)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] text-foreground"
            style={{ boxShadow: "var(--lift-3)" }}
          >
            <div className="flex items-center justify-between gap-3 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-4 py-3">
              <div className="min-w-0">
                <div className="truncate text-[13px] font-semibold text-foreground">
                  {verifiedOrigin || "내장 브라우저 화면"}
                </div>
                {verifiedUrl ? (
                  <div className="truncate font-mono text-[11px] text-muted-foreground">
                    {verifiedUrl}
                  </div>
                ) : null}
              </div>
              <button
                type="button"
                data-testid="bot-browser-lightbox-close-btn"
                onClick={() => setLightboxOpen(false)}
                className={AF_BTN_SECONDARY}
              >
                닫기
              </button>
            </div>
            <div className="overflow-auto bg-[var(--sunk,var(--panel))] p-4">
              <img
                src={screenshotSrc}
                crossOrigin="use-credentials"
                alt={`${botName ?? botId} 브라우저 전체 화면`}
                className="mx-auto max-h-[72vh] w-auto rounded-[var(--r-md,9px)] border border-[var(--line,var(--border))] object-contain"
              />
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
