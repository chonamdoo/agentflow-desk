import { act, fireEvent, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useTapTooltip } from "@/components/common/tap-tooltip";
import { ComposerBox, type DraftComposerBoxProps } from "@/components/composer/composer-box";
import {
  Tooltip,
  TooltipContent,
  TooltipDisabledProvider,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { createBrowserStt, type SpeechToText } from "@/lib/voice/engines";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { readComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

/** A phrase followed by a pause long enough to end its segment. */

const KEY = "s-live-dictation";
const textbox = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const mic = () => screen.getByRole("button", { name: /^(Dictate|Stop dictation|Transcribing)/ });

/** The mock client with a push-to-talk shortcut set in Settings > Voice. */

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  useComposerStore.getState().setText(KEY, "Fix");
});

function Switchable(props: DraftComposerBoxProps) {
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
    expect(runs).toHaveLength(0);
    fireEvent.click(screen.getByTestId("voice-accept-target"));
    const run = runs[0];
    if (!run) throw new Error("No active dictation");
    return { run, runs, stop, cancel, send, stopWork, onKeyDown, view };
  }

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
    "discards late dictation after switching while preserving the original draft (%s)",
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
      expect(readComposerText(textbox())).toBe("");
      expect(getDraft(useComposerStore.getState(), KEY).text).toBe(
        mode === "edited" ? "other edit" : "Fix",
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
      cancel.mockImplementationOnce(() => run.onEnd("during release"));
      fireEvent.click(screen.getByText("Change conversation"));
      expect(cancel).toHaveBeenCalledTimes(1);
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
        expect(readComposerText(textbox())).toBe("new result");
      }
      expect(send).toHaveBeenCalledTimes(mode === "restart" ? 1 : 0);
      if (mode !== "unmount") view.unmount();
      expect(cancel).toHaveBeenCalledTimes(1);
    },
  );
  it("restores only the recording and ignores old results after a restart", () => {
    const { run, cancel, send } = begin();
    act(() => run.onText({ final: "old", draft: "" }));
    expect(readComposerText(textbox())).toBe("Fix old");
    fireEvent.click(cancelButton());
    expect(cancel).toHaveBeenCalledTimes(1);
    fireEvent.click(mic());
    act(() => {
      run.onText({ final: "late", draft: "" });
      run.onEnd();
    });
    expect(readComposerText(textbox())).toBe("Fix");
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
      if (reason === "escape") expect(readComposerText(textbox())).toBe("Fix");
      if (reason === "changed") expect(readComposerText(textbox())).toBe("New draft");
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
    expect(readComposerText(textbox())).toBe("Fix draft");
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
    fireEvent.click(screen.getByTestId("voice-accept-target"));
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
    expect(readComposerText(textbox())).toBe(`Fix ${prefix}tentative`);
    expect(send).not.toHaveBeenCalled();
  });

  it("preserves existing draft and manual edits after permission denial and ignores late results", () => {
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
    fireEvent.click(screen.getByTestId("voice-accept-target"));
    const rec = FakeRecognition.last;
    act(() => {
      rec?.onerror?.({ error: "not-allowed" });
      rec?.onend?.();
    });
    expect(screen.queryByTestId("dictation-toolbar")).toBeNull();
    expect(readComposerText(textbox())).toBe("Fix");
    expect(send).not.toHaveBeenCalled();

    act(() => {
      useComposerStore.getState().setText(KEY, "Fix manual edit");
      rec?.onresult?.({
        resultIndex: 0,
        results: [{ isFinal: true, 0: { transcript: "late after denial" } }],
      });
      rec?.onend?.();
    });
    expect(readComposerText(textbox())).toBe("Fix manual edit");
    expect(send).not.toHaveBeenCalled();
  });

  it("unmounts toolbar tooltips immediately when dictation hides the toolbar", () => {
    renderWithClient(
      <ComposerBox
        draftKey={KEY}
        placeholder="Message"
        onKeyDown={() => {}}
        dictationEngine={createBrowserStt()}
      >
        <span />
      </ComposerBox>,
    );
    const micButton = mic();
    fireEvent.pointerMove(micButton);
    fireEvent.focus(micButton);
    expect(document.querySelector('[data-slot="tooltip-content"]')).not.toBeNull();
    fireEvent.keyDown(window, { key: "m", code: "KeyM", ctrlKey: true, shiftKey: true });
    expect(screen.getByTestId("voice-before-recording").textContent).toContain("Browser speech");
    expect(screen.queryByTestId("dictation-toolbar")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.keyDown(window, { key: "m", code: "KeyM", ctrlKey: true, shiftKey: true });
    fireEvent.click(screen.getByTestId("voice-accept-target"));
    expect(screen.getByTestId("dictation-toolbar")).toBeTruthy();
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
  });

  it("closes a tap tooltip while disabled and opens it on the first tap after re-enabling", () => {
    function TapTooltipTarget() {
      const tip = useTapTooltip();
      return (
        <Tooltip {...tip.root}>
          <TooltipTrigger asChild>
            <button type="button" {...tip.trigger}>
              Trigger
            </button>
          </TooltipTrigger>
          <TooltipContent>Tip text</TooltipContent>
        </Tooltip>
      );
    }
    function ControlledProbe() {
      const [disabled, setDisabled] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setDisabled((d) => !d)}>
            Toggle disabled
          </button>
          <TooltipProvider>
            <TooltipDisabledProvider disabled={disabled}>
              <TapTooltipTarget />
            </TooltipDisabledProvider>
          </TooltipProvider>
        </>
      );
    }
    renderWithClient(<ControlledProbe />);
    const trigger = screen.getByRole("button", { name: "Trigger" });
    const toggleDisabled = screen.getByRole("button", { name: "Toggle disabled" });
    fireEvent.pointerDown(trigger, { pointerType: "touch" });
    fireEvent.click(trigger);
    expect(document.querySelector('[data-slot="tooltip-content"]')).not.toBeNull();
    fireEvent.click(toggleDisabled);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
    fireEvent.click(toggleDisabled);
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();
    fireEvent.pointerDown(trigger, { pointerType: "touch" });
    fireEvent.click(trigger);
    expect(document.querySelector('[data-slot="tooltip-content"]')).not.toBeNull();
  });
});
