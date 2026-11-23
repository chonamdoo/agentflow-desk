import { basename } from "node:path";
import type { RunnerEvent } from "@codeden/contracts";

/**
 * Bytes the runner writes to disk, and its temp-file renames (one per whole-file rewrite):
 * which file, at what (fake) time.
 */
export const io = {
  bytes: 0,
  appendSizes: [] as number[],
  tearNextAppend: false,
  shortNextAppend: false,
  failRollback: false,
  onRollback: undefined as (() => void) | undefined,
  renames: [] as { file: string; at: number }[],
};

export function mockJournalFs(fs: typeof import("node:fs")) {
  const size = (data: unknown) =>
    typeof data === "string"
      ? Buffer.byteLength(data)
      : ArrayBuffer.isView(data)
        ? data.byteLength
        : 0;
  return {
    ...fs,
    appendFileSync: ((file, data, options) => {
      const written = size(data);
      io.bytes += written;
      io.appendSizes.push(written);
      return fs.appendFileSync(file, data, options);
    }) as typeof fs.appendFileSync,
    writeFileSync: ((file, data, options) => {
      io.bytes += size(data);
      return fs.writeFileSync(file, data, options);
    }) as typeof fs.writeFileSync,
    writeSync: ((fd: number, data: Buffer, offset: number, length: number, position: null) => {
      const tear = io.tearNextAppend;
      const short = io.shortNextAppend;
      io.tearNextAppend = false;
      io.shortNextAppend = false;
      const nl = data.indexOf(10);
      const count = tear ? (nl + 8 <= length ? nl + 8 : Math.min(8, length)) : short ? 9 : length;
      const written = fs.writeSync(fd, data, offset, count, position);
      io.bytes += written;
      io.appendSizes.push(written);
      if (tear) throw new Error("simulated torn append");
      return written;
    }) as typeof fs.writeSync,
    ftruncateSync: ((fd, length) => {
      io.onRollback?.();
      if (io.failRollback) throw new Error("simulated rollback failure");
      fs.ftruncateSync(fd, length);
    }) as typeof fs.ftruncateSync,
    renameSync: ((from, to) => {
      io.renames.push({ file: basename(String(to)), at: Date.now() });
      return fs.renameSync(from, to);
    }) as typeof fs.renameSync,
  };
}

export function resetIo(): void {
  io.bytes = 0;
  io.appendSizes = [];
  io.tearNextAppend = false;
  io.shortNextAppend = false;
  io.failRollback = false;
  io.onRollback = undefined;
  io.renames = [];
}

export const THREAD = "t-root";
export const TURN = "turn-1";
export const ITEM = "msg-1";

export function textDelta(text: string): RunnerEvent {
  return {
    kind: "agent",
    sessionId: "s1",
    event: {
      type: "item.delta",
      threadId: THREAD,
      turnId: TURN,
      itemId: ITEM,
      delta: { type: "text", text },
    },
  };
}

export function draining(reason: string): RunnerEvent {
  return { kind: "runner.draining", reason };
}
