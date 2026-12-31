import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef } from "react";
import { useClient } from "@/lib/api";
import { cn } from "@/lib/utils";
import { readTerminalTheme, watchTerminalTheme } from "./terminal-theme";

/** Terminals opened per slot (`<session>:<slot>`), re-attached when the view remounts. */
const attached = new Map<string, string>();
const TERMINAL_FONT_FAMILY = '"Geist Mono Variable", ui-monospace, monospace';
const TERMINAL_FALLBACK_FONT_FAMILY = "ui-monospace, monospace";
const TERMINAL_FONT_SIZE = 12;
const TERMINAL_FONT_SPEC = `${TERMINAL_FONT_SIZE}px "Geist Mono Variable"`;
const TERMINAL_FONT_METRIC_SAMPLE = "W";
const TERMINAL_FONT_SYMBOL_SAMPLE = "─│┌┐";

/**
 * xterm.js wired to a `TerminalChannel` from the client (§12.1). Session terminals live in the
 * runner, so unmounting only detaches and the next mount re-attaches with its scrollback.
 * `ephemeral` terminals (setup sign-in) are killed on unmount instead.
 */
export function TerminalView({
  sessionId,
  command,
  className,
  slot = "panel",
  ephemeral = false,
  focusInDialog = false,
}: {
  sessionId: string | null;
  command?: string;
  className?: string;
  /** Distinguishes several terminals of one session (panel, drawer). */
  slot?: string;
  ephemeral?: boolean;
  focusInDialog?: boolean;
}) {
  const client = useClient();
  const host = useRef<HTMLDivElement>(null);
  const restoreFocusRef = useRef(false);

  useEffect(() => {
    const container = host.current;
    if (!container) return;
    const shouldRestoreFocus = restoreFocusRef.current;
    restoreFocusRef.current = false;
    const term = new Terminal({
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: TERMINAL_FONT_SIZE,
      lineHeight: 1.35,
      cursorBlink: true,
      minimumContrastRatio: 4.5,
      scrollback: 5000,
      theme: readTerminalTheme(),
      allowProposedApi: false,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    const loadableFonts =
      typeof document !== "undefined" && typeof document.fonts?.load === "function"
        ? document.fonts
        : undefined;
    const metricReadyAtOpen =
      !loadableFonts ||
      (typeof loadableFonts.check === "function" &&
        loadableFonts.check(TERMINAL_FONT_SPEC, TERMINAL_FONT_METRIC_SAMPLE));
    const symbolsReadyAtOpen =
      !loadableFonts ||
      (typeof loadableFonts.check === "function" &&
        loadableFonts.check(TERMINAL_FONT_SPEC, TERMINAL_FONT_SYMBOL_SAMPLE));
    term.open(container);
    const dialog = container.closest('[role="dialog"]');
    if (
      focusInDialog &&
      (shouldRestoreFocus || (dialog !== null && dialog === container.ownerDocument.activeElement))
    ) {
      term.focus();
    }
    const stopWatchingPalette = watchTerminalTheme((next) => {
      term.options.theme = next;
    });
    const key = `${sessionId ?? "home"}:${slot}`;
    const ptyId = ephemeral ? undefined : attached.get(key);
    const channel = client.openTerminal({ sessionId, command, ptyId });
    const offData = channel.onData((d) => term.write(d));
    const offEvent = channel.onEvent((e) => {
      if (e.type === "opened" && !ephemeral) attached.set(key, e.ptyId);
      if (e.type === "exited") {
        attached.delete(key);
        term.write("\r\n\x1b[2m[process exited]\x1b[0m\r\n");
      }
      if (e.type === "error") {
        if (ptyId) attached.delete(key);
        term.write(`\r\n\x1b[31m${e.message}\x1b[0m\r\n`);
      }
    });
    const offInput = term.onData((d) => channel.write(d));
    let disposed = false;
    let needsRemeasure = false;
    let needsRefresh = false;
    let lastCols = 0;
    let lastRows = 0;
    const remeasureFont = () => {
      term.options.fontFamily = TERMINAL_FALLBACK_FONT_FAMILY;
      term.options.fontFamily = TERMINAL_FONT_FAMILY;
      if (term.rows > 0) term.refresh(0, term.rows - 1);
    };
    const resize = () => {
      if (disposed || container.clientWidth === 0 || container.clientHeight === 0) return;
      if (needsRemeasure) {
        needsRemeasure = false;
        needsRefresh = false;
        remeasureFont();
      } else if (needsRefresh) {
        needsRefresh = false;
        if (term.rows > 0) term.refresh(0, term.rows - 1);
      }
      fit.fit();
      if (term.cols === lastCols && term.rows === lastRows) return;
      lastCols = term.cols;
      lastRows = term.rows;
      channel.resize(term.cols, term.rows);
    };
    const scheduleRemeasure = () => {
      if (disposed) return;
      needsRemeasure = true;
      resize();
    };
    const observer = new ResizeObserver(resize);
    observer.observe(container);
    resize();
    if (loadableFonts) {
      if (!metricReadyAtOpen) {
        void loadableFonts.load(TERMINAL_FONT_SPEC, TERMINAL_FONT_METRIC_SAMPLE).then(
          (faces) => {
            if (disposed || !faces.some((face) => face.status === "loaded")) return;
            scheduleRemeasure();
          },
          () => {
            if (
              disposed ||
              typeof loadableFonts.check !== "function" ||
              !loadableFonts.check(TERMINAL_FONT_SPEC, TERMINAL_FONT_METRIC_SAMPLE)
            ) {
              return;
            }
            scheduleRemeasure();
          },
        );
      }
      if (!symbolsReadyAtOpen) {
        void loadableFonts.load(TERMINAL_FONT_SPEC, TERMINAL_FONT_SYMBOL_SAMPLE).then(
          (faces) => {
            if (disposed || !faces.some((face) => face.status === "loaded")) return;
            if (container.clientWidth === 0 || container.clientHeight === 0) {
              needsRefresh = true;
              return;
            }
            if (term.rows > 0) term.refresh(0, term.rows - 1);
          },
          () => {},
        );
      }
    }
    return () => {
      disposed = true;
      stopWatchingPalette();
      observer.disconnect();
      offData();
      offEvent();
      offInput.dispose();
      if (ephemeral) channel.kill();
      else channel.close();
      restoreFocusRef.current =
        focusInDialog && container.contains(container.ownerDocument.activeElement);
      term.dispose();
    };
  }, [client, sessionId, command, slot, ephemeral, focusInDialog]);

  return (
    <div
      data-part="view"
      data-view-kind="live"
      className={cn("h-full bg-[var(--s1)] p-2", className)}
    >
      <div ref={host} className="h-full w-full" data-testid="terminal" />
    </div>
  );
}
