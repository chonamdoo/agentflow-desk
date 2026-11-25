import type { SessionStatus } from "@codeden/contracts";
import { statusTone, type Tone } from "@/lib/format";
import { cn } from "@/lib/utils";

type ExtendedTone = Tone | "needs" | "refusal" | "sealed" | "human" | "merged" | "taint";

const toneClass: Record<ExtendedTone, string> = {
  running: "bg-status-running",
  waiting: "bg-status-waiting",
  needs: "bg-needs",
  done: "bg-status-done",
  failed: "bg-status-failed",
  idle: "bg-status-idle/70",
  refusal: "bg-refusal",
  sealed: "bg-sealed",
  human: "bg-human",
  merged: "bg-merged",
  taint: "bg-taint",
};

export function StatusDot({
  status,
  tone,
  className,
}: {
  status?: SessionStatus;
  tone?: ExtendedTone;
  className?: string;
}) {
  const t = tone ?? (status ? statusTone[status] : "idle");
  return (
    <span className={cn("relative inline-flex size-2 shrink-0", className)} aria-hidden>
      {t === "running" && (
        <span className="absolute inset-0 animate-ping rounded-full bg-status-running/60 [animation-duration:1.8s]" />
      )}
      <span
        className={cn(
          "relative inline-block size-2 rounded-full",
          toneClass[t],
          (t === "waiting" || t === "needs") && "ring-[3px] ring-status-waiting/20",
        )}
      />
    </span>
  );
}
