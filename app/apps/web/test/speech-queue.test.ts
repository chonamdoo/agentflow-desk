import { describe, expect, it } from "vitest";
import { type SpeechItem, SpeechQueue } from "@/lib/voice/speech-queue";

/** A fake player: each item "plays" until the test ends it or the queue stops it. */
function harness(maxPending?: number) {
  const log: string[] = [];
  const endings = new Map<string, () => void>();
  let stopCurrent: (() => void) | null = null;
  const queue = new SpeechQueue({
    stopAudio: () => stopCurrent?.(),
    maxPending,
  });
  const item = (key: string, allowed?: () => boolean): SpeechItem => ({
    key,
    allowed,
    play: () =>
      new Promise<void>((resolve) => {
        log.push(`start ${key}`);
        const end = (why: string) => {
          log.push(`${why} ${key}`);
          stopCurrent = null;
          resolve();
        };
        endings.set(key, () => end("end"));
        stopCurrent = () => end("stop");
      }),
  });
  const finish = async (key: string) => {
    endings.get(key)?.();
    await flush();
  };
  return { queue, item, log, finish };
}

const flush = () => new Promise((r) => setTimeout(r, 0));

describe("SpeechQueue", () => {
  it("never queues the same turn twice", async () => {
    const { queue, item, log, finish } = harness();
    expect(queue.enqueue(item("a"))).toBe(true);
    expect(queue.enqueue(item("a"))).toBe(false);
    await finish("a");
    expect(queue.enqueue(item("a"))).toBe(false);
    expect(queue.has("a")).toBe(true);
    expect(log).toEqual(["start a", "end a"]);
  });
});
