import type { CSSProperties } from "react";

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

export const BOT_SILHOUETTES: readonly BotSilhouette[] = [
  "circle",
  "hex",
  "drop",
  "tri",
  "cloud",
  "shield",
  "egg",
];

export const BOT_SILHOUETTE_PATHS: Record<BotSilhouette, string> = {
  circle: "M50 6a44 44 0 1 1 0 88 44 44 0 0 1 0-88z",
  hex: "M50 5l36 20.5v49L50 95 14 74.5v-49z",
  drop: "M50 5c22 16 38 32 38 50a38 38 0 0 1-76 0C12 37 28 21 50 5z",
  tri: "M50 7c5 0 8 2 11 7l29 50c5 9 1 18-9 20H19c-10-2-14-11-9-20l29-50c3-5 6-7 11-7z",
  cloud:
    "M31 25a21 21 0 0 1 38-6 19 19 0 0 1 19 25 20 20 0 0 1-9 36 23 23 0 0 1-33 7 22 22 0 0 1-33-14 21 21 0 0 1 4-31 20 20 0 0 1 14-17z",
  shield: "M50 5l36 13v33c0 24-15 38-36 44C29 89 14 75 14 51V18z",
  egg: "M50 5c21 0 36 24 36 48a36 36 0 0 1-72 0C14 29 29 5 50 5z",
};

const AGENT_HUE_TOKENS: readonly string[] = [
  "var(--agent-1, oklch(0.78 0.095 265))",
  "var(--agent-2, oklch(0.78 0.095 215))",
  "var(--agent-3, oklch(0.78 0.095 330))",
  "var(--agent-4, oklch(0.78 0.095 300))",
  "var(--agent-5, oklch(0.78 0.095 20))",
  "var(--agent-6, oklch(0.78 0.095 145))",
  "var(--agent-7, oklch(0.78 0.095 85))",
];

const PIP_TONE_BY_STATE: Record<BotCharacterState, string> = {
  WORKING: "var(--running, var(--status-running))",
  NEEDS_YOU: "var(--needs, var(--status-waiting))",
  BLOCKED: "var(--failed, var(--status-failed))",
  HUMAN_CONTROL: "var(--human, oklch(0.735 0.145 212))",
  PAUSED: "var(--idle, var(--status-idle))",
  READY_TO_MERGE: "var(--done, var(--status-done))",
  CANCELLED: "var(--idle, var(--status-idle))",
  ESTOPPED: "var(--failed, var(--status-failed))",
  IDLE: "var(--idle, var(--status-idle))",
};

const STATE_ARIA_LABELS: Record<BotCharacterState, string> = {
  WORKING: "working",
  NEEDS_YOU: "needs you",
  BLOCKED: "blocked",
  HUMAN_CONTROL: "human control — bot observation blocked",
  PAUSED: "paused",
  READY_TO_MERGE: "ready to merge",
  CANCELLED: "cancelled",
  ESTOPPED: "emergency stopped",
  IDLE: "idle",
};

