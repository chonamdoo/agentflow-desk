import { ChevronRight, Layers } from "lucide-react";
import { useEffect, useState } from "react";
import { ImageGallery, ImageThumbnail } from "@/components/common/image-viewer";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { summarizeWork, type WorkEntry, type WorkStep } from "@/lib/transcript/timeline";
import { cn } from "@/lib/utils";
import { isInternalOrchestrationTool } from "../working-card";
import { entryLabel, imageArtifacts, toolErrorSummary } from "./tool-meta";
import { ToolRow } from "./tool-row";

const isEntry = (s: WorkStep): s is WorkEntry =>
  s.kind !== "hook_run" && !isInternalOrchestrationTool(s);

/** Images produced by `generate_image` calls stay visible even when the group is collapsed. */
function GeneratedImages({ entries }: { entries: WorkEntry[] }) {
  const client = useClient();
  const ids = entries.flatMap(imageArtifacts);
  if (ids.length === 0) return null;
  const images = ids.map((id, i) => ({
    src: client.artifactUrl(id),
    name: ids.length > 1 ? `Generated image ${i + 1}` : "Generated image",
  }));
  return (
    <ImageGallery images={images}>
      <div className="mt-[var(--s2u)] ml-[var(--s6u)] flex flex-wrap gap-[var(--s2u)]">
        {ids.map((id, i) => (
          <ImageThumbnail
            key={id}
            index={i}
            className="group/img block overflow-hidden rounded-xl border border-border shadow-xs"
          >
            <img
              src={client.artifactUrl(id)}
              alt="Generated"
              className="h-40 w-auto object-cover transition-transform duration-300 group-hover/img:scale-[1.02]"
            />
          </ImageThumbnail>
        ))}
      </div>
    </ImageGallery>
  );
}

/** A group's visible work steps (hook runs are omitted from the transcript). */
function Steps({ sessionId, entries }: { sessionId: string; entries: WorkEntry[] }) {
  return entries.map((entry) => <ToolRow key={entry.id} sessionId={sessionId} entry={entry} />);
}

/**
 * Consecutive tool calls and reasoning of a turn, collapsed into one sentence ("Edited 2 files,
 * ran 3 commands and 4 more"). While live, the running step shows beneath. Opens by itself when
 * `focusItemId` (a search hit) is one of its steps.
 */
export function WorkGroup({
  sessionId,
  entries,
  live,
  focusItemId,
}: {
  sessionId: string;
  entries: WorkStep[];
  live: boolean;
  focusItemId?: string;
}) {
  const { lang, t } = useI18n();
  const work = entries.filter(isEntry);
  const holdsFocus = Boolean(focusItemId && work.some((e) => e.id === focusItemId));
  const [open, setOpen] = useState(holdsFocus);
  useEffect(() => {
    if (holdsFocus) setOpen(true);
  }, [holdsFocus]);
  if (work.length === 0) return null;
  if (work.length === 1 && work[0]) {
    return (
      <div>
        <ToolRow sessionId={sessionId} entry={work[0]} />
        <GeneratedImages entries={work} />
      </div>
    );
  }
  const current = live ? [...work].reverse().find((e) => e.status === "in_progress") : undefined;
  const failed = work.filter(
    (e) => e.status === "failed" || e.status === "declined" || Boolean(toolErrorSummary(e)),
  ).length;
  const lastFailed =
    !open && !current && failed > 0
      ? [...work]
          .reverse()
          .find(
            (e) => e.status === "failed" || e.status === "declined" || Boolean(toolErrorSummary(e)),
          )
      : undefined;
  const total = work.reduce((ms, e) => ms + (e.kind === "tool_call" ? (e.durationMs ?? 0) : 0), 0);
  const meta = [
    t(work.length === 1 ? "thread.work.step" : "thread.work.steps", { count: work.length }),
    ...(total > 0 ? [duration(total, lang)] : []),
  ].join(" · ");

  return (
    <div>
      <Button
        type="button"
        variant="ghost"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="group/wg flex h-[var(--sz-control-sm)] pointer-coarse:h-10 w-full min-w-0 justify-start gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s1_5u)] text-left text-[length:var(--t-ui)] font-normal transition-colors hover:bg-accent/50"
      >
        <span className="flex size-4 shrink-0 items-center justify-center text-muted-foreground">
          <Layers className="size-3.5" />
        </span>
        <span className="min-w-0 truncate text-muted-foreground">{summarizeWork(work)}</span>
        {failed > 0 && (
          <span className="shrink-0 rounded bg-status-failed/12 px-1.5 text-3xs font-medium text-status-failed">
            {t("thread.work.failedCount", { count: failed })}
          </span>
        )}
        <span className="ml-auto flex shrink-0 items-center gap-1.5 pl-[var(--s2u)]">
          <span className="text-3xs text-muted-foreground/60 tabular-nums">{meta}</span>
          <ChevronRight
            className={cn(
              "size-3 text-muted-foreground/60 transition-transform",
              open && "rotate-90",
            )}
          />
        </span>
      </Button>

      {open ? (
        <div className="relative mt-0.5 ml-[calc(var(--s3u)+var(--border-hairline))] border-l border-border pl-2.5">
          <Steps sessionId={sessionId} entries={work} />
        </div>
      ) : current ? (
        <div
          className="relative mt-0.5 ml-[calc(var(--s3u)+var(--border-hairline))] border-l border-border pl-2.5"
          title={t("thread.work.nowPrefix", { verb: entryLabel(current).verb })}
        >
          <ToolRow sessionId={sessionId} entry={current} />
        </div>
      ) : (
        lastFailed && (
          <div className="relative mt-0.5 ml-[calc(var(--s3u)+var(--border-hairline))] border-l border-status-failed/40 pl-2.5">
            <ToolRow sessionId={sessionId} entry={lastFailed} />
          </div>
        )
      )}
      <GeneratedImages entries={work} />
    </div>
  );
}
