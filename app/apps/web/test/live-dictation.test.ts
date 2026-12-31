import { describe, expect, it, vi } from "vitest";
import type { DictationText, SpeechToText } from "@/lib/voice/engines";
import type { SamplesListener } from "@/lib/voice/mic-capture";
import { createSegmentQueue } from "@/lib/voice/segment-queue";
import { createSegmentedStt } from "@/lib/voice/segmented-stt";
import { createSegmenter } from "@/lib/voice/segmenter";

// Synthetic audio: a 220 Hz tone stands in for speech, a faint hum for a quiet room.
const RATE = 16_000;
const samples = (ms: number, rate: number, amp: number, hz: number) =>
  Float32Array.from(
    { length: Math.round((rate * ms) / 1000) },
    (_, i) => amp * Math.sin((2 * Math.PI * hz * i) / rate),
  );
const speech = (ms: number, rate = RATE) => samples(ms, rate, 0.3, 220);
const quiet = (ms: number, rate = RATE) => samples(ms, rate, 0.001, 50);
const audio = (...parts: Float32Array[]) => {
  const out = new Float32Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
};
const ms = (n: number, rate = RATE) => (rate * n) / 1000;
const lengthsMs = (segments: Float32Array[]) => segments.map((s) => (s.length * 1000) / RATE);

