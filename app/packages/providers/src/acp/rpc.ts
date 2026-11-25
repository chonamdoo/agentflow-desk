import type { ChildProcess } from "node:child_process";
import { createInterface, type Interface } from "node:readline";
import { Transform } from "node:stream";
import { killTree } from "../util/exec";
import type { AcpIncoming, AcpRequestId } from "./protocol";

export const METHOD_NOT_FOUND = -32601;
export const DEFAULT_MAX_ACP_LINE_BYTES = 4 * 1024 * 1024;
export const MAX_ACP_STDERR_BYTES = 4096;

export class AcpRpcError extends Error {
  constructor(
    readonly code: number,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
    this.name = "AcpRpcError";
  }
}

export interface AcpRpcHandlers {
  onNotification: (message: AcpIncoming) => void;
  onRequest: (message: AcpIncoming) => Promise<unknown>;
  onExit: (code: number | null, stderrTail: string) => void;
}

export interface AcpRpcOptions {
  maxLineBytes?: number;
}

function trimTailBytes(text: string, maxBytes: number): string {
  if (Buffer.byteLength(text, "utf8") <= maxBytes) return text;
  return Buffer.from(text, "utf8").subarray(-maxBytes).toString("utf8");
}

export class AcpRpc {
  private nextId = 1;
  private readonly pending = new Map<
    number,
    { resolve: (v: unknown) => void; reject: (e: Error) => void }
  >();
  private readonly maxLineBytes: number;
  private readonly rl: Interface;
  private readonly lineGuard: Transform;
  private readonly onStderrData: (chunk: string) => void;
  private readonly onStdinError: () => void;
  private readonly onChildExit: (code: number | null) => void;
  private readonly onChildError: (error: Error) => void;
  private stderrTail = "";
  private exited = false;
  private closing: Promise<void> | undefined;
  private closeResolveTimer: NodeJS.Timeout | undefined;
  private closeKillTimer: NodeJS.Timeout | undefined;

  constructor(
    private readonly child: ChildProcess,
    private readonly handlers: AcpRpcHandlers,
    private readonly label = "agent",
    opts: AcpRpcOptions = {},
  ) {
    const stdout = child.stdout;
    if (!stdout || !child.stdin) throw new Error(`${label} needs piped stdio`);
    this.maxLineBytes = opts.maxLineBytes ?? DEFAULT_MAX_ACP_LINE_BYTES;

    let lineBytes = 0;
    let overflowed = false;
    const maxLineBytes = this.maxLineBytes;
    this.lineGuard = new Transform({
      transform: (chunk: Buffer | string, _encoding, callback) => {
        if (overflowed) {
          callback();
          return;
        }
        const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk, "utf8");
        let start = 0;
        while (start < buf.length) {
          const nl = buf.indexOf(0x0a, start);
          if (nl === -1) {
            lineBytes += buf.length - start;
            if (lineBytes > maxLineBytes) {
              overflowed = true;
              this.handleLineOverflow();
              callback();
              return;
            }
            break;
          }
          const segmentLength = nl - start;
          if (lineBytes + segmentLength > maxLineBytes) {
            overflowed = true;
            this.handleLineOverflow();
            callback();
            return;
          }
          lineBytes = 0;
          start = nl + 1;
        }
        callback(null, buf);
      },
    });
    this.lineGuard.on("error", () => {});
    stdout.pipe(this.lineGuard);
    this.rl = createInterface({ input: this.lineGuard, crlfDelay: Number.POSITIVE_INFINITY });
    this.rl.on("line", (line) => this.onLine(line));

    this.onStderrData = (chunk: string) => {
      this.appendStderr(chunk);
    };
    this.onStdinError = () => {};
    this.onChildExit = (code: number | null) => this.finish(code);
    this.onChildError = (error: Error) => {
      this.appendStderr(`\n${error.message}`);
      this.finish(null);
    };

