import type { ReactNode } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { cn } from "@/lib/utils";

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

export function Badge({ kind, hint }: { kind: Kind; hint?: ReactNode }) {
  const isHuman = kind === "human" || kind === "scout" || kind === "humanOrScout";
  return (
    <span className={cn("nb", isHuman && "human", kind === "auto" && "auto")} data-authority={kind}>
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
