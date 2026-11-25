import { cn } from "@/lib/utils";

export type BotSilhouette = "circle" | "hex" | "shield" | "drop" | "egg" | "cloud" | "triangle";
export type BotEyeState = "working" | "needs" | "idle" | "done" | "failed" | "human";

const HEAD_PATHS: Record<BotSilhouette, string> = {
  circle: "M50 6a44 44 0 1 1 0 88 44 44 0 0 1 0-88z",
  hex: "M50 5l36 20.5v49L50 95 14 74.5v-49z",
  shield: "M50 5l36 13v33c0 24-15 38-36 44C29 89 14 75 14 51V18z",
  drop: "M50 5c22 16 38 32 38 50a38 38 0 0 1-76 0C12 37 28 21 50 5z",
  egg: "M50 5c21 0 36 24 36 48a36 36 0 0 1-72 0C14 29 29 5 50 5z",
  cloud:
    "M31 25a21 21 0 0 1 38-6 19 19 0 0 1 19 25 20 20 0 0 1-9 36 23 23 0 0 1-33 7 22 22 0 0 1-33-14 21 21 0 0 1 4-31 20 20 0 0 1 14-17z",
  triangle: "M50 7c5 0 8 2 11 7l29 50c5 9 1 18-9 20H19c-10-2-14-11-9-20l29-50c3-5 6-7 11-7z",
};

const PIP_COLORS: Record<BotEyeState, string> = {
  working: "var(--running, var(--status-running))",
  needs: "var(--needs, var(--status-waiting))",
  idle: "var(--idle, var(--status-idle))",
  done: "var(--done, var(--status-done))",
  failed: "var(--failed, var(--status-failed))",
  human: "var(--human, var(--status-running))",
};

function BotEyes({ state, ground }: { state: BotEyeState; ground: string }) {
  if (state === "human") {
    return (
      <g fill={ground}>
        <rect x="24" y="35" width="52" height="15" rx="7.5" />
      </g>
    );
  }
  if (state === "done") {
    return (
      <g fill="none" stroke={ground} strokeWidth="6.5" strokeLinecap="round">
        <path d="M29 46c3-8 14-8 17 0" />
        <path d="M54 41c2.8-7.5 13-7.5 15.6 0" />
      </g>
    );
  }
  if (state === "failed") {
    return (
      <g fill={ground}>
        <rect x="28" y="41" width="20" height="6.5" rx="3.25" />
        <rect x="54" y="38" width="18" height="6.5" rx="3.25" />
      </g>
    );
  }
  if (state === "needs") {
    return (
      <g fill={ground}>
        <rect x="30" y="27" width="13.5" height="24" rx="6.75" />
        <rect x="55.5" y="22" width="12.5" height="22" rx="6.25" />
      </g>
    );
  }
  if (state === "idle") {
    return (
      <g fill={ground}>
        <rect x="30" y="40" width="17" height="11" rx="5.5" />
        <rect x="54" y="35" width="15.5" height="10" rx="5" />
      </g>
    );
  }
  return (
    <g fill={ground}>
      <rect x="30" y="34" width="17" height="21.5" rx="8.5" />
      <rect x="54" y="28" width="15.5" height="19.5" rx="7.75" />
    </g>
  );
}

export function BotGlyph({
  silhouette = "circle",
  eyeState = "working",
  hue = "var(--agent-1, oklch(0.78 0.095 265))",
  ground = "var(--s1, var(--card))",
  size = 32,
  showPip = false,
  className,
}: {
  silhouette?: BotSilhouette;
  eyeState?: BotEyeState;
  hue?: string;
  ground?: string;
  size?: number;
  showPip?: boolean;
  className?: string;
}) {
  const pipSize = size <= 20 ? "40%" : "32%";
  return (
    <span
      className={cn("relative inline-block shrink-0", className)}
      style={{ width: size, height: size }}
      aria-hidden="true"
    >
      <svg viewBox="0 0 100 100" className="block size-full" overflow="visible" aria-hidden="true">
        <path d={HEAD_PATHS[silhouette]} fill={hue} />
        <BotEyes state={eyeState} ground={ground} />
      </svg>
      {showPip && (
        <i
          className="absolute -right-[2%] -bottom-[2%] rounded-full"
          style={{
            width: pipSize,
            height: pipSize,
            background: PIP_COLORS[eyeState],
            boxShadow: `0 0 0 2px ${ground}`,
          }}
        />
      )}
    </span>
  );
}
