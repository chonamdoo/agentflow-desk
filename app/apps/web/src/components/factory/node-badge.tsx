import type { ReactNode } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { cn } from "@/lib/utils";

/** The small label on a pipeline diagram node: who does the step (§10.1). */
export type Kind =
  | "human"
  | "humanOrScout"
  | "llm"
  | "agent"
  | "workspace"
  | "auto"
  | "scout"
  | "checks";

const KIND_LABEL: Record<Kind, string> = {
  human: "Human",
  humanOrScout: "Human or scout",
  llm: "LLM call",
  agent: "Agent",
  workspace: "Workspace agent",
  auto: "Auto-merge",
  scout: "Scout",
  checks: "CI checks",
};

/** `hint` turns the label into a tooltip that explains it. */
export function Badge({ kind, hint }: { kind: Kind; hint?: ReactNode }) {
  return (
    <span
      className={cn(
        "absolute -top-2 left-1/2 -translate-x-1/2 rounded-full border bg-[var(--s3,var(--card))] px-2 font-mono text-[9.5px] leading-4 whitespace-nowrap shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]",
        kind === "human" || kind === "scout" || kind === "humanOrScout"
          ? "border-[color-mix(in_oklch,var(--fg,var(--foreground))_40%,transparent)] text-[var(--fg,var(--foreground))]"
          : kind === "auto"
            ? "border-[color-mix(in_oklch,var(--done,var(--status-done))_50%,transparent)] text-[var(--done,var(--status-done))]"
            : "border-[var(--line-2,var(--border))] text-[var(--fg3,var(--muted-foreground))]",
      )}
    >
      {hint ? (
        <InfoHint label={KIND_LABEL[kind]} term={KIND_LABEL[kind]}>
          {hint}
        </InfoHint>
      ) : (
        KIND_LABEL[kind]
      )}
    </span>
  );
}
