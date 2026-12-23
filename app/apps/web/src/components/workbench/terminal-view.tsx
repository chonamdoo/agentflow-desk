import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { type RefObject, useEffect, useRef } from "react";
import { useClient } from "@/lib/api";
import { cn } from "@/lib/utils";
import { readTerminalTheme, watchTerminalTheme } from "./terminal-theme";

/** Terminals opened per slot (`<session>:<slot>`), re-attached when the view remounts. */
const attached = new Map<string, string>();

export type TerminalState = "opening" | "open" | "exited" | "disconnected" | "unavailable";
export interface TerminalActions {
  clear: () => void;
}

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
  actions,
  onState,
}: {
  sessionId: string | null;
  command?: string;
  className?: string;
  /** Distinguishes several terminals of one session (panel, drawer). */
  slot?: string;
  ephemeral?: boolean;
  actions?: RefObject<TerminalActions | null>;
  onState?: (state: TerminalState) => void;
}) {
  const client = useClient();
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!host.current) return;
    const term = new Terminal({
      fontFamily: '"Geist Mono Variable", ui-monospace, monospace',
      fontSize: 12,
      lineHeight: 1.35,
      cursorBlink: true,
      minimumContrastRatio: 4.5,
      scrollback: 5000,
      theme: readTerminalTheme(),
      allowProposedApi: false,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host.current);
    const stopWatchingPalette = watchTerminalTheme((next) => {
      term.options.theme = next;
    });
    const key = `${sessionId ?? "home"}:${slot}`;
    const ptyId = ephemeral ? undefined : attached.get(key);
    const channel = client.openTerminal({ sessionId, command, ptyId });
    if (actions) actions.current = { clear: () => term.clear() };
    const offData = channel.onData((d) => term.write(d));
    let live = false;
    const offEvent = channel.onEvent((e) => {
      if (e.type === "opened") {
        live = true;
        if (!ephemeral) attached.set(key, e.ptyId);
        onState?.("open");
      }
      if (e.type === "exited") {
        attached.delete(key);
        onState?.("exited");
        term.write("\r\n\x1b[2m[process exited]\x1b[0m\r\n");
      }
      if (e.type === "error") {
        if (ptyId && !live) attached.delete(key);
        onState?.(live ? "disconnected" : ptyId ? "exited" : "unavailable");
        term.write(`\r\n\x1b[31m${e.message}\x1b[0m\r\n`);
      }
    });
    const offInput = term.onData((d) => channel.write(d));
    const resize = () => {
      try {
        fit.fit();
        channel.resize(term.cols, term.rows);
      } catch {
        // Hidden or zero-size container; ignore until visible.
      }
    };
    const observer = new ResizeObserver(resize);
    observer.observe(host.current);
    resize();
    return () => {
      stopWatchingPalette();
      observer.disconnect();
      offData();
      offEvent();
      offInput.dispose();
      if (ephemeral) channel.kill();
      else channel.close();
      term.dispose();
      if (actions) actions.current = null;
    };
  }, [client, sessionId, command, slot, ephemeral, actions, onState]);

  return (
    <div className={cn("h-full bg-s1 p-2", className)}>
      <div ref={host} className="h-full w-full" data-testid="terminal" />
    </div>
  );
}
