import { ChevronRight, CircleX, FileDiff, Loader2 } from "lucide-react";
import { useMemo, useState } from "react";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import type { WorkEntry } from "@/lib/transcript/timeline";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { CommandOutput } from "./command-output";
import { useShownOutput } from "./cut-output";
import { entryIcon, entryLabel, toolErrorSummary } from "./tool-meta";
import { isHiddenMarker } from "./tool-summary";

export const MAX_TOOL_INPUT_PREVIEW_CHARS = 32_768;

export function formatToolInput(value: unknown): string | null {
  if (value === undefined) return null;
  let text: string | undefined;
  try {
    text = JSON.stringify(value, null, 2);
  } catch {
    text = String(value);
  }
  if (text === undefined) return null;
  if (text.length <= MAX_TOOL_INPUT_PREVIEW_CHARS) return text;
  let cut = MAX_TOOL_INPUT_PREVIEW_CHARS;
  const lastCode = text.charCodeAt(cut - 1);
  if (lastCode >= 0xd800 && lastCode <= 0xdbff) {
    cut -= 1;
  }
  return `${text.slice(0, cut)}\n…`;
}

function Details({ sessionId, entry }: { sessionId: string; entry: WorkEntry }) {
  const { t } = useI18n();
  const openTab = useLayoutStore((s) => s.openRightTab);
  const shown = useShownOutput(sessionId, entry);
  const rawInput =
    entry.kind === "tool_call" && entry.toolKind !== "command" && entry.toolKind !== "file_edit"
      ? entry.input
      : undefined;
  const formattedInput = useMemo(() => formatToolInput(rawInput), [rawInput]);
  const error = entry.kind === "tool_call" ? entry.error : undefined;
  const shownError = shown.reason && isHiddenMarker(error?.message) ? undefined : error;
  if (entry.kind === "reasoning") {
    return (
      <p className="text-[length:var(--t-ui)] leading-relaxed whitespace-pre-wrap wrap-break-word text-muted-foreground italic">
        {entry.text || entry.summary}
      </p>
    );
  }
  switch (entry.toolKind) {
    case "command":
      return (
        <div>
          <CommandOutput
            command={entry.command}
            output={shown.text}
            running={entry.status === "in_progress"}
            exitCode={entry.exitCode}
            cwd={entry.cwd}
            notice={shown.notice}
            hidden={shown.reason !== null}
          />
          {shownError && (
            <p className="mt-1.5 font-mono text-[length:var(--t-2xs)] text-status-failed">
              {shownError.message}
            </p>
          )}
        </div>
      );
    case "file_edit":
      return (
        <div className="overflow-hidden rounded-lg border border-border">
          {entry.changes.map((c) => (
            <div
              key={c.path}
              className="flex items-center gap-2 border-b border-border px-3 py-1.5 font-mono text-2xs last:border-0"
            >
              <span
                className={cn(
                  "w-3 text-center",
                  c.change === "add"
                    ? "text-diff-add"
                    : c.change === "delete"
                      ? "text-diff-del"
                      : "text-status-waiting",
                )}
              >
                {c.change === "add" ? "A" : c.change === "delete" ? "D" : "M"}
              </span>
              <span className="min-w-0 flex-1 truncate">{c.path}</span>
              <span className="text-diff-add tabular-nums">+{c.additions ?? 0}</span>
              <span className="text-diff-del tabular-nums">−{c.deletions ?? 0}</span>
            </div>
          ))}
          {shown.reason && <div className="px-3 py-1.5">{shown.reason}</div>}
          {shownError && (
            <p className="border-t border-border px-3 py-1.5 font-mono text-2xs text-status-failed">
              {shownError.message}
            </p>
          )}
          <button
            type="button"
            onClick={() => openTab("diff")}
            className="flex w-full items-center gap-1.5 bg-muted/40 px-3 py-1.5 text-2xs text-muted-foreground hover:text-foreground"
          >
            <FileDiff className="size-3.5" /> {t("thread.work.openInDiff")}
          </button>
        </div>
      );
    default: {
      const input = formattedInput;
      const output = shown.text;
      if (!input && !output && !shown.notice && !entry.error) return null;
      return (
        // Long unbroken tokens (ids, URLs, compact JSON) wrap anywhere so they never widen the row.
        <div className="space-y-1.5 rounded-lg border border-border bg-surface p-2.5 font-mono text-[length:var(--t-2xs)] wrap-anywhere text-muted-foreground">
          {input && <pre className="whitespace-pre-wrap">{input}</pre>}
          {shown.notice}
          {output && (
            <pre className="max-h-48 overflow-auto whitespace-pre-wrap text-foreground/80 scroll-thin">
              {output}
            </pre>
          )}
          {shownError && <p className="text-status-failed">{shownError.message}</p>}
        </div>
      );
    }
  }
}