function deferred<T>() {
  let resolve: (value: T) => void = () => {};
  let reject: (error: unknown) => void = () => {};
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("dictation segmenter", () => {
  it("learns a room louder than the minimum threshold from the start, so its hum isn't speech", () => {
    // A fan or air conditioner: about 0.028 RMS, above the 0.01 that is always silence.
    const room = (ms: number) => samples(ms, RATE, 0.04, 50);
    const hum = createSegmenter({ sampleRate: RATE });
    expect(lengthsMs(hum.push(room(3000)))).toEqual([]);
    expect(lengthsMs(hum.flush())).toEqual([]);

    // Speaking soon after starting: only the phrase is sent, with its usual lead-in and tail.
    const segmenter = createSegmenter({ sampleRate: RATE });
    const segments = segmenter.push(audio(room(1500), speech(800), room(1000)));
    expect(lengthsMs(segments)).toEqual([200 + 800 + 300]);
    expect(lengthsMs(segmenter.flush())).toEqual([]);

    // A microphone that starts with exact zeros is seeded from the room after them.
    const late = createSegmenter({ sampleRate: RATE });
    const startup = new Float32Array(ms(500));
    expect(lengthsMs(late.push(audio(startup, room(1000), speech(800), room(1000))))).toEqual([
      200 + 800 + 300,
    ]);
  });
});

describe("dictation segment queue", () => {
  it("transcribes each segment once and keeps the text in order when results arrive out of order", async () => {
    const replies = [deferred<string>(), deferred<string>(), deferred<string>()];
    const transcribe = vi.fn(
      (n: number) => (replies[n] as ReturnType<typeof deferred<string>>).promise,
    );
    const updates: DictationText[] = [];
    const pending: number[] = [];
    const onError = vi.fn();
    const queue = createSegmentQueue<number>({
      transcribe,
      onText: (t) => updates.push(t),
      onPending: (n) => pending.push(n),
      onError,
    });
    queue.add(0);
    queue.add(1);
    queue.add(2);
    await vi.waitFor(() => expect(transcribe).toHaveBeenCalledTimes(3));
    expect(transcribe.mock.calls.map(([n]) => n)).toEqual([0, 1, 2]);

    replies[2]?.resolve("in checkout");
    await vi.waitFor(() => expect(updates).toHaveLength(1));
    expect(updates.at(-1)).toEqual({ final: "", draft: "in checkout" });
    replies[0]?.resolve(" Fix ");
    await vi.waitFor(() => expect(updates).toHaveLength(2));
    expect(updates.at(-1)).toEqual({ final: "Fix", draft: "in checkout" });
    replies[1]?.resolve("the flaky test");
    await queue.drain();
    expect(updates.at(-1)).toEqual({ final: "Fix the flaky test in checkout", draft: "" });
    expect(queue.text).toBe("Fix the flaky test in checkout");
    expect(pending).toEqual([1, 2, 3, 2, 1, 0]);
    expect(transcribe).toHaveBeenCalledTimes(3);
    expect(onError).not.toHaveBeenCalled();
  });

  // The segments as the engine returns them, and the text a user would expect.
});

/** A microphone fed by the test, at `rate` samples per second. */
function fakeMic(rate = RATE) {
  let listener: SamplesListener | null = null;
  const stop = vi.fn();
  const ready = deferred<{ stop(): void }>();
  return {
    stop,
    ready,
    capture: async (onSamples: SamplesListener) => {
      listener = onSamples;
      return ready.promise;
    },
    feed: (s: Float32Array) => listener?.(s, rate),
    open: () => ready.resolve({ stop }),
  };
}

function startEngine(engine: SpeechToText) {
  const calls = {
    text: [] as DictationText[],
    level: [] as number[],
    onEnd: vi.fn(),
    onError: vi.fn(),
  };
  engine.start({
    language: "en-US",
    onText: (t) => calls.text.push(t),
    onLevel: (l) => calls.level.push(l),
    onEnd: calls.onEnd,
    onError: calls.onError,
  });
  return calls;
}

describe("segmented dictation engine", () => {
  it.each([false, true])(
    "cancels queued or in-flight segments after stop (in flight %s)",
    async (started) => {
      const mic = fakeMic(48_000);
      const transcribe = vi.fn(
        (_wav: Blob, _lang: string | null | undefined, signal: AbortSignal) =>
          new Promise<string>((_resolve, reject) => {
            signal.addEventListener("abort", () => reject(signal.reason), { once: true });
          }),
      );
      const engine = createSegmentedStt({ supported: true, capture: mic.capture, transcribe });
      const calls = startEngine(engine);
      mic.open();
      mic.feed(audio(quiet(300, 48_000), speech(800, 48_000)));
      engine.stop();
      if (started) await vi.waitFor(() => expect(transcribe).toHaveBeenCalledOnce());
      engine.cancel?.();
      await vi.waitFor(() => expect(calls.onEnd).toHaveBeenCalledOnce());
      if (started) expect(transcribe.mock.calls[0]?.[2]?.aborted).toBe(true);
      else expect(transcribe).not.toHaveBeenCalled();
      expect(calls.text).toEqual([]);
      expect(calls.onError).not.toHaveBeenCalled();
    },
  );

  it("keeps the text already transcribed when a segment fails, and stops listening", async () => {
    const mic = fakeMic();
    const transcribe = vi.fn(async () => {
      if (transcribe.mock.calls.length === 1) return "Fix the flaky test";
      throw new Error("No OpenAI API key is set.");
    });
    const engine = createSegmentedStt({ supported: true, capture: mic.capture, transcribe });
    const calls = startEngine(engine);
    mic.open();
    mic.feed(audio(speech(600), quiet(800)));
    await vi.waitFor(() => expect(calls.text.at(-1)?.final).toBe("Fix the flaky test"));
    mic.feed(audio(speech(600), quiet(800)));
    await vi.waitFor(() => expect(calls.onEnd).toHaveBeenCalledTimes(1));
    expect(calls.onError).toHaveBeenCalledTimes(1);
    expect(calls.onError).toHaveBeenCalledWith("No OpenAI API key is set.");
    expect(mic.stop).toHaveBeenCalled();
    expect(calls.text.at(-1)).toEqual({ final: "Fix the flaky test", draft: "" });
    // Nothing more is sent once it failed.
    mic.feed(audio(speech(600), quiet(800)));
    engine.stop();
    expect(transcribe).toHaveBeenCalledTimes(2);
  });

  it("sends nothing when there was no speech, and releases a microphone that opens after stop", async () => {
    const mic = fakeMic();
    const transcribe = vi.fn(async () => "never");
    const engine = createSegmentedStt({ supported: true, capture: mic.capture, transcribe });
    const calls = startEngine(engine);
    engine.stop();
    await vi.waitFor(() => expect(calls.onEnd).toHaveBeenCalledTimes(1));
    mic.open();
    await vi.waitFor(() => expect(mic.stop).toHaveBeenCalled());
    mic.feed(audio(speech(600), quiet(800)));
    expect(transcribe).not.toHaveBeenCalled();
    expect(calls.text.at(-1)).toEqual({ final: "", draft: "" });
  });

  it("reports microphone permission denial without sending audio or emitting text", async () => {
    const transcribe = vi.fn(async () => "never");
    const capture = vi.fn(async () => {
      throw new Error("Microphone access was blocked.");
    });
    const engine = createSegmentedStt({ supported: true, capture, transcribe });
    const calls = startEngine(engine);
    await vi.waitFor(() => expect(calls.onEnd).toHaveBeenCalledTimes(1));
    expect(calls.onError).toHaveBeenCalledTimes(1);
    expect(calls.onError).toHaveBeenCalledWith("Microphone access was blocked.");
    expect(transcribe).not.toHaveBeenCalled();
    expect(calls.text).toEqual([]);
  });
});
