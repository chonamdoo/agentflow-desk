import type { BotBrowserWallEvent, BotBrowserWallKind } from "@codeden/contracts";
import { useState } from "react";
import { AF_BTN_ACTION, AF_BTN_SECONDARY, ToneBadge } from "./bot-design-tokens";

const WALL_TEXT: Record<BotBrowserWallKind, { need: string; after: string; other: string }> = {
  captcha: { need: "보안 확인이", after: "보안 확인을 마친", other: "보안 확인이" },
  two_factor: { need: "2단계 인증이", after: "인증한", other: "인증이" },
  sign_in: { need: "로그인이", after: "로그인한", other: "로그인이" },
  interstitial: { need: "사람 확인이", after: "확인한", other: "확인이" },
};

export interface BotBrowserWallError {
  readonly runId: string | null;
  readonly message: string;
}

export interface BotBrowserWallCardProps {
  readonly wall: BotBrowserWallEvent | null;
  readonly waitingRunId: string | null;
  readonly thumbnailSrc: string | null;
  readonly busy: boolean;
  readonly error: BotBrowserWallError | null;
  readonly onResolve?: (action: "finish" | "abort", runId: string | null) => void;
}

export function BotBrowserWallCard({
  wall,
  waitingRunId,
  thumbnailSrc,
  busy,
  error,
  onResolve,
}: BotBrowserWallCardProps) {
  const [laterWall, setLaterWall] = useState<string | null>(null);
  const runId = wall?.runId ?? waitingRunId;
  const wallKey = runId ?? wall?.at ?? null;
  if (wallKey === null) return null;
  const text = WALL_TEXT[wall?.wallKind ?? "interstitial"];

  if (laterWall === wallKey) {
    return (
      <button
        type="button"
        data-testid="bot-browser-wall-later-note"
        aria-expanded={false}
        onClick={() => setLaterWall(null)}
        className="flex w-full flex-wrap items-center gap-2 rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s2)] px-4 py-3 text-left text-xs text-foreground hover:bg-[var(--s3)]"
      >
        <ToneBadge tone="needs" glyph="lock">
          확인 필요
        </ToneBadge>
        <span className="min-w-0 flex-1 break-keep">
          {text.need} 필요해요. 봇은 멈춘 채로 기다려요.
        </span>
        <span className="font-semibold">펼치기</span>
      </button>
    );
  }

  return (
    <article
      data-testid="bot-browser-wall-card"
      data-part="ask"
      data-state="waiting"
      className="rounded-[var(--r-xl)] bg-[var(--s2)] p-4 text-xs text-foreground"
      style={{
        boxShadow:
          "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--ember) 38%, transparent), var(--lift-1)",
      }}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <ToneBadge tone="needs" glyph="lock" testId="bot-browser-wall-badge">
          확인 필요
        </ToneBadge>
        {wall ? (
          <span className="font-mono text-3xs text-muted-foreground">{wall.siteEtld1}</span>
        ) : null}
      </div>

      <p className="mt-2 text-xs font-semibold break-keep">{text.need} 필요해서 멈췄어요</p>
      <p className="mt-1 text-2xs leading-relaxed break-keep text-muted-foreground">
        봇은 비밀번호를 입력하거나 보안 확인을 건너뛰지 않아요. {text.after} 뒤 이 일을 이어서 하는
        기능은 없어요. {text.other} 필요 없는 방법으로 다시 시켜 주세요.
      </p>
      <p className="mt-1 text-2xs leading-relaxed break-keep text-muted-foreground">
        작업 끝내기는 끝낸 일로, 그만두기는 취소한 일로 남겨요.
      </p>

      {wall ? (
        <div
          data-testid="bot-browser-wall-url"
          className="mt-2.5 w-fit max-w-full truncate rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--s1)] px-2 py-1 font-mono text-3xs"
          title={wall.url}
        >
          {wall.url}
        </div>
      ) : null}

      {wall && thumbnailSrc ? (
        <div className="mt-2.5 overflow-hidden rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)]">
          <img
            src={thumbnailSrc}
            crossOrigin="use-credentials"
            alt={`${wall.siteEtld1} 보안 확인 화면`}
            className="max-h-36 w-full object-contain"
          />
        </div>
      ) : null}

      {error && error.runId === runId ? (
        <p
          role="alert"
          data-testid="bot-browser-wall-error"
          className="mt-2.5 break-keep text-destructive"
        >
          처리하지 못했어요. {error.message}
        </p>
      ) : null}

      <div className="mt-3 flex flex-wrap items-center gap-2">
        <button
          type="button"
          data-testid="bot-browser-wall-finish-btn"
          disabled={busy}
          onClick={() => onResolve?.("finish", runId)}
          className={AF_BTN_ACTION}
        >
          작업 끝내기
        </button>
        <button
          type="button"
          data-testid="bot-browser-wall-abort-btn"
          disabled={busy}
          onClick={() => onResolve?.("abort", runId)}
          className={AF_BTN_SECONDARY}
        >
          그만두기
        </button>
        <button
          type="button"
          data-testid="bot-browser-wall-later-btn"
          disabled={busy}
          onClick={() => setLaterWall(wallKey)}
          className={AF_BTN_SECONDARY}
        >
          나중에
        </button>
      </div>
    </article>
  );
}