function hashSeed(seed: string): number {
  let h = 2166136261;
  for (let i = 0; i < seed.length; i += 1) {
    h ^= seed.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return Math.abs(h);
}

export function resolveBotIdentity(seed: string): {
  silhouette: BotSilhouette;
  hue: string;
} {
  const lower = seed.toLowerCase();
  if (lower.includes("chief")) {
    return { silhouette: "shield", hue: AGENT_HUE_TOKENS[6] as string };
  }
  if (lower.includes("finance") || lower.includes("recon")) {
    return { silhouette: "drop", hue: AGENT_HUE_TOKENS[2] as string };
  }
  if (lower.includes("coder") || lower.includes("bridge")) {
    return { silhouette: "hex", hue: AGENT_HUE_TOKENS[1] as string };
  }
  if (lower.includes("shorts") || lower.includes("media") || lower.includes("producer")) {
    return { silhouette: "egg", hue: AGENT_HUE_TOKENS[3] as string };
  }
  if (lower.includes("research") || lower.includes("watch")) {
    return { silhouette: "cloud", hue: AGENT_HUE_TOKENS[5] as string };
  }
  const idx = hashSeed(seed || "agentflow-bot") % BOT_SILHOUETTES.length;
  return {
    silhouette: BOT_SILHOUETTES[idx] as BotSilhouette,
    hue: AGENT_HUE_TOKENS[idx] as string,
  };
}

export function deriveBotCharacterState(
  status?: string,
  computerState?: string,
): BotCharacterState {
  if (computerState === "human_control") return "HUMAN_CONTROL";
  if (computerState === "wall_wait") return "NEEDS_YOU";
  if (status === "estopped") return "ESTOPPED";
  if (status === "blocked") return "BLOCKED";
  if (status === "paused") return "PAUSED";
  if (status === "waiting") return "NEEDS_YOU";
  if (
    status === "thinking" ||
    status === "browsing" ||
    status === "delegating" ||
    computerState === "bot_control"
  ) {
    return "WORKING";
  }
  return "IDLE";
}

function renderEyes(state: BotCharacterState, ground: string) {
  switch (state) {
    case "WORKING":
      return (
        <g fill={ground}>
          <rect x="30" y="34" width="17" height="21.5" rx="8.5" />
          <rect x="54" y="28" width="15.5" height="19.5" rx="7.75" />
        </g>
      );
    case "NEEDS_YOU":
      return (
        <g fill={ground}>
          <rect x="30" y="27" width="13.5" height="24" rx="6.75" />
          <rect x="55.5" y="22" width="12.5" height="22" rx="6.25" />
        </g>
      );
    case "BLOCKED":
      return (
        <g fill={ground}>
          <rect x="28" y="41" width="20" height="6.5" rx="3.25" />
          <rect x="54" y="38" width="18" height="6.5" rx="3.25" />
        </g>
      );
    case "HUMAN_CONTROL":
      return (
        <g fill={ground}>
          <rect x="24" y="35" width="52" height="15" rx="7.5" />
        </g>
      );
    case "PAUSED":
      return (
        <g fill={ground}>
          <rect x="33" y="31" width="7.5" height="25" rx="3.75" />
          <rect x="57" y="31" width="7.5" height="25" rx="3.75" />
        </g>
      );
    case "READY_TO_MERGE":
      return (
        <g fill="none" stroke={ground}>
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
        <g fill={ground}>
          <circle cx="38" cy="45" r="5.5" />
          <circle cx="62" cy="40" r="5" />
        </g>
      );
    case "ESTOPPED":
      return (
        <g fill="none" stroke={ground}>
          <circle cx="38" cy="45" r="10" fill="none" strokeWidth="6" />
          <circle cx="62" cy="40" r="9" fill="none" strokeWidth="6" />
        </g>
      );
    case "IDLE":
      return (
        <g fill={ground}>
          <rect x="30" y="40" width="17" height="11" rx="5.5" />
          <rect x="54" y="35" width="15.5" height="10" rx="5" />
        </g>
      );
  }
}

export interface BotCharacterProps {
  readonly seed: string;
  readonly state: BotCharacterState;
  readonly size?: number;
  readonly ground?: string;
  readonly silhouette?: BotSilhouette;
  readonly hue?: string;
  readonly showPip?: boolean;
  readonly className?: string;
  readonly testId?: string;
}

export function BotCharacter({
  seed,
  state,
  size = 24,
  ground = "var(--s1, var(--card))",
  silhouette,
  hue,
  showPip = true,
  className,
  testId,
}: BotCharacterProps) {
  const identity = resolveBotIdentity(seed);
  const resolvedSilhouette = silhouette ?? identity.silhouette;
  const resolvedHue = hue ?? identity.hue;
  const pipColor = PIP_TONE_BY_STATE[state];
  const pipPercent = size <= 20 ? "40%" : "32%";

  const rootStyle: CSSProperties = {
    width: size,
    height: size,
  };

  return (
    <span
      data-testid={testId}
      data-bot-state={state}
      data-bot-silhouette={resolvedSilhouette}
      className={`relative inline-block shrink-0 ${className ?? ""}`}
      style={rootStyle}
      role="img"
      aria-label={`AgentFlow bot — ${STATE_ARIA_LABELS[state]}`}
    >
      <svg
        viewBox="0 0 100 100"
        aria-hidden="true"
        overflow="visible"
        className="block h-full w-full"
      >
        <path d={BOT_SILHOUETTE_PATHS[resolvedSilhouette]} fill={resolvedHue} />
        {renderEyes(state, ground)}
      </svg>
      {showPip ? (
        <i
          aria-hidden="true"
          className="absolute -right-[2%] -bottom-[2%] rounded-full"
          style={{
            width: pipPercent,
            height: pipPercent,
            background: pipColor,
            boxShadow: `0 0 0 max(1.5px, 7%) ${ground}`,
          }}
        />
      ) : null}
    </span>
  );
}
