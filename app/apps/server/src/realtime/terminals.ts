import { randomUUID } from "node:crypto";
import {
  type EventOf,
  type RawEventEnvelope,
  type RunnerStream,
  TERMINAL_CONTROL_PREFIX,
  TerminalClientMessage,
  type TerminalQuery,
  type TerminalServerMessage,
} from "@codeden/contracts";
import type { WSContext, WSEvents } from "hono/ws";
import type { AfLegacyRouteGuard } from "../af/legacy-guard";
import { errorMessage } from "../services/errors";
import { type RunnerDeps, type RunnerPort, runnerForSession } from "../services/runner-port";

export interface TerminalBridgeDeps extends RunnerDeps {
  /** Working directory for a new terminal: the session's worktree, else the CodeDen home. */
  cwdFor: (sessionId: string | undefined) => string;
  legacyGuard?: AfLegacyRouteGuard;
  log?: (message: string) => void;
}

/**
 * Bridges UI terminal sockets (`/ws/pty`, §12.1) to runner terminals (`pty.*`). Terminals
 * live in the runner, so closing a socket only detaches; `kill` closes the terminal.
 * Output arrives as runner stream data and is fanned out to every attached socket.
 *
 * A session's terminal runs on the session's runner, any other on the home runner. The server
 * makes every pty id (`pty-<uuid>`), so ids are unique across runners and output, exits and
 * sockets stay keyed by pty id alone.
 */
const MAX_BUFFERED_BYTES = 4 * 1024 * 1024;
const MAX_EXITED_PTYS = 1024;

export class TerminalBridge {
  private readonly sockets = new Map<string, Set<WSContext>>();
  /** The runner of each terminal opened or attached through this server. */
  private readonly runners = new Map<string, RunnerPort>();
  private readonly exited = new Set<string>();

  constructor(private readonly deps: TerminalBridgeDeps) {}

  handlers(query: TerminalQuery): WSEvents {
    let ptyId: string | undefined;
    let closed = false;
    return {
      onOpen: (_event, ws) => {
        void this.open(
          ws,
          query,
          (id) => {
            ptyId = id;
          },
          () => closed,
        );
      },
      onMessage: (event, ws) => {
        if (!ptyId) return;
        let msg: TerminalClientMessage;
        try {
          msg = TerminalClientMessage.parse(JSON.parse(String(event.data)));
        } catch {
          return control(ws, { type: "error", message: "Invalid terminal message" });
        }
        void this.handle(ptyId, msg).catch((error: unknown) =>
          control(ws, { type: "error", message: errorMessage(error) }),
        );
      },
      onClose: (_event, ws) => {
        closed = true;
        if (ptyId) this.detach(ptyId, ws);
      },
    };
  }

  /** Runner stream data: terminal output goes to the attached sockets. */
  onStream(stream: RunnerStream): void {
    if (stream.kind !== "pty.output") return;
    for (const ws of this.sockets.get(stream.ptyId) ?? []) {
      if (!isWritable(ws) || buffered(ws) > MAX_BUFFERED_BYTES) continue;
      ws.send(stream.data);
    }
  }

  /** Committed events: tell sockets when their terminal exits. */
  onEvents(events: RawEventEnvelope[]): void {
    for (const e of events) {
      if (e.type !== "pty.exited") continue;
      const { ptyId, exitCode } = (e as EventOf<"pty.exited">).payload;
      const attached = this.sockets.get(ptyId);
      if (!attached?.size) {
        this.sockets.delete(ptyId);
        this.runners.delete(ptyId);
        this.exited.delete(ptyId);
        continue;
      }
      this.markExited(ptyId);
      for (const ws of attached) control(ws, { type: "exited", ptyId, exitCode });
    }
  }

