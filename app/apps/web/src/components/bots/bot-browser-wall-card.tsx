import type { BotBrowserWallEvent, BotBrowserWallKind } from "@codeden/contracts";
import { useState } from "react";
import { AF_BTN_SECONDARY, ToneBadge } from "./bot-design-tokens";

const WALL_KIND_LABELS: Record<BotBrowserWallKind, string> = {
  captcha: "보안 확인",
  two_factor: "2단계 인증",
  sign_in: "로그인 확인",
  interstitial: "사람 확인",
};

export interface BotBrowserWallCardProps {
  readonly wall: BotBrowserWallEvent | null;
  readonly waitingRunId: string | null;
  readonly thumbnailSrc: string | null;
  readonly busy: boolean;
  readonly error: string | null;
  readonly onStop?: (runId: string | null) => void;
}

export function BotBrowserWallCard({
  wall,
  waitingRunId,
  thumbnailSrc,
  busy,
  error,
  onStop,
}: BotBrowserWallCardProps) {
  const [laterWall, setLaterWall] = useState<string | null>(null);
  const runId = wall?.runId ?? waitingRunId;
  const wallKey = runId ?? wall?.at ?? null;
  if (wallKey === null) return null;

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
          나중에 하기로 했어요. 봇은 멈춘 채로 기다려요.
        </span>
        <span className="font-semibold">다시 보기</span>
      </button>
    );
  }

  return (
    <article
      data-testid="bot-browser-wall-card"
      className="rounded-[var(--r-xl)] bg-[var(--s2)] p-4 text-xs text-foreground"
      style={{
        boxShadow:
          "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--ember) 38%, transparent), var(--lift-1)",
      }}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <ToneBadge tone="needs" glyph="lock" testId="bot-browser-wall-badge">
            확인 필요
          </ToneBadge>
          <span className="font-semibold">
            {wall ? WALL_KIND_LABELS[wall.wallKind] : "사람 확인"}
          </span>
        </div>
        {wall ? (
          <span className="font-mono text-3xs text-muted-foreground">{wall.siteEtld1}</span>
        ) : null}
      </div>

      <p className="mt-2 text-xs font-semibold">보안 확인이 필요해 브라우저 작업을 멈췄습니다</p>
      <p className="mt-1 text-2xs leading-relaxed break-keep text-muted-foreground">
        직접 확인이 필요합니다. 보안 확인이나 로그인 화면에서는 봇이 자동으로 우회하거나 계속
        진행하지 않습니다.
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

      {error ? (
        <p
          role="alert"
          data-testid="bot-browser-wall-error"
          className="mt-2.5 break-keep text-destructive"
        >
          그만두지 못했어요. 봇은 아직 기다리고 있어요. {error}
        </p>
      ) : null}

      <div className="mt-3 flex flex-wrap items-center gap-2">
        <button
          type="button"
          data-testid="bot-browser-wall-later-btn"
          disabled={busy}
          onClick={() => setLaterWall(wallKey)}
          className={AF_BTN_SECONDARY}
        >
          나중에
        </button>
        <button
          type="button"
          data-testid="bot-browser-wall-abort-btn"
          disabled={busy}
          onClick={() => onStop?.(runId)}
          className={AF_BTN_SECONDARY}
        >
          그만두기
        </button>
      </div>
    </article>
  );
}
