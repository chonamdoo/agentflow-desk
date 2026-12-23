import type { LocalSttStatus } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { modelStatusText } from "@/components/settings/local-whisper";
import { WhisperTest } from "@/components/settings/local-whisper-test";
import { VoiceSettings } from "@/components/settings/sections-voice";
import { LocalWhisperRows } from "@/components/settings/sections-voice-local";
import { LocalWhisperCard } from "@/components/setup/local-whisper-card";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES } from "@/lib/i18n";
import { createCloudStt } from "@/lib/voice/cloud-stt";
import { BROWSER_STT_UNAVAILABLE } from "@/lib/voice/engines";
import { SetupPage } from "@/routes/setup";
import { renderWithClient } from "./utils";

// No microphone or audio decoder in jsdom: the clip, its WAV conversion and the live
// microphone are stand-ins. The live microphone is fed by the test.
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

/** One second of a tone (speech) then a second of silence, at 16 kHz. */
const spokenPhrase = () =>
  Float32Array.from({ length: 32_000 }, (_, i) =>
    i < 16_000 ? 0.3 * Math.sin((2 * Math.PI * 220 * i) / 16_000) : 0,
  );

const status = (over: Partial<LocalSttStatus["models"][number]> = {}): LocalSttStatus => ({
  supported: true,
  platform: "linux-x64",
  unsupportedReason: null,
  runtime: {
    version: "1.1.3",
    state: "missing",
    receivedBytes: 0,
    totalBytes: 1_279_405,
    sizeOnDisk: null,
    error: null,
  },
  models: [
    {
      id: "base.en",
      label: "Base (English)",
      hint: "Fast, good accuracy",
      englishOnly: true,
      recommended: true,
      state: "missing",
      receivedBytes: 0,
      totalBytes: 59_721_011,
      sizeOnDisk: null,
      error: null,
      ...over,
    },
  ],
  location: "/home/me/.codeden/models/whisper",
});