  private async open(
    ws: WSContext,
    query: TerminalQuery,
    onReady: (ptyId: string) => void,
    isClosed: () => boolean,
  ): Promise<void> {
    let attachedPtyId: string | undefined;
    let createdNew = false;
    try {
      if (query.ptyId) {
        const runner = this.runners.get(query.ptyId) ?? this.runnerFor(query.sessionId);
        const attached = await runner.request({ name: "pty.attach", ptyId: query.ptyId });
        if (isClosed()) return;
        this.deps.legacyGuard?.assertTerminalOpenAllowed(attached.cwd ?? null);
        this.runners.set(query.ptyId, runner);
        this.attach(query.ptyId, ws);
        attachedPtyId = query.ptyId;
        if (attached.exited) this.markExited(query.ptyId);
        onReady(query.ptyId);
        control(ws, { type: "opened", ptyId: query.ptyId, pid: attached.pid, attached: true });
        if (attached.scrollback && isWritable(ws)) ws.send(attached.scrollback);
        if (attached.exited) {
          control(ws, { type: "exited", ptyId: query.ptyId, exitCode: attached.exitCode });
        }
        return;
      }
      const cwd = this.deps.cwdFor(query.sessionId);
      this.deps.legacyGuard?.assertTerminalOpenAllowed(cwd);
      const ptyId = `pty-${randomUUID()}`;
      const runner = this.runnerFor(query.sessionId);
      this.runners.set(ptyId, runner);
      this.attach(ptyId, ws);
      attachedPtyId = ptyId;
      createdNew = true;
      const opened = await runner.request({
        name: "pty.open",
        ptyId,
        cwd,
        cols: query.cols,
        rows: query.rows,
        ...(query.sessionId ? { sessionId: query.sessionId } : {}),
      });
      if (isClosed()) {
        this.detach(ptyId, ws);
        return;
      }
      onReady(ptyId);
      control(ws, { type: "opened", ptyId, pid: opened.pid, attached: false });
      if (query.command)
        await runner.request({ name: "pty.input", ptyId, data: `${query.command}\r` });
    } catch (error) {
      if (attachedPtyId) {
        this.detach(attachedPtyId, ws);
        if (createdNew && !this.sockets.has(attachedPtyId)) {
          this.runners.delete(attachedPtyId);
          this.exited.delete(attachedPtyId);
        }
      }
      control(ws, { type: "error", message: errorMessage(error) });
      ws.close(1011, "terminal unavailable");
    }
  }

  private async handle(ptyId: string, msg: TerminalClientMessage): Promise<void> {
    const runner = this.runners.get(ptyId) ?? this.deps.runner;
    switch (msg.type) {
      case "input":
        await runner.request({ name: "pty.input", ptyId, data: msg.data });
        return;
      case "resize":
        await runner.request({ name: "pty.resize", ptyId, cols: msg.cols, rows: msg.rows });
        return;
      case "kill": {
        await runner.request({ name: "pty.close", ptyId });
        for (const ws of this.sockets.get(ptyId) ?? []) {
          control(ws, { type: "exited", ptyId, exitCode: null });
        }
        this.sockets.delete(ptyId);
        this.runners.delete(ptyId);
        this.exited.delete(ptyId);
        return;
      }
    }
  }

  /** The session's runner, or the home runner for a terminal outside any session. */
  private runnerFor(sessionId: string | undefined): RunnerPort {
    return sessionId ? runnerForSession(this.deps, sessionId) : this.deps.runner;
  }

  private attach(ptyId: string, ws: WSContext): void {
    const set = this.sockets.get(ptyId) ?? new Set();
    set.add(ws);
    this.sockets.set(ptyId, set);
  }

  private detach(ptyId: string, ws: WSContext): void {
    const set = this.sockets.get(ptyId);
    if (!set) return;
    set.delete(ws);
    if (set.size > 0) return;
    this.sockets.delete(ptyId);
    if (this.exited.delete(ptyId)) this.runners.delete(ptyId);
  }

  private markExited(ptyId: string): void {
    this.exited.delete(ptyId);
    this.exited.add(ptyId);
    while (this.exited.size > MAX_EXITED_PTYS) {
      const oldest = this.exited.values().next().value;
      if (oldest === undefined) break;
      this.exited.delete(oldest);
      if (!this.sockets.has(oldest)) this.runners.delete(oldest);
    }
  }
}

function isWritable(ws: WSContext): boolean {
  return ws.readyState === undefined || ws.readyState === 1;
}

function buffered(ws: WSContext): number {
  const raw = ws.raw as { bufferedAmount?: number } | undefined;
  return raw?.bufferedAmount ?? 0;
}

function control(ws: WSContext, msg: TerminalServerMessage): void {
  if (isWritable(ws)) ws.send(`${TERMINAL_CONTROL_PREFIX}${JSON.stringify(msg)}`);
}
