import type { SessionStatus } from "@codeden/contracts";
import { statusTone, type Tone } from "@/lib/format";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { cn } from "@/lib/utils";

type ExtendedTone = Tone | "needs" | "refusal" | "sealed" | "human" | "merged" | "taint";

const toneClass: Record<ExtendedTone, string> = {
  running: "bg-running",
  waiting: "bg-needs",
  needs: "bg-needs",
  done: "bg-done",
  failed: "bg-failed",
  idle: "bg-idle/70",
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
  const connectionLost = useLiveConnectionLost();
  const t = tone ?? (status ? statusTone[status] : "idle");
  return (
    <span
      data-slot="status-dot"
      data-tone={t}
      className={cn("relative inline-flex size-2 shrink-0", className)}
      aria-hidden
    >
      {t === "running" && !connectionLost && (
        <span className="absolute inset-0 animate-ping rounded-full bg-running/60 [animation-duration:1.8s]" />
      )}
      <span
        className={cn(
          "relative inline-block size-2 rounded-full",
          toneClass[t],
          (t === "waiting" || t === "needs") && "ring-[3px] ring-needs/20",
        )}
      />
    </span>
  );
}