/**
 * Row columns: icon, verb, target, meta, spacer, then duration and chevron. Verb, target and
 * meta size to their text but can shrink to nothing (`minmax(0, auto)`). Space goes to the
 * shortest first, so short labels stay whole and only the long ones truncate with an ellipsis.
 * The spacer pushes the duration and chevron to the end, and those never shrink.
 */
const ROW_COLUMNS = "grid-cols-[auto_minmax(0,auto)_minmax(0,auto)_minmax(0,auto)_1fr_auto]";

interface ToolRowProps {
  sessionId: string;
  entry: WorkEntry;
  defaultOpen?: boolean;
}

/**
 * One tool call or reasoning step: a 26px row that expands into details. Its state (expanded,
 * loaded full output) belongs to one item, so a row handed another item (the "now running" row
 * of a collapsed work group) starts afresh.
 */
export function ToolRow(props: ToolRowProps) {
  return <ToolRowView key={`${props.sessionId}:${props.entry.id}`} {...props} />;
}

function ToolRowView({ sessionId, entry, defaultOpen = false }: ToolRowProps) {
  const { lang } = useI18n();
  const connectionLost = useLiveConnectionLost();
  const [open, setOpen] = useState(defaultOpen);
  const Icon = entryIcon(entry);
  const { verb, target, meta } = entryLabel(entry);
  const running = entry.status === "in_progress";
  const errorSummary = toolErrorSummary(entry);
  const failed = entry.status === "failed" || entry.status === "declined" || Boolean(errorSummary);
  const nonZeroExit =
    !running &&
    entry.kind === "tool_call" &&
    entry.toolKind === "command" &&
    entry.exitCode !== undefined &&
    entry.exitCode !== null &&
    entry.exitCode !== 0
      ? entry.exitCode
      : null;
  const ms = entry.kind === "tool_call" ? entry.durationMs : undefined;
  const showDetails =
    open || (running && entry.kind === "tool_call" && entry.toolKind === "command");

  return (
    <div>
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={showDetails}
        className={cn(
          "group/tool grid h-[var(--sz-control-sm)] pointer-coarse:h-10 w-full min-w-0 items-center rounded-md px-1.5 text-left text-[length:var(--t-ui)] transition-colors hover:bg-accent/50",
          ROW_COLUMNS,
        )}
      >
        <span className="col-start-1 flex size-4 items-center justify-center text-muted-foreground">
          {running ? (
            <Loader2 className={cn("size-3.5", !connectionLost && "animate-spin")} />
          ) : failed ? (
            <CircleX className="size-3.5 text-status-failed" />
          ) : (
            <Icon className="size-3.5" />
          )}
        </span>
        <span
          className={cn(
            "col-start-2 ml-2 truncate text-muted-foreground",
            running && !connectionLost && "text-shine",
          )}
        >
          {verb}
        </span>
        {target && (
          <span
            title={target}
            className={cn(
              "col-start-3 ml-2 truncate font-mono text-[length:var(--t-2xs)]",
              failed ? "text-status-failed/90" : "text-foreground/80",
            )}
          >
            {target}
          </span>
        )}
        {meta && (
          <span
            title={meta}
            className="col-start-4 ml-2 truncate text-2xs text-muted-foreground/70"
          >
            {meta}
          </span>
        )}
        <span className="col-start-6 flex items-center gap-1.5 pl-2">
          {nonZeroExit !== null && (
            <span className="rounded bg-status-failed/12 px-1.5 py-px font-mono text-3xs font-medium text-status-failed tabular-nums">
              exit {nonZeroExit}
            </span>
          )}
          {ms !== undefined && !running && (
            <span className="text-3xs text-muted-foreground/60 tabular-nums">
              {duration(ms, lang)}
            </span>
          )}
          <ChevronRight
            className={cn(
              "size-3 text-muted-foreground/50 opacity-0 transition group-hover/tool:opacity-100",
              showDetails && "rotate-90 opacity-100",
            )}
          />
        </span>
      </button>
      {errorSummary && !showDetails && (
        <div
          data-testid="tool-call-error-inline"
          role="note"
          className="mt-1 mb-1.5 ml-6 rounded-md border border-status-failed/25 bg-status-failed/[0.06] px-2.5 py-1.5 font-mono text-2xs leading-snug text-status-failed"
        >
          <p className="line-clamp-2 break-words">{errorSummary}</p>
        </div>
      )}
      {showDetails && (
        <div className="mt-1 mb-2 ml-6">
          <Details sessionId={sessionId} entry={entry} />
        </div>
      )}
    </div>
  );
}
