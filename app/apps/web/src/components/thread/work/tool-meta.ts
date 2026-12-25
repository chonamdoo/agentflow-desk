import {
  Brain,
  FilePen,
  FileText,
  Globe,
  ImageIcon,
  type LucideIcon,
  MousePointerClick,
  Plug,
  Search,
  SquareTerminal,
  Wrench,
} from "lucide-react";
import { t } from "@/lib/i18n";
import type { WorkEntry } from "@/lib/transcript/timeline";
import {
  clipText,
  errorSummaryFromOutput,
  hidesWholeOutput,
  isHiddenMarker,
  outputSummary,
  TOOL_ERROR_SUMMARY_MAX,
} from "./tool-summary";

export function entryIcon(e: WorkEntry): LucideIcon {
  if (e.kind === "reasoning") return Brain;
  if (isImageTool(e)) return ImageIcon;
  switch (e.toolKind) {
    case "command":
      return SquareTerminal;
    case "file_edit":
      return FilePen;
    case "file_read":
      return FileText;
    case "search":
      return Search;
    case "web":
      return Globe;
    case "mcp":
      return Plug;
    case "browser":
      return MousePointerClick;
    default:
      return Wrench;
  }
}

/** Short verb phrase, a monospace target and a one-line note for a work entry's row. */
export function entryLabel(e: WorkEntry): { verb: string; target?: string; meta?: string } {
  if (e.kind === "reasoning")
    return {
      verb: t(e.status === "in_progress" ? "thread.work.thinking" : "thread.work.thought"),
      target: e.summary,
    };
  const running = e.status === "in_progress";
  switch (e.toolKind) {
    case "command":
      return {
        verb: t(running ? "thread.work.running" : "thread.work.ran"),
        target: e.command,
      };
    case "file_edit": {
      const add = e.changes.reduce((n, c) => n + (c.additions ?? 0), 0);
      const del = e.changes.reduce((n, c) => n + (c.deletions ?? 0), 0);
      const target =
        e.changes.length === 1
          ? e.changes[0]?.path
          : t("thread.work.filesCount", { count: e.changes.length });
      return {
        verb: t(running ? "thread.work.editing" : "thread.work.edited"),
        target,
        meta: `+${add} −${del}`,
      };
    }
    case "file_read": {
      const range = e.startLine ? `:${e.startLine}${e.endLine ? `-${e.endLine}` : ""}` : "";
      return { verb: t("thread.work.read"), target: `${e.path}${range}` };
    }
    case "search":
      return {
        verb: t("thread.work.searched"),
        target: e.query,
        meta:
          e.matchCount !== undefined
            ? e.path
              ? t("thread.work.matchesIn", { count: e.matchCount, path: e.path })
              : t("thread.work.matches", { count: e.matchCount })
            : e.path,
      };
    case "web":
      return { verb: t("thread.work.fetched"), target: e.title ?? e.url ?? e.query };
    case "mcp":
      if (isImageTool(e))
        return {
          verb: t(running ? "thread.work.generatingImage" : "thread.work.generatedImage"),
          target: e.title,
        };
      return { verb: e.title ?? `${e.server} · ${e.tool}`, meta: mcpOutputMeta(e) };
    case "browser":
      return {
        verb: e.title ?? t("thread.work.browserAction", { action: e.action }),
        target: e.url,
      };
    default:
      return { verb: e.title ?? e.toolName };
  }
}

function mcpOutputMeta(e: WorkEntry & { kind: "tool_call" }): string | undefined {
  if (!hidesWholeOutput(e.output?.text, e.error?.message)) return outputSummary(e.output?.text);
  return toolErrorSummary(e) ? undefined : t("thread.work.outputHidden");
}

export function toolErrorSummary(e: WorkEntry): string | null {
  if (e.kind !== "tool_call") return null;
  const nonZeroExit =
    e.toolKind === "command" && e.exitCode !== undefined && e.exitCode !== null && e.exitCode !== 0;
  const failed =
    e.status === "failed" || e.status === "declined" || Boolean(e.error) || nonZeroExit;
  if (!failed) return null;

  const hidden = hidesWholeOutput(e.output?.text, e.error?.message);
  const rawErrorMsg = e.error?.message?.trim();
  if (rawErrorMsg) {
    const cleanMsg =
      hidden && isHiddenMarker(rawErrorMsg)
        ? t("thread.work.outputHidden")
        : (errorSummaryFromOutput(rawErrorMsg, TOOL_ERROR_SUMMARY_MAX) ?? rawErrorMsg);
    const code = e.error?.code?.trim();
    const combined =
      code && !cleanMsg.toLowerCase().includes(code.toLowerCase())
        ? `${code}: ${cleanMsg}`
        : cleanMsg;
    return clipText(combined, TOOL_ERROR_SUMMARY_MAX);
  }

  if (hidden) return t("thread.work.outputHidden");

  const fromOutput = errorSummaryFromOutput(e.output?.text, TOOL_ERROR_SUMMARY_MAX);
  if (fromOutput) return fromOutput;

  if (nonZeroExit) return t("thread.work.exitedWithCode", { code: e.exitCode ?? 0 });
  if (e.status === "declined") return t("thread.work.declined");
  return t("thread.work.failed");
}

export function isImageTool(e: WorkEntry): boolean {
  return e.kind === "tool_call" && e.toolKind === "mcp" && e.tool === "generate_image";
}

/** Artifact ids produced by a `generate_image` call. */
export function imageArtifacts(e: WorkEntry): string[] {
  if (e.kind !== "tool_call" || !isImageTool(e) || !e.output?.text) return [];
  try {
    const parsed = JSON.parse(e.output.text) as { artifactIds?: unknown };
    return Array.isArray(parsed.artifactIds)
      ? parsed.artifactIds.filter((x): x is string => typeof x === "string")
      : [];
  } catch {
    return [];
  }
}
