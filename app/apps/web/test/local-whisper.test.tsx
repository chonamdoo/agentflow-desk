import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { WhisperTest } from "@/components/settings/local-whisper-test";
import { createFetcher } from "@/lib/api/http";
import { httpVoiceApi } from "@/lib/api/http-features";
import { createMockClient } from "@/lib/api/mock";
import { createCloudStt } from "@/lib/voice/cloud-stt";
import { renderWithClient } from "./utils";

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
  it("sends a settings recording only to the explicit local engine", async () => {
    const client = createMockClient();
    const stt = vi.spyOn(client.voice, "stt");
    renderWithClient(<WhisperTest language="en-US" />, client);
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    await screen.findByText(/Run the checkout tests again/);
    expect(stt).toHaveBeenCalledTimes(1);
    expect(stt.mock.calls[0]?.[1]).toEqual({ engine: "local", language: "en" });
  });

  it("rejects missing or invalid destinations before uploading any audio", async () => {
    const fetcher = createFetcher("http://127.0.0.1:4318");
    const send = vi
      .spyOn(fetcher, "raw")
      .mockImplementation(async () =>
        Response.json({ text: "ok", language: "en", engine: "openai" }),
      );
    const voice = httpVoiceApi(fetcher);
    const clip = new Blob(["RIFF"], { type: "audio/wav" });
    const mockVoice = createMockClient().voice;
    for (const value of [{}, { engine: "browser" }, { engine: "" }]) {
      await expect(Reflect.apply(voice.stt, voice, [clip, value])).rejects.toThrow();
      await expect(Reflect.apply(mockVoice.stt, mockVoice, [clip, value])).rejects.toThrow();
    }
    expect(send).not.toHaveBeenCalled();
    await voice.stt(clip, { engine: "openai", language: "en" });
    expect(send).toHaveBeenCalledTimes(1);
    expect(send.mock.calls[0]?.[1]).toBe("/stt?engine=openai&language=en");
  });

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
