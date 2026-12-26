import type { CheckResult, CheckRunData, CheckStatus, ItemOf } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import {
  AlarmClockOff,
  ChevronRight,
  CircleCheck,
  CircleDashed,
  CircleSlash,
  CircleX,
  ListChecks,
  Loader2,
  Square,
} from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const look: Record<CheckStatus, { icon: typeof CircleCheck; tone: string }> = {
  pending: { icon: CircleDashed, tone: "text-muted-foreground/60" },
  running: { icon: Loader2, tone: "text-status-running animate-spin" },
  passed: { icon: CircleCheck, tone: "text-status-done" },
  failed: { icon: CircleX, tone: "text-status-failed" },
  timed_out: { icon: AlarmClockOff, tone: "text-status-failed" },
  cancelled: { icon: CircleSlash, tone: "text-muted-foreground" },
};

/** One check: its status, command and duration; its output opens below it. */
function CheckRow({ check }: { check: CheckResult }) {
  const { lang, t } = useI18n();
  const [open, setOpen] = useState(false);
  const l = look[check.status];
  const output = check.output?.trim();
  const detail =
    check.status === "failed" && check.exitCode !== null ? `exit ${check.exitCode}` : null;
  return (
    <li>
      <button
        type="button"
        className={cn(
          "flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left text-2xs",
          output ? "hover:bg-accent/60" : "cursor-default",
        )}
        onClick={() => output && setOpen(!open)}
        aria-expanded={output ? open : undefined}
        aria-label={`${check.command}: ${t(`status.check.${check.status}`)}`}
      >
        <l.icon className={cn("size-3.5 shrink-0", l.tone)} />
        <code
          className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-foreground"
          title={check.command}
        >
          {check.command}
        </code>
        {detail && <span className="shrink-0 text-status-failed">{detail}</span>}
        {check.durationMs !== undefined && (
          <span className="shrink-0 tabular-nums text-muted-foreground">
            {duration(check.durationMs, lang)}
          </span>
        )}
        {output && (
          <ChevronRight
            className={cn("size-3 shrink-0 text-muted-foreground transition-transform", {
              "rotate-90": open,
            })}
          />
        )}
      </button>
      {open && output && (
        <pre className="mx-1.5 mt-0.5 mb-1 max-h-72 overflow-auto rounded-md bg-muted/50 px-2.5 py-2 font-mono text-[11px] whitespace-pre-wrap text-muted-foreground scroll-thin">
          {check.truncated ? `…\n${output}` : output}
        </pre>
      )}
    </li>
  );
}

/**
 * A check run after a turn (§9 Project checks): each of the session's checks with how it ended
 * and how long it took, its output on demand, and the run's outcome. While the checks run, Stop
 * ends the loop.
 */
export function CheckRunCard({
  item,
  data,
  sessionId,
}: {
  item: ItemOf<"notice">;
  data: CheckRunData;
  sessionId: string;
}) {
  const client = useClient();
  const { t } = useI18n();
  const stop = useMutation({
    mutationFn: () => client.interrupt(sessionId),
    onError: (e) => toast.error(t("checkRun.stopError"), { description: e.message }),
  });
  const running = item.status === "in_progress";
  const failed = data.outcome !== undefined && data.outcome !== "passed";
  const checks = data.checks.map((check, index) => ({ key: `${index}:${check.command}`, check }));
  return (
    <div
      className={cn(
        "rounded-xl border px-2.5 py-2 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]",
        failed
          ? "border-[color-mix(in_oklch,var(--failed,var(--status-failed))_32%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_6%,var(--s1,var(--card)))]"
          : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]",
      )}
      data-testid="check-run-card"
    >
      <div className="flex items-center gap-2 px-1.5 pb-0.5 text-2xs text-muted-foreground">
        <ListChecks className="size-3.5 shrink-0" />
        <span className="min-w-0 flex-1 truncate">{item.message}</span>
        {data.round > 0 && (
          <span className="shrink-0 tabular-nums">
            {t("checkRun.round", { round: data.round, max: data.maxRounds })}
          </span>
        )}
        {running && (
          <Button
            size="sm"
            variant="ghost"
            className="h-6 gap-1 px-2 text-2xs"
            disabled={stop.isPending}
            onClick={() => stop.mutate()}
          >
            <Square className="size-2.5 fill-current" /> {t("sessionMenu.stop")}
          </Button>
        )}
      </div>
      <ul>
        {checks.map(({ key, check }) => (
          <CheckRow key={key} check={check} />
        ))}
      </ul>
    </div>
  );
}
