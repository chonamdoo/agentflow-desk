import { cn } from "cn";
import type * as React from "react";
import { botProfile } from "@/lib/bot-profiles";

export type BotSilhouette = "circle" | "hex" | "drop" | "tri" | "cloud" | "shield" | "egg";

export type BotCharacterState =
  | "WORKING"
  | "NEEDS_YOU"
  | "BLOCKED"
  | "HUMAN_CONTROL"
  | "PAUSED"
  | "READY_TO_MERGE"
  | "CANCELLED"
  | "ESTOPPED"
  | "IDLE";

export type AgentHueIndex = 1 | 2 | 3 | 4 | 5 | 6 | 7;

export type BotGroundToken = "bg" | "s1" | "s2" | "s3" | "sunk" | "ember" | "fg";

const SMALL_MASTER_HEAD_PATH = "M50 5a43 43 0 1 1 0 86 43 43 0 0 1 0-86z";

export const BOT_SILHOUETTES: readonly BotSilhouette[] = [
  "circle",
  "hex",
  "drop",
  "tri",
  "cloud",
  "shield",
  "egg",
] as const;

export const BOT_SILHOUETTE_PATHS: Readonly<Record<BotSilhouette, string>> = {
  circle: "M50 6a44 44 0 1 1 0 88 44 44 0 0 1 0-88z",
  hex: "M50 5l36 20.5v49L50 95 14 74.5v-49z",
  drop: "M50 5c22 16 38 32 38 50a38 38 0 0 1-76 0C12 37 28 21 50 5z",
  tri: "M50 7c5 0 8 2 11 7l29 50c5 9 1 18-9 20H19c-10-2-14-11-9-20l29-50c3-5 6-7 11-7z",
  cloud:
    "M31 25a21 21 0 0 1 38-6 19 19 0 0 1 19 25 20 20 0 0 1-9 36 23 23 0 0 1-33 7 22 22 0 0 1-33-14 21 21 0 0 1 4-31 20 20 0 0 1 14-17z",
  shield: "M50 5l36 13v33c0 24-15 38-36 44C29 89 14 75 14 51V18z",
  egg: "M50 5c21 0 36 24 36 48a36 36 0 0 1-72 0C14 29 29 5 50 5z",
};

export const BOT_STATE_META: Readonly<
  Record<BotCharacterState, { pip: string; labelKo: string; labelEn: string }>
> = {
  WORKING: { pip: "var(--running)", labelKo: "실행 중", labelEn: "Working" },
  NEEDS_YOU: { pip: "var(--needs)", labelKo: "확인 필요", labelEn: "Needs you" },
  BLOCKED: { pip: "var(--failed)", labelKo: "막힘", labelEn: "Blocked" },
  HUMAN_CONTROL: {
    pip: "var(--human)",
    labelKo: "사람이 조작 중 · 봇 관측 차단",
    labelEn: "Human control",
  },
  PAUSED: { pip: "var(--idle)", labelKo: "멈춤", labelEn: "Paused" },
  READY_TO_MERGE: { pip: "var(--done)", labelKo: "머지 준비", labelEn: "Ready to merge" },
  CANCELLED: { pip: "var(--idle)", labelKo: "종료됨", labelEn: "Cancelled" },
  ESTOPPED: { pip: "var(--failed)", labelKo: "전체 봇 멈춤", labelEn: "E-Stopped" },
  IDLE: { pip: "var(--idle)", labelKo: "쉬는 중", labelEn: "Idle" },
};

