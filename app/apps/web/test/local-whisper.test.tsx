import { waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { createCloudStt } from "@/lib/voice/cloud-stt";

const liveMic = vi.hoisted(() => ({
  feed: (_samples: Float32Array, _rate: number) => {},
}));
vi.mock("@/lib/voice/recorder", () => ({
  recordClip: vi.fn(async () => new Blob(["webm"], { type: "audio/webm" })),
}));
vi.mock("@/lib/voice/mic-capture", () => ({
  canCapture: () => true,
  startMicCapture: vi.fn(async (onSamples: (samples: Float32Array, rate: number) => void) => {
    liveMic.feed = onSamples;
    return { stop: () => {} };
  }),
}));
vi.mock("@/lib/voice/wav", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/voice/wav")>()),
  toWhisperWav: vi.fn(async () => new Blob(["RIFF"], { type: "audio/wav" })),
}));

const spokenPhrase = () =>
  Float32Array.from({ length: 32_000 }, (_, i) =>
    i < 16_000 ? 0.3 * Math.sin((2 * Math.PI * 220 * i) / 16_000) : 0,
  );

describe("local Whisper settings", () => {
  it("dictates through local Whisper: each phrase goes as a 16 kHz WAV as soon as it ends", async () => {
    const client = createMockClient();
    const stt = vi.spyOn(client.voice, "stt");
    const engine = createCloudStt(client, "local");
    expect(engine.supported).toBe(true);
    expect(engine.live).toBe("segments");
    const onText = vi.fn();
    const onEnd = vi.fn();
    const onError = vi.fn();
    engine.start({ language: "en-US", onText, onEnd, onError });
    liveMic.feed(spokenPhrase(), 16_000);
    await waitFor(() => expect(stt).toHaveBeenCalledTimes(1));
    const [audio, query] = stt.mock.calls[0] ?? [];
    expect((audio as Blob).type).toBe("audio/wav");
    expect(query).toEqual({ engine: "local", language: "en" });
    await waitFor(() =>
      expect(onText).toHaveBeenCalledWith({ final: "Run the checkout tests again", draft: "" }),
    );
    expect(onEnd).not.toHaveBeenCalled();
    engine.stop();
    await waitFor(() => expect(onEnd).toHaveBeenCalledTimes(1));
    expect(onError).not.toHaveBeenCalled();
    expect(stt).toHaveBeenCalledTimes(1);
  });
});
