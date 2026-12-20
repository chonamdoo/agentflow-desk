import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type ComponentProps, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ComposerBox } from "@/components/composer/composer-box";
import { ShortcutRecorder } from "@/components/settings/voice-controls";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { createBrowserStt, type SpeechToText } from "@/lib/voice/engines";
import type { SamplesListener } from "@/lib/voice/mic-capture";
import { createSegmentedStt } from "@/lib/voice/segmented-stt";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { renderWithClient } from "./utils";

const RATE = 16_000;
const tone = (ms: number, amp: number) =>
  Float32Array.from(
    { length: (RATE * ms) / 1000 },
    (_, i) => amp * Math.sin((2 * Math.PI * 220 * i) / RATE),
  );
/** A phrase followed by a pause long enough to end its segment. */
const phrase = () => {
  const out = new Float32Array(tone(700, 0.3).length + tone(800, 0.001).length);
  out.set(tone(700, 0.3));
  out.set(tone(800, 0.001), tone(700, 0.3).length);
  return out;
};

const KEY = "s-live-dictation";
const textbox = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const mic = () => screen.getByRole("button", { name: /^(Dictate|Stop dictation|Transcribing)/ });

function renderComposer(engine: SpeechToText, client?: CodeDenClient) {
  return renderWithClient(
    <ComposerBox
      draftKey={KEY}
      placeholder="Message the agent"
      onKeyDown={() => {}}
      dictationEngine={engine}
    >
      <span />
    </ComposerBox>,
    client,
  );
}

/** The mock client with a push-to-talk shortcut set in Settings > Voice. */
function withPushToTalk(combo: string): CodeDenClient {
  const client = createMockClient();
  return {
    ...client,
    getSnapshot: async () => {
      const s = await client.getSnapshot();
      s.settings.voice.dictation.pushToTalkShortcut = combo;
      return s;
    },
  };
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  useComposerStore.getState().setText(KEY, "Fix");
});