export function botIdentity(seed: string): {
  silhouette: BotSilhouette;
  hueIndex: AgentHueIndex;
  hueVar: string;
} {
  let hash = 2166136261;
  for (let i = 0; i < seed.length; i += 1) {
    hash ^= seed.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  const index = Math.abs(hash) % BOT_SILHOUETTES.length;
  const hueIndex = (index + 1) as AgentHueIndex;
  return {
    silhouette: BOT_SILHOUETTES[index] ?? "circle",
    hueIndex,
    hueVar: `var(--agent-${hueIndex})`,
  };
}

function renderStandardEyes(state: BotCharacterState) {
  switch (state) {
    case "WORKING":
      return (
        <g className="af-bot-eye">
          <rect x="30" y="34" width="17" height="21.5" rx="8.5" />
          <rect x="54" y="28" width="15.5" height="19.5" rx="7.75" />
        </g>
      );
    case "NEEDS_YOU":
      return (
        <g className="af-bot-eye">
          <rect x="30" y="27" width="13.5" height="24" rx="6.75" />
          <rect x="55.5" y="22" width="12.5" height="22" rx="6.25" />
        </g>
      );
    case "BLOCKED":
      return (
        <g className="af-bot-eye">
          <rect x="28" y="41" width="20" height="6.5" rx="3.25" />
          <rect x="54" y="38" width="18" height="6.5" rx="3.25" />
        </g>
      );
    case "HUMAN_CONTROL":
      return (
        <g className="af-bot-eye">
          <rect x="24" y="35" width="52" height="15" rx="7.5" />
        </g>
      );
    case "PAUSED":
      return (
        <g className="af-bot-eye">
          <rect x="33" y="31" width="7.5" height="25" rx="3.75" />
          <rect x="57" y="31" width="7.5" height="25" rx="3.75" />
        </g>
      );
    case "READY_TO_MERGE":
      return (
        <g
          className="af-bot-eye"
          style={{ fill: "none", stroke: "var(--af-bot-ground, var(--s1))" }}
        >
          <path d="M29 46c3-8 14-8 17 0" fill="none" strokeWidth="6.5" strokeLinecap="round" />
          <path
            d="M54 41c2.8-7.5 13-7.5 15.6 0"
            fill="none"
            strokeWidth="6.5"
            strokeLinecap="round"
          />
        </g>
      );
    case "CANCELLED":
      return (
        <g className="af-bot-eye">
          <circle cx="38" cy="45" r="5.5" />
          <circle cx="62" cy="40" r="5" />
        </g>
      );
    case "ESTOPPED":
      return (
        <g
          className="af-bot-eye"
          style={{ fill: "none", stroke: "var(--af-bot-ground, var(--s1))" }}
        >
          <circle cx="38" cy="45" r="10" fill="none" strokeWidth="6" />
          <circle cx="62" cy="40" r="9" fill="none" strokeWidth="6" />
        </g>
      );
    case "IDLE":
      return (
        <g className="af-bot-eye">
          <rect x="30" y="40" width="17" height="11" rx="5.5" />
          <rect x="54" y="35" width="15.5" height="10" rx="5" />
        </g>
      );
  }
}

function renderSmallEyes(state: BotCharacterState) {
  switch (state) {
    case "WORKING":
      return (
        <g className="af-bot-eye">
          <rect x="21" y="31" width="22" height="28" rx="11" />
          <rect x="55" y="25" width="20" height="26" rx="10" />
        </g>
      );
    case "NEEDS_YOU":
      return (
        <g className="af-bot-eye">
          <rect x="23" y="24" width="18" height="31" rx="9" />
          <rect x="57" y="18" width="17" height="29" rx="8.5" />
        </g>
      );
    case "BLOCKED":
      return (
        <g className="af-bot-eye">
          <rect x="18" y="41" width="27" height="9" rx="4.5" />
          <rect x="53" y="37" width="25" height="9" rx="4.5" />
        </g>
      );
    case "HUMAN_CONTROL":
      return (
        <g className="af-bot-eye">
          <rect x="14" y="35" width="64" height="19" rx="9.5" />
        </g>
      );
    case "PAUSED":
      return (
        <g className="af-bot-eye">
          <rect x="26" y="29" width="10" height="32" rx="5" />
          <rect x="58" y="29" width="10" height="32" rx="5" />
        </g>
      );
    case "READY_TO_MERGE":
      return (
        <g
          className="af-bot-eye"
          style={{ fill: "none", stroke: "var(--af-bot-ground, var(--s1))" }}
        >
          <path d="M20 48c4-10 18-10 22 0" fill="none" strokeWidth="9" strokeLinecap="round" />
          <path
            d="M54 43c3.6-9.5 16.4-9.5 20 0"
            fill="none"
            strokeWidth="9"
            strokeLinecap="round"
          />
        </g>
      );
    case "CANCELLED":
      return (
        <g className="af-bot-eye">
          <circle cx="32" cy="46" r="7.5" />
          <circle cx="64" cy="41" r="7" />
        </g>
      );
    case "ESTOPPED":
      return (
        <g
          className="af-bot-eye"
          style={{ fill: "none", stroke: "var(--af-bot-ground, var(--s1))" }}
        >
          <circle cx="32" cy="46" r="12.5" fill="none" strokeWidth="8" />
          <circle cx="64" cy="41" r="11.5" fill="none" strokeWidth="8" />
        </g>
      );
    case "IDLE":
      return (
        <g className="af-bot-eye">
          <rect x="21" y="39" width="22" height="14" rx="7" />
          <rect x="55" y="34" width="20" height="13" rx="6.5" />
        </g>
      );
  }
}

export interface BotCharacterProps extends Omit<React.ComponentProps<"span">, "children"> {
  seed?: string;
  silhouette?: BotSilhouette;
  hueIndex?: AgentHueIndex;
  hue?: string;
  state?: BotCharacterState;
  size?: number;
  ground?: BotGroundToken | (string & {});
  showPip?: boolean;
  label?: string;
}

export function BotCharacter({
  seed,
  silhouette,
  hueIndex,
  hue,
  state = "WORKING",
  size = 32,
  ground = "s1",
  showPip = true,
  label,
  className,
  style,
  ...props
}: BotCharacterProps) {
  const profile = botProfile(seed);
  const derived = seed ? botIdentity(seed) : undefined;
  const resolvedSilhouette = silhouette ?? derived?.silhouette ?? "circle";
  const resolvedHue =
    hue ?? (hueIndex ? `var(--agent-${hueIndex})` : (derived?.hueVar ?? "var(--agent-1)"));
  const resolvedGround =
    ground === "bg" ||
    ground === "s1" ||
    ground === "s2" ||
    ground === "s3" ||
    ground === "sunk" ||
    ground === "ember" ||
    ground === "fg"
      ? `var(--${ground})`
      : ground;
  const meta = BOT_STATE_META[state];
  const compact = size <= 22;
  const decorative = label === undefined;
  const headPath = compact ? SMALL_MASTER_HEAD_PATH : BOT_SILHOUETTE_PATHS[resolvedSilhouette];
  const notchRadius = compact ? 23 : 20;
  const pipRadius = compact ? 16 : 13;

  const inner = (
    <svg
      viewBox="0 0 100 100"
      aria-hidden="true"
      overflow="visible"
      focusable="false"
      data-master={compact ? "small" : "standard"}
    >
      {profile ? (
        <>
          <image href={profile.light} width="100" height="100" className="dark:hidden" />
          <image href={profile.dark} width="100" height="100" className="hidden dark:inline" />
        </>
      ) : (
        <>
          <path className="af-bot-head" d={headPath} />
          {compact ? renderSmallEyes(state) : renderStandardEyes(state)}
        </>
      )}
      {showPip && (
        <>
          <circle className="af-bot-notch" cx="78" cy="78" r={notchRadius} />
          <circle
            data-slot="bot-character-pip"
            className="af-bot-pip"
            cx="78"
            cy="78"
            r={pipRadius}
          />
        </>
      )}
    </svg>
  );

  const sharedStyle = {
    "--af-bot-size": `${size}px`,
    "--af-bot-hue": resolvedHue,
    "--af-bot-ground": resolvedGround,
    "--pip": meta.pip,
    ...style,
  } as React.CSSProperties;

  if (!decorative) {
    return (
      <span
        data-slot="bot-character"
        data-state={state}
        data-silhouette={profile ? undefined : resolvedSilhouette}
        data-preset={profile?.seed}
        data-compact={compact ? "true" : undefined}
        role="img"
        aria-label={label}
        className={cn("af-bot", className)}
        style={sharedStyle}
        {...props}
      >
        {inner}
      </span>
    );
  }

  return (
    <span
      data-slot="bot-character"
      data-state={state}
      data-silhouette={profile ? undefined : resolvedSilhouette}
      data-preset={profile?.seed}
      data-compact={compact ? "true" : undefined}
      aria-hidden="true"
      className={cn("af-bot", className)}
      style={sharedStyle}
      {...props}
    >
      {inner}
    </span>
  );
}
