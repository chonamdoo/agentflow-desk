import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef } from "react";
import { useClient } from "@/lib/api";
import { cssToSrgb, srgbToHex } from "@/lib/oklch";
import { cn } from "@/lib/utils";
import { useResolvedTheme } from "@/stores/theme";

const TERMINAL_TOKENS = {
  background: "--s1",
  foreground: "--fg",
  cursor: "--ring",
  black: "--fg3",
  red: "--failed",
  green: "--done",
  yellow: "--needs",
  blue: "--ring",
  magenta: "--taint",
  cyan: "--human",
  white: "--fg2",
} as const;

type TerminalTheme = Partial<Record<keyof typeof TERMINAL_TOKENS | "selectionBackground", string>>;

function readTerminalTheme(): TerminalTheme {
  const root = globalThis.document?.documentElement;
  const style = root ? getComputedStyle(root) : null;
  const theme: TerminalTheme = {};
  for (const [slot, name] of Object.entries(TERMINAL_TOKENS)) {
    const rgb = cssToSrgb(style?.getPropertyValue(name) ?? "");
    if (rgb) theme[slot as keyof typeof TERMINAL_TOKENS] = srgbToHex(rgb);
  }
  if (theme.cursor) theme.selectionBackground = `${theme.cursor}40`;
  return theme;
}

/** Terminals opened per slot (`<session>:<slot>`), re-attached when the view remounts. */
const attached = new Map<string, string>();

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
}: {
  sessionId: string | null;
  command?: string;
  className?: string;
  /** Distinguishes several terminals of one session (panel, drawer). */
  slot?: string;
  ephemeral?: boolean;
}) {
  const client = useClient();
  const theme = useResolvedTheme();
  const host = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);

  useEffect(() => {
    if (!host.current) return;
    const term = new Terminal({
      fontFamily: '"Geist Mono Variable", ui-monospace, monospace',
      fontSize: 12,
      lineHeight: 1.35,
      cursorBlink: true,
      scrollback: 5000,
      theme: readTerminalTheme(),
      allowProposedApi: false,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host.current);
    termRef.current = term;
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
      observer.disconnect();
      offData();
      offEvent();
      offInput.dispose();
      if (ephemeral) channel.kill();
      else channel.close();
      term.dispose();
      termRef.current = null;
    };
  }, [client, sessionId, command, slot, ephemeral]);

  useEffect(() => {
    if (termRef.current && theme) termRef.current.options.theme = readTerminalTheme();
  }, [theme]);

  return (
    <div className={cn("h-full bg-s1 p-2", className)}>
      <div ref={host} className="h-full w-full" data-testid="terminal" />
    </div>
  );
}
