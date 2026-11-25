import type { FactoryStatus } from "@codeden/contracts";
import { Hourglass, Unplug } from "lucide-react";
import type { CSSProperties } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { cn } from "@/lib/utils";
import { PROVIDER_WAIT_HELP, WIP_HELP, wipLabel } from "./meta";

const NEEDS_TONE = { "--tone": "var(--needs)" } as CSSProperties;

export function WipChip({ f, className }: { f: FactoryStatus; className?: string }) {
  const { holding, note } = f.wip;
  if (!holding && !note) return null;
  return (
    <>
      {holding && (
        <span
          className={cn("chip max-w-full min-w-0 py-0.5", className)}
          data-tone=""
          style={NEEDS_TONE}
          data-testid="factory-wip"
        >
          <Hourglass className="size-3 shrink-0" aria-hidden />
          <span className="truncate">{wipLabel(f.wip)}</span>
          <InfoHint label="finishing open work">
            {`New builds and the scout wait until a pull request merges or closes. ${WIP_HELP}`}
          </InfoHint>
        </span>
      )}
      {note && (
        <span
          className={cn("chip max-w-full min-w-0 py-0.5", className)}
          data-tone=""
          style={NEEDS_TONE}
          data-testid="factory-wip-provider"
          title={note}
        >
          <Unplug className="size-3 shrink-0" aria-hidden />
          <span className="truncate">{note}</span>
          <InfoHint label="waiting on a provider">{PROVIDER_WAIT_HELP}</InfoHint>
        </span>
      )}
    </>
  );
}