    child.stderr?.setEncoding("utf8");
    child.stderr?.on("data", this.onStderrData);
    child.stdin.on("error", this.onStdinError);
    child.on("exit", this.onChildExit);
    child.on("error", this.onChildError);
  }

  get isClosed(): boolean {
    return this.exited;
  }

  request<T>(method: string, params: unknown): Promise<T> {
    if (this.exited) {
      return Promise.reject(new AcpRpcError(-32000, `${this.label} is not running`));
    }
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (v: unknown) => void, reject });
      this.write({ jsonrpc: "2.0", id, method, params });
    });
  }

  notify(method: string, params?: unknown): void {
    this.write({ jsonrpc: "2.0", method, ...(params === undefined ? {} : { params }) });
  }

  close(): Promise<void> {
    if (this.exited) return Promise.resolve();
    if (this.closing) return this.closing;
    this.closing = new Promise<void>((resolve) => {
      const done = () => {
        this.child.off("exit", done);
        this.clearCloseTimers();
        resolve();
      };
      this.child.once("exit", done);
      this.closeResolveTimer = setTimeout(done, 5000);
      this.closeResolveTimer.unref?.();
    });
    try {
      this.child.stdin?.end();
    } catch {
      void 0;
    }
    this.closeKillTimer = setTimeout(() => {
      this.closeKillTimer = undefined;
      if (!this.exited) killTree(this.child);
    }, 1500);
    this.closeKillTimer.unref?.();
    return this.closing;
  }

  private appendStderr(chunk: string): void {
    this.stderrTail = trimTailBytes(this.stderrTail + chunk, MAX_ACP_STDERR_BYTES);
  }

  private clearCloseTimers(): void {
    if (this.closeResolveTimer) {
      clearTimeout(this.closeResolveTimer);
      this.closeResolveTimer = undefined;
    }
    if (this.closeKillTimer) {
      clearTimeout(this.closeKillTimer);
      this.closeKillTimer = undefined;
    }
  }

  private handleLineOverflow(): void {
    const message = `${this.label} exceeded max ACP line length (${this.maxLineBytes} bytes)`;
    this.appendStderr(`\n${message}`);
    this.finish(null, new AcpRpcError(-32000, message));
    killTree(this.child);
  }

  private write(message: object): void {
    if (this.exited) return;
    this.child.stdin?.write(`${JSON.stringify(message)}\n`);
  }

  private onLine(line: string): void {
    if (this.exited || !line.trim()) return;
    if (Buffer.byteLength(line, "utf8") > this.maxLineBytes) {
      this.handleLineOverflow();
      return;
    }
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(line) as Record<string, unknown>;
    } catch {
      return;
    }
    if (!msg || typeof msg !== "object") return;
    const hasId = msg.id !== undefined && msg.id !== null;
    if (hasId && typeof msg.method === "string") {
      void this.answer(msg.id as AcpRequestId, { method: msg.method, params: msg.params });
    } else if (hasId) {
      const pending = this.pending.get(msg.id as number);
      if (!pending) return;
      this.pending.delete(msg.id as number);
      const error = msg.error as { code?: number; message?: string; data?: unknown } | undefined;
      if (error) {
        pending.reject(
          new AcpRpcError(error.code ?? -32000, error.message ?? "Request failed", error.data),
        );
      } else {
        pending.resolve(msg.result);
      }
    } else if (typeof msg.method === "string") {
      this.handlers.onNotification({ method: msg.method, params: msg.params });
    }
  }

  private async answer(id: AcpRequestId, message: AcpIncoming): Promise<void> {
    try {
      const result = await this.handlers.onRequest(message);
      this.write({ jsonrpc: "2.0", id, result: result ?? null });
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      const code = error instanceof AcpRpcError ? error.code : -32603;
      this.write({ jsonrpc: "2.0", id, error: { code, message: text } });
    }
  }

  private cleanup(): void {
    this.clearCloseTimers();
    this.rl.removeAllListeners();
    this.rl.close();
    this.child.stdout?.unpipe(this.lineGuard);
    this.lineGuard.destroy();
    this.child.stderr?.off("data", this.onStderrData);
    this.child.stdin?.off("error", this.onStdinError);
    this.child.off("exit", this.onChildExit);
    this.child.off("error", this.onChildError);
  }

  private finish(code: number | null, exitError?: AcpRpcError): void {
    if (this.exited) return;
    this.exited = true;
    this.cleanup();
    const error =
      exitError ?? new AcpRpcError(-32000, `${this.label} exited (code ${code ?? "unknown"})`);
    for (const pending of this.pending.values()) pending.reject(error);
    this.pending.clear();
    this.handlers.onExit(code, this.stderrTail);
  }
}