describe("local Whisper settings", () => {
  it("describes each download state", () => {
    const missing = status();
    expect(modelStatusText(missing, missing.models[0] as never)).toBe(
      "Not downloaded · 58.2 MB download",
    );
    const partial = status({ receivedBytes: 29_860_506 });
    expect(modelStatusText(partial, partial.models[0] as never)).toMatch(/\(50% done\)$/);
    const downloading = status({ state: "downloading", receivedBytes: 29_860_506 });
    expect(modelStatusText(downloading, downloading.models[0] as never)).toBe(
      "Downloading 50% of 57.0 MB",
    );
    const runtimeFirst: LocalSttStatus = {
      ...downloading,
      runtime: { ...downloading.runtime, state: "downloading", receivedBytes: 639_702 },
    };
    expect(modelStatusText(runtimeFirst, runtimeFirst.models[0] as never)).toBe(
      "Downloading the Whisper runtime… 49%",
    );
    const installed: LocalSttStatus = {
      ...status({ state: "installed", sizeOnDisk: 59_721_011 }),
      runtime: { ...missing.runtime, state: "installed", sizeOnDisk: 2_906_024 },
    };
    expect(modelStatusText(installed, installed.models[0] as never)).toBe(
      "Installed · 59.7 MB on disk",
    );
    const failed = status({ state: "failed", error: "Checksum mismatch" });
    expect(modelStatusText(failed, failed.models[0] as never)).toBe("Checksum mismatch");
    const unsupported = { ...missing, supported: false, unsupportedReason: "No runtime here" };
    expect(modelStatusText(unsupported, missing.models[0] as never)).toBe("No runtime here");
  });

  it("downloads the chosen model and can cancel it", async () => {
    const client = createMockClient();
    renderWithClient(<LocalWhisperRows />, client);
    expect(await screen.findByText(/Not downloaded · 58.1 MB download/)).toBeTruthy();
    expect((screen.getByRole("button", { name: /Test/ }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: /Download/ }));
    expect(await screen.findByRole("button", { name: /Cancel/ })).toBeTruthy();
    expect(screen.getByTestId("whisper-model-status").textContent).toMatch(/Downloading/);
    fireEvent.click(screen.getByRole("button", { name: /Cancel/ }));
    expect(await screen.findByRole("button", { name: /Download/ })).toBeTruthy();
  });

  it("records a clip, transcribes it locally and shows the timing", async () => {
    const client = createMockClient();
    const stt = vi.spyOn(client.voice, "stt");
    renderWithClient(<WhisperTest language="en-GB" />, client);
    fireEvent.click(screen.getByRole("button", { name: /Test/ }));
    expect(await screen.findByText("“Run the checkout tests again”")).toBeTruthy();
    expect(screen.getByText(/Transcribed in 0.64 s · .* round trip/)).toBeTruthy();
    await waitFor(() => expect(stt).toHaveBeenCalledTimes(1));
    const [audio, query] = stt.mock.calls[0] ?? [];
    expect((audio as Blob).type).toBe("audio/wav");
    expect(query).toEqual({ engine: "local", language: "en" });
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
    // Sent before stop, once.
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

  it("shows why a test failed", async () => {
    const client = createMockClient();
    vi.spyOn(client.voice, "stt").mockRejectedValueOnce(
      new Error("The Base (English) Whisper model isn't downloaded yet."),
    );
    renderWithClient(<WhisperTest language={null} />, client);
    fireEvent.click(screen.getByRole("button", { name: /Test/ }));
    expect(await screen.findByText(/isn't downloaded yet/)).toBeTruthy();
  });

  it("says what to prepare instead of recommending an engine that cannot run", async () => {
    const base = status();
    const local = (runtime: Partial<LocalSttStatus["runtime"]>, supported = true) => ({
      ...base,
      supported,
      unsupportedReason: supported ? null : "No SHA-256 pinned whisper-cli runtime configured",
      runtime: { ...base.runtime, ...runtime },
    });
    const notReady = [
      local({ totalBytes: 0 }, false),
      local({ totalBytes: 0 }),
      local({ state: "failed", error: "SHA-256 mismatch" }),
    ];
    for (const current of notReady) {
      const client = createMockClient();
      client.voice.localStatus = async () => current;
      renderWithClient(
        <>
          <VoiceSettings />
          <LocalWhisperCard recommended />
        </>,
        client,
      );
      const browser = await screen.findByTestId("browser-stt-unavailable");
      await waitFor(() => expect(browser.textContent).toContain("needs setup first"));
      expect(within(browser).queryByRole("button")).toBeNull();
      const card = screen.getByTestId("local-whisper-card");
      expect(card.textContent).toMatch(/Install whisper-cli.*path and SHA-256.*README/);
      expect(card.textContent).not.toContain("Recommended here");
      const problem =
        current.unsupportedReason ?? current.runtime.error ?? "No whisper-cli program";
      expect(card.textContent).toContain(problem);
      expect(within(card).getByRole("switch").hasAttribute("disabled")).toBe(true);
      await client.updateSettings({ voice: { dictation: { engine: "local" } } });
      cleanup();
      renderWithClient(<VoiceSettings />, client);
      expect(await screen.findByText(/Install whisper-cli.*path and SHA-256.*README/)).toBeTruthy();
      expect(screen.queryByText(/audio never leaves it/)).toBeNull();
      expect(screen.getByTestId("whisper-model-status").textContent).toContain(problem);
      expect(screen.queryByRole("button", { name: /Download|Retry/ })).toBeNull();
      expect(screen.getAllByRole("button", { name: "Test" })[0]?.hasAttribute("disabled")).toBe(
        true,
      );
      cleanup();
      renderWithClient(<LocalWhisperCard recommended />, client);
      const toggle = await screen.findByRole("switch");
      await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
      expect(toggle.hasAttribute("disabled")).toBe(false);
      cleanup();
    }
  });

  it("does not recommend local Whisper when its state cannot be read", async () => {
    const client = createMockClient();
    client.voice.localStatus = async () => {
      throw new Error("offline");
    };
    renderWithClient(
      <>
        <VoiceSettings />
        <LocalWhisperCard recommended />
      </>,
      client,
    );
    const browser = await screen.findByTestId("browser-stt-unavailable");
    expect(browser.textContent).toContain("needs setup first");
    expect(within(browser).queryByRole("button")).toBeNull();
    expect(screen.getByTestId("local-whisper-card").textContent).not.toContain("Recommended here");
  });

  it.each([
    [false, /set up local Whisper as described below/],
    [true, /Use local Whisper below/],
  ])("first-run setup matches whether local Whisper can run (%s)", async (ready, text) => {
    const client = createMockClient();
    const base = status();
    client.voice.localStatus = async () =>
      ready
        ? base
        : { ...base, supported: false, unsupportedReason: "Both BIN and SHA-256 needed" };
    vi.spyOn(client, "getClaudeSdkStatus").mockResolvedValue({
      state: "ready",
      version: "0.3.318",
      source: "deps",
      location: "~/.codeden/deps",
      progress: null,
      error: null,
    });
    renderWithClient(<SetupPage />, client, { withRouter: true });
    const next = await screen.findByRole("button", { name: /^Continue/ });
    await waitFor(() => expect((next as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(next);
    const list = await screen.findByTestId("setup-voice-list");
    await waitFor(() => expect(list.textContent).toMatch(text));
  });

  it("points the composer to a cloud engine first", () => {
    for (const text of [
      BROWSER_STT_UNAVAILABLE,
      MESSAGES.en["composer.voice.unsupported"],
      MESSAGES.ko["composer.voice.unsupported"],
    ])
      expect(text).toMatch(/cloud engine.*set up|클라우드 엔진.*준비/);
  });

  it("still recommends local Whisper once it can run", async () => {
    renderWithClient(
      <>
        <VoiceSettings />
        <LocalWhisperCard recommended />
      </>,
      createMockClient(),
    );
    const browser = await screen.findByTestId("browser-stt-unavailable");
    await waitFor(() =>
      expect(screen.getByTestId("local-whisper-card").textContent).toContain("Recommended here"),
    );
    fireEvent.click(within(browser).getByRole("button", { name: "Use Local (Whisper)" }));
    expect(await screen.findByText(/audio never leaves it/)).toBeTruthy();
  });
});
