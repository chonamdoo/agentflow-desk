import { drainText, type FactoryStatus } from "@codeden/contracts";
import { Hourglass } from "lucide-react";
import type { CSSProperties } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { useI18n } from "@/lib/i18n";
import { pausedReasonLabel } from "./post-merge-watch";

const NEEDS_TONE = { "--tone": "var(--needs)" } as CSSProperties;

export function DrainChip({ f }: { f: FactoryStatus }) {
  const { lang } = useI18n();
  if (!f.drain) return null;
  const paused = f.loopState === "paused";
  const deadline = f.drain.deadline
    ? ` If work is still in flight at ${new Date(f.drain.deadline).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}, everything stops at once.`
    : "";
  return (
    <span
      className="chip max-w-full min-w-0 py-0.5"
      data-tone=""
      style={NEEDS_TONE}
      data-testid="factory-drain"
    >
      <Hourglass className="size-3 shrink-0" aria-hidden />
      <span className="shrink-0">{drainText(f.drain.inFlight)}</span>
      {paused && (
        <span className="truncate font-normal">
          · {f.pausedReason ? pausedReasonLabel(f.pausedReason, lang === "ko", "paused") : "paused"}
        </span>
      )}
      <InfoHint label="draining">
        {`Finishing current work, then stopping: no new issues, builds or scout rounds start, while the work in flight carries on until it merges, fails or needs you. Then the factory stops by itself. Resume cancels it; Stop now stops everything at once.${deadline}`}
      </InfoHint>
    </span>
  );
}
