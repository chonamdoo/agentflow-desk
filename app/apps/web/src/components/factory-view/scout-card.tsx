import type { ScoutStatus } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Check, Radar } from "lucide-react";
import type { CSSProperties } from "react";
import { HeldFollowUps } from "@/components/factory/held-follow-ups";
import { AREA_LABEL } from "@/components/factory/meta";
import { until } from "@/lib/format";
import { cn } from "@/lib/utils";

const PHASE_LABEL: Record<ScoutStatus["phase"], string> = {
  idle: "Idle",
  planning: "Planning the round",
  reviewing: "Area reviewers at work",
  filing: "Filing issues",
};

const DONE_TONE = { "--tone": "var(--done)" } as CSSProperties;
const RUNNING_TONE = { "--tone": "var(--running)" } as CSSProperties;

export function ScoutCard({ scout, projectId }: { scout: ScoutStatus; projectId: string }) {
  const active = scout.phase !== "idle";
  return (
    <div
      className={cn(
        "card border-dashed px-2.5 py-2 text-2xs",
        active &&
          "border-[color-mix(in_oklch,var(--running)_42%,transparent)] bg-[color-mix(in_oklch,var(--running)_6%,var(--s1))]",
      )}
      data-testid="factory-view-scout"
    >
      <div className="flex items-center gap-1.5">
        <Radar
          className={cn("size-3.5", active ? "text-[var(--running)]" : "text-fg4")}
          aria-hidden
        />
        {scout.sessionId ? (
          <Link
            to="/sessions/$sessionId"
            params={{ sessionId: scout.sessionId }}
            className="text-[length:var(--t-2xs)] font-medium hover:underline"
          >
            Scout
          </Link>
        ) : (
          <span className="text-[length:var(--t-2xs)] font-medium">Scout</span>
        )}
        <span className="font-mono text-3xs text-fg4">
          {active ? `round ${scout.rounds}` : `${scout.rounds} rounds`}
        </span>
      </div>
      <div className="mt-0.5 text-fg3">
        {PHASE_LABEL[scout.phase]}
        {active && ` · ${scout.findings} found · ${scout.filed} filed`}
        {!active && scout.nextRoundAt && ` · next ${until(scout.nextRoundAt, "en")}`}
      </div>
      {scout.lenses.length > 0 && (
        <ul className="mt-1.5 flex flex-wrap gap-1" aria-label="Area reviewers">
          {scout.lenses.map((l) => (
            <li key={l.area}>
              <Link
                to="/sessions/$sessionId"
                params={{ sessionId: l.sessionId }}
                className="chip px-1.5 py-0.5 text-[length:var(--t-2xs)] leading-4"
                data-tone={l.reported || l.active ? "" : undefined}
                style={l.reported ? DONE_TONE : l.active ? RUNNING_TONE : undefined}
                title={
                  l.reported
                    ? "Reported its findings"
                    : l.active
                      ? "Reviewing now"
                      : "Waiting to start"
                }
              >
                {l.reported ? (
                  <Check className="size-2.5" aria-hidden />
                ) : (
                  <span
                    className={cn(
                      "size-1.5 rounded-full",
                      l.active
                        ? "bg-[var(--running)] motion-safe:animate-pulse"
                        : "bg-[var(--idle)]",
                    )}
                  />
                )}
                {AREA_LABEL[l.area]}
              </Link>
            </li>
          ))}
        </ul>
      )}
      <HeldFollowUps projectId={projectId} held={scout.heldFollowUps} className="mt-1 block" />
    </div>
  );
}