describe("live dictation in the composer", () => {
  it("shows text phrase by phrase while speaking, and the joined segments after stop", async () => {
    let feed: SamplesListener = () => {};
    const replies = ["the flaky test", "in checkout", "please"];
    const transcribe = vi.fn(async () => replies[transcribe.mock.calls.length - 1] ?? "");
    const engine = createSegmentedStt({
      supported: true,
      capture: async (onSamples) => {
        feed = onSamples;
        return { stop: () => {} };
      },
      transcribe,
    });
    renderComposer(engine);
    fireEvent.click(mic());
    expect(mic().getAttribute("aria-pressed")).toBe("true");
    // Before any text: a "Listening…" indicator, then a live level once audio arrives.
    expect(screen.getByRole("status").textContent).toMatch(/^Listening…/);
    await act(async () => feed(tone(200, 0.001), RATE));
    expect(screen.getByTestId("dictation-level")).toBeTruthy();

    await act(async () => feed(phrase(), RATE));
    await waitFor(() => expect(textbox().value).toBe("Fix the flaky test"));
    // Still listening: the text arrived before stop.
    expect(mic().getAttribute("aria-pressed")).toBe("true");
    await act(async () => feed(phrase(), RATE));
    await waitFor(() => expect(textbox().value).toBe("Fix the flaky test in checkout"));

    // Stop mid-phrase: the last segment is flushed and transcribed.
    await act(async () => feed(tone(500, 0.3), RATE));
    fireEvent.click(mic());
    await waitFor(() => expect(screen.queryByTestId("dictation-toolbar")).toBeNull());
    expect(transcribe).toHaveBeenCalledTimes(3);
    expect(textbox().value).toBe("Fix the flaky test in checkout please");
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe(
      "Fix the flaky test in checkout please",
    );
    expect(mic().getAttribute("aria-pressed")).toBe("false");
  });

  it("keeps interim speech accessible outside the draft until it settles", () => {
    let handlers: Parameters<SpeechToText["start"]>[0] | undefined;
    const engine: SpeechToText = {
      supported: true,
      live: "interim",
      finishesAfterStop: false,
      start: (o) => {
        handlers = o;
      },
      stop: vi.fn(),
    };
    renderComposer(engine);
    fireEvent.click(mic());
    expect(screen.queryByTestId("dictation-level")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("Listening…");
    act(() => handlers?.onText({ final: "", draft: "the fla" }));
    expect(screen.getByTestId("dictation-draft").textContent).toBe("the fla");
    expect(textbox().value).toBe("Fix");
    act(() => handlers?.onText({ final: "the flaky test", draft: "" }));
    expect(textbox().value).toBe("Fix the flaky test");
    expect(screen.queryByTestId("dictation-draft")).toBeNull();
    fireEvent.click(mic());
    expect(engine.stop).toHaveBeenCalled();
    expect(screen.queryByTestId("dictation-toolbar")).toBeNull();
  });

  it("adds no space between typed and dictated text in a language written without spaces", () => {
    let handlers: Parameters<SpeechToText["start"]>[0] | undefined;
    const engine: SpeechToText = {
      supported: true,
      live: "segments",
      finishesAfterStop: false,
      start: (o) => {
        handlers = o;
      },
      stop: vi.fn(),
    };
    useComposerStore.getState().setText(KEY, "请修复");
    renderComposer(engine);
    fireEvent.click(mic());
    act(() => handlers?.onText({ final: "不稳定的测试", draft: "" }));
    expect(textbox().value).toBe("请修复不稳定的测试");
  });

  it("waits for the last segments after stop, then keeps the text when an error ends dictation", () => {
    let handlers: Parameters<SpeechToText["start"]>[0] | undefined;
    const engine: SpeechToText = {
      supported: true,
      live: "segments",
      finishesAfterStop: true,
      start: (o) => {
        handlers = o;
      },
      stop: vi.fn(),
    };
    renderComposer(engine);
    fireEvent.click(mic());
    act(() => handlers?.onText({ final: "the flaky test", draft: "" }));
    act(() => handlers?.onPending?.(1));
    expect(screen.getByRole("status").textContent).toBe("Transcribing…");
    fireEvent.click(mic());
    expect(screen.getByRole("status").textContent).toBe("Transcribing…");
    expect(screen.queryByRole("button", { name: /Stop dictation|Send draft/ })).toBeNull();
    act(() => handlers?.onError("The network is down."));
    act(() => handlers?.onEnd());
    expect(textbox().value).toBe("Fix the flaky test");
    expect((mic() as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByTestId("dictation-toolbar")).toBeNull();
  });

  it("is disabled when no engine is available", () => {
    const engine: SpeechToText = {
      supported: false,
      live: "interim",
      finishesAfterStop: false,
      start: vi.fn(),
      stop: vi.fn(),
    };
    renderComposer(engine);
    const button = screen.getByRole("button", { name: /^Dictation isn't available/ });
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });
});

function Switchable(props: ComponentProps<typeof ComposerBox>) {
  const [key, setKey] = useState(props.draftKey);
  const [busy, setBusy] = useState(props.voiceBusy);
  return (
    <>
      <button type="button" onClick={() => setBusy(false)}>
        Finish work
      </button>
      <button type="button" onClick={() => setKey("other")}>
        Change conversation
      </button>
      <ComposerBox {...props} draftKey={key} voiceBusy={busy} />
    </>
  );
}

describe("dictation toolbar", () => {
  const sendButton = () => screen.getByRole("button", { name: "Send draft with dictation" });
  const cancelButton = () => screen.getByRole("button", { name: "Cancel dictation" });
  function begin(busy = false) {
    const runs: Parameters<SpeechToText["start"]>[0][] = [];
    const stop = vi.fn();
    const cancel = vi.fn();
    const send = vi.fn(() => getDraft(useComposerStore.getState(), KEY));
    const stopWork = vi.fn();
    const onKeyDown = vi.fn();
    const engine: SpeechToText = {
      supported: true,
      live: "interim",
      finishesAfterStop: true,
      start: (run) => runs.push(run),
      stop,
      cancel,
    };
    useComposerStore
      .getState()
      .addAttachments(KEY, [{ type: "file", id: "doc", name: "login.ts", path: "app/login.ts" }]);
    const view = renderWithClient(
      <Switchable
        draftKey={KEY}
        placeholder="Message"
        onKeyDown={onKeyDown}
        dictationEngine={engine}
        voiceSend={send}
        voiceBusy={busy}
        voiceStop={stopWork}
      >
        <span />
      </Switchable>,
    );
    fireEvent.click(mic());
    const run = runs[0];
    if (!run) throw new Error("No active dictation");
    return { run, runs, stop, cancel, send, stopWork, onKeyDown, view };
  }

  it("keeps named image previews and file removal available through dictation", () => {
    const image = {
      type: "image" as const,
      id: "preview",
      name: "screen-diff.png",
      mediaType: "image/png" as const,
      data: "iVBORw==",
      previewUrl: "data:image/png;base64,iVBORw==",
    };
    useComposerStore.getState().addAttachments(KEY, [image]);
    const { send } = begin();
    const preview = screen.getByAltText(image.name);
    const details = preview.closest("details");
    expect(details?.open).toBe(false);
    fireEvent.click(screen.getByText(image.name));
    expect(details?.open).toBe(true);
    expect(preview.getAttribute("src")).toBe(image.previewUrl);
    fireEvent.click(cancelButton());
    expect(screen.getByText("login.ts")).toBeTruthy();
    expect(getDraft(useComposerStore.getState(), KEY).attachments[0]).toEqual(image);
    fireEvent.click(screen.getByRole("button", { name: "Remove screen-diff.png" }));
    expect(screen.queryByAltText(image.name)).toBeNull();
    expect(getDraft(useComposerStore.getState(), KEY).attachments.map((a) => a.name)).toEqual([
      "login.ts",
    ]);
    expect(textbox().value).toBe("Fix");
    expect(send).not.toHaveBeenCalled();
  });

  it("never turns a held stop action into a send when work ends", () => {
    const { run, stop, send } = begin(true);
    act(() => run.onText({ final: "confirmed", draft: "" }));
    const button = screen.getByRole("button", { name: "Stop task" });
    fireEvent.pointerDown(button);
    fireEvent.click(screen.getByText("Finish work"));
    fireEvent.pointerUp(button);
    fireEvent.click(button);
    act(() => run.onEnd());
    expect(stop).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
  });
  it.each(["unchanged", "edited", "send"])(
    "finishes only a stopped, unchanged original draft after switching (%s)",
    (mode) => {
      const { run, send } = begin();
      fireEvent.click(mode === "send" ? sendButton() : mic());
      fireEvent.click(screen.getByText("Change conversation"));
      act(() => {
        if (mode === "edited") useComposerStore.getState().setText(KEY, "other edit");
        run.onText({ final: "last", draft: "" });
        run.onEnd();
        run.onText({ final: "too late", draft: "" });
      });
      expect(textbox().value).toBe("");
      expect(getDraft(useComposerStore.getState(), KEY).text).toBe(
        mode === "edited" ? "other edit" : mode === "send" ? "Fix" : "Fix last",
      );
      expect(send).not.toHaveBeenCalled();
    },
  );
  it.each(["unmount", "restart", "epoch"])(
    "revokes stopped recording after a switch and %s",
    (mode) => {
      useComposerStore.getState().setText(KEY, "");
      const { run, runs, view, cancel, send } = begin();
      fireEvent.click(mic());
      fireEvent.click(screen.getByText("Change conversation"));
      expect(cancel).not.toHaveBeenCalled();
      cancel.mockImplementationOnce(() => run.onEnd("during release"));
      if (mode === "unmount") view.unmount();
      if (mode === "epoch") act(() => useComposerDraftAuthEpoch.setState((epoch) => epoch + 1));
      if (mode === "restart") fireEvent.click(mic());
      act(() => {
        run.onText({ final: "old result", draft: "" });
        run.onEnd("stale fallback");
      });
      expect(getDraft(useComposerStore.getState(), KEY).text).toBe("");
      expect(getDraft(useComposerStore.getState(), "other").text).toBe("");
      expect(cancel).toHaveBeenCalledTimes(1);
      if (mode === "restart") {
        const current = runs[1];
        if (!current) throw Error("Recording did not restart");
        fireEvent.click(sendButton());
        act(() => {
          current.onText({ final: "new result", draft: "" });
          current.onEnd();
          current.onEnd();
        });
        expect(textbox().value).toBe("new result");
      }
      expect(send).toHaveBeenCalledTimes(mode === "restart" ? 1 : 0);
      if (mode !== "unmount") view.unmount();
      expect(cancel).toHaveBeenCalledTimes(1);
    },
  );
  it("releases ownership once detached transcription has ended", () => {
    const { run, cancel, view } = begin();
    fireEvent.click(mic());
    fireEvent.click(screen.getByText("Change conversation"));
    act(() => run.onEnd("unconfirmed words"));
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("Fix unconfirmed words");
    view.unmount();
    expect(cancel).not.toHaveBeenCalled();
  });
  it.each(["cancel", "escape", "unmount"])("aborts the pending conversion on %s", (mode) => {
    const { run, send, cancel, view } = begin();
    fireEvent.click(sendButton());
    if (mode === "escape") fireEvent.keyDown(window, { key: "Escape" });
    if (mode === "unmount") view.unmount();
    if (mode === "cancel") fireEvent.click(cancelButton());
    expect(cancel).toHaveBeenCalledTimes(1);
    act(() => {
      run.onText({ final: "too late", draft: "" });
      run.onEnd();
    });
    expect(send).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("Fix");
  });
  it("restores only the recording and ignores old results after a restart", () => {
    const { run, cancel, send } = begin();
    act(() => run.onText({ final: "old", draft: "" }));
    expect(textbox().value).toBe("Fix old");
    fireEvent.click(cancelButton());
    expect(cancel).toHaveBeenCalledTimes(1);
    fireEvent.click(mic());
    act(() => {
      run.onText({ final: "late", draft: "" });
      run.onEnd();
    });
    expect(textbox().value).toBe("Fix");
    expect(getDraft(useComposerStore.getState(), KEY).attachments[0]?.name).toBe("login.ts");
    expect(mic().getAttribute("aria-pressed")).toBe("true");
    expect(send).not.toHaveBeenCalled();
  });
  it("sends once with final speech and original attachments only after end", () => {
    const { run, stop, send, onKeyDown } = begin();
    fireEvent.keyDown(textbox(), { key: "Enter" });
    expect(onKeyDown).not.toHaveBeenCalled();
    fireEvent.click(sendButton());
    expect(stop).toHaveBeenCalledTimes(1);
    expect(send).not.toHaveBeenCalled();
    act(() => {
      run.onText({ final: "마지막 단어", draft: "" });
      run.onEnd();
      run.onEnd();
    });
    expect(send).toHaveBeenCalledTimes(1);
    expect(send.mock.results[0]?.value).toMatchObject({
      text: "Fix 마지막 단어",
      attachments: [{ id: "doc" }],
    });
  });
  it.each(["empty", "error", "escape", "unmount", "changed", "attachment"])(
    "does not send after %s",
    (reason) => {
      const { run, send, view } = begin();
      if (reason !== "empty") act(() => run.onText({ final: "first", draft: "" }));
      fireEvent.click(sendButton());
      if (reason === "escape") fireEvent.keyDown(window, { key: "Escape" });
      if (reason === "unmount") view.unmount();
      act(() => {
        if (reason === "error") run.onError("offline");
        if (reason === "changed") useComposerStore.getState().setText(KEY, "New draft");
        if (reason === "attachment") useComposerStore.getState().removeAttachment(KEY, "doc");
        if (reason !== "empty") run.onText({ final: "late", draft: "" });
        run.onEnd();
      });
      expect(send).not.toHaveBeenCalled();
      if (reason === "escape") expect(textbox().value).toBe("Fix");
      if (reason === "changed") expect(textbox().value).toBe("New draft");
    },
  );
  it("keeps work stop separate from recording stop", () => {
    const { run, stop, stopWork, send } = begin(true);
    expect(screen.queryByRole("button", { name: "Send draft with dictation" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Stop task" }));
    expect(stopWork).toHaveBeenCalledTimes(1);
    expect(stop).not.toHaveBeenCalled();
    fireEvent.click(mic());
    act(() => {
      run.onText({ final: "draft", draft: "" });
      run.onEnd();
    });
    expect(stop).toHaveBeenCalledTimes(1);
    expect(stopWork).toHaveBeenCalledTimes(1);
    expect(send).not.toHaveBeenCalled();
    expect(textbox().value).toBe("Fix draft");
  });
});

describe("push-to-talk", () => {
  const COMBO = "mod+shift+space";
  const held = { key: " ", code: "Space", ctrlKey: true, shiftKey: true };

  it("starts on keydown and stops when the main key is released", async () => {
    let handlers: Parameters<SpeechToText["start"]>[0] | undefined;
    const engine: SpeechToText = {
      supported: true,
      live: "interim",
      finishesAfterStop: false,
      start: vi.fn<SpeechToText["start"]>((o) => {
        handlers = o;
      }),
      stop: vi.fn(),
    };
    renderComposer(engine, withPushToTalk(COMBO));
    // The shortcut shows on the button once Settings have loaded.
    await screen.findByRole("button", { name: /· hold Ctrl\+Shift\+Space$/ });

    fireEvent.keyDown(window, held);
    expect(engine.start).toHaveBeenCalledTimes(1);
    expect(mic().getAttribute("aria-pressed")).toBe("true");
    // Holding the keys repeats keydown; dictation doesn't restart.
    fireEvent.keyDown(window, { ...held, repeat: true });
    expect(engine.start).toHaveBeenCalledTimes(1);

    act(() => handlers?.onText({ final: "the flaky test", draft: "" }));
    // Letting go of a modifier first keeps listening; only the main key ends it.
    fireEvent.keyUp(window, { key: "Shift", code: "ShiftLeft", ctrlKey: true });
    expect(engine.stop).not.toHaveBeenCalled();
    expect(mic().getAttribute("aria-pressed")).toBe("true");
    fireEvent.keyUp(window, { key: " ", code: "Space", ctrlKey: true });
    expect(engine.stop).toHaveBeenCalledTimes(1);
    expect(mic().getAttribute("aria-pressed")).toBe("false");
    expect(textbox().value).toBe("Fix the flaky test");
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("Fix the flaky test");
  });

  it("leaves a key without a modifier to typing in the composer", async () => {
    // A bare key, as the recorder used to save (or a hand-edited settings file has).
    const engine: SpeechToText = {
      supported: true,
      live: "interim",
      finishesAfterStop: false,
      start: vi.fn(),
      stop: vi.fn(),
    };
    renderComposer(engine, withPushToTalk("space"));
    await screen.findByRole("button", { name: /· hold Space$/ });

    textbox().focus();
    // fireEvent returns false when a handler called preventDefault (the space isn't typed).
    const typed = fireEvent.keyDown(textbox(), { key: " ", code: "Space" });
    expect(typed).toBe(true);
    expect(engine.start).not.toHaveBeenCalled();
    expect(mic().getAttribute("aria-pressed")).toBe("false");

    // Outside a text field the key still holds to dictate.
    expect(fireEvent.keyDown(window, { key: " ", code: "Space" })).toBe(false);
    expect(engine.start).toHaveBeenCalledTimes(1);
    fireEvent.keyUp(window, { key: " ", code: "Space" });
    expect(engine.stop).toHaveBeenCalledTimes(1);
  });

  it("keeps a dictation started with the button going while its main key is typed", async () => {
    const engine: SpeechToText = {
      supported: true,
      live: "interim",
      finishesAfterStop: false,
      start: vi.fn(),
      stop: vi.fn(),
    };
    renderComposer(engine, withPushToTalk(COMBO));
    await screen.findByRole("button", { name: /· hold Ctrl\+Shift\+Space$/ });

    fireEvent.click(mic());
    textbox().focus();
    fireEvent.keyDown(textbox(), { key: " ", code: "Space" });
    fireEvent.keyUp(textbox(), { key: " ", code: "Space" });
    expect(engine.stop).not.toHaveBeenCalled();
    expect(mic().getAttribute("aria-pressed")).toBe("true");
  });
});

describe("push-to-talk shortcut recorder", () => {
  const recorder = () => {
    const onChange = vi.fn();
    render(<ShortcutRecorder value={null} onChange={onChange} />);
    const button = screen.getByRole("button", { name: "Push-to-talk shortcut" });
    fireEvent.click(button);
    return { onChange, button };
  };

  it.each([
    [
      "Ctrl+Shift+Space",
      { key: " ", code: "Space", ctrlKey: true, shiftKey: true },
      "mod+shift+space",
    ],
    ["Alt+D", { key: "d", code: "KeyD", altKey: true }, "alt+d"],
    ["an F key on its own", { key: "F8", code: "F8" }, "f8"],
  ])("records %s", (_, keys, combo) => {
    const { onChange, button } = recorder();
    fireEvent.keyDown(button, keys);
    expect(onChange).toHaveBeenCalledWith(combo);
  });

  it.each([
    ["Space", { key: " ", code: "Space" }],
    ["a letter", { key: "a", code: "KeyA" }],
    ["Shift and a letter", { key: "A", code: "KeyA", shiftKey: true }],
    ["Enter", { key: "Enter", code: "Enter" }],
  ])("doesn't save %s on its own, which would take over that key", (_, keys) => {
    const { onChange, button } = recorder();
    fireEvent.keyDown(button, keys);
    expect(onChange).not.toHaveBeenCalled();
    expect(button.textContent).toContain("Add Ctrl or Alt…");
    // Still recording: a combo with a modifier is saved.
    fireEvent.keyDown(button, { key: " ", code: "Space", ctrlKey: true, shiftKey: true });
    expect(onChange).toHaveBeenCalledWith("mod+shift+space");
  });
});

describe("browser speech recognition in the composer", () => {
  /** The browser's recognition, scripted: the test fires its results and its end. */
  class FakeRecognition {
    static last: FakeRecognition | null = null;
    lang = "";
    continuous = false;
    interimResults = false;
    stopped = false;
    onresult: ((e: unknown) => void) | null = null;
    onerror: ((e: unknown) => void) | null = null;
    onend: (() => void) | null = null;
    start() {
      FakeRecognition.last = this;
    }
    stop() {
      this.stopped = true;
    }
  }
  const w = window as unknown as { SpeechRecognition?: unknown };
  beforeEach(() => {
    FakeRecognition.last = null;
    w.SpeechRecognition = FakeRecognition;
  });
  afterEach(() => {
    delete w.SpeechRecognition;
  });

  it.each(["", "settled "])("retains unconfirmed speech after %s without sending it", (prefix) => {
    const send = vi.fn();
    renderWithClient(
      <ComposerBox
        draftKey={KEY}
        placeholder="Message"
        onKeyDown={() => {}}
        voiceSend={send}
        dictationEngine={createBrowserStt()}
      >
        <span />
      </ComposerBox>,
    );
    fireEvent.click(mic());
    const rec = FakeRecognition.last;
    act(() =>
      rec?.onresult?.({
        resultIndex: 0,
        results: [
          { isFinal: true, 0: { transcript: prefix } },
          { isFinal: false, 0: { transcript: "tentative" } },
        ],
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Send draft with dictation" }));
    act(() => rec?.onend?.());
    expect(textbox().value).toBe(`Fix ${prefix}tentative`);
    expect(send).not.toHaveBeenCalled();
  });

  it("keeps interim words the service never finalised when recognition ends", () => {
    renderComposer(createBrowserStt());
    fireEvent.click(mic());
    const rec = FakeRecognition.last;
    expect(rec?.interimResults).toBe(true);

    act(() =>
      rec?.onresult?.({
        resultIndex: 0,
        results: {
          length: 2,
          0: { isFinal: true, 0: { transcript: "the flaky test" } },
          1: { isFinal: false, 0: { transcript: " in checkout" } },
        },
      }),
    );
    // Interim words show muted, outside the draft.
    expect(textbox().value).toBe("Fix the flaky test");
    expect(screen.getByTestId("dictation-draft").textContent).toBe("in checkout");

    fireEvent.click(mic());
    expect(rec?.stopped).toBe(true);
    // The browser ends recognition after stop without finalising them: they join the draft.
    act(() => rec?.onend?.());
    expect(textbox().value).toBe("Fix the flaky test in checkout");
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("Fix the flaky test in checkout");
    expect(screen.queryByTestId("dictation-toolbar")).toBeNull();
    expect(mic().getAttribute("aria-pressed")).toBe("false");
  });
});
