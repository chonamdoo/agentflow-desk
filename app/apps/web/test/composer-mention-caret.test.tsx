import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PROJECT = "p-storefront";
const KEY = "mention-caret";
const FOLLOW_UP = "U07 real mention and attachment persistence";
const EXPECTED_END = `@README.md ${FOLLOW_UP}`;

function renderComposer() {
  const client: CodeDenClient = {
    ...createMockClient(),
    searchProjectMentions: vi.fn(async () => [
      { path: "README.md", kind: "file" as const },
      { path: "src/index.ts", kind: "file" as const },
    ]),
    listProjectSlashCommands: vi.fn(async () => [
      { name: "compact", description: "Compact conversation", kind: "command" as const },
      {
        name: "review-diff",
        description: "Review diff",
        kind: "skill" as const,
        provider: "fake",
      },
    ]),
  };
  renderWithClient(
    <Composer
      draftKey={KEY}
      source={{ kind: "project", projectId: PROJECT, provider: "fake" }}
      placeholder="Message the agent"
      options={null}
      sending={false}
      onSend={vi.fn()}
    />,
    client,
  );
  return screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
}

function typeCharAtCaret(box: HTMLTextAreaElement, ch: string) {
  const start = box.selectionStart ?? box.value.length;
  const end = box.selectionEnd ?? start;
  const nextValue = `${box.value.slice(0, start)}${ch}${box.value.slice(end)}`;
  const nextCaret = start + ch.length;
  fireEvent.change(box, {
    target: { value: nextValue, selectionStart: nextCaret, selectionEnd: nextCaret },
  });
  box.setSelectionRange(nextCaret, nextCaret);
}

describe("Composer mention insertion caret determinism (#1169)", () => {
  beforeEach(() => {
    useComposerStore.setState({ drafts: {} });
    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("places caret synchronously after end-of-input mention click and never rewinds past fast typing", async () => {
    const queuedFrames: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      queuedFrames.push(cb);
      return queuedFrames.length;
    });

    const box = renderComposer();
    fireEvent.change(box, { target: { value: "@", selectionStart: 1, selectionEnd: 1 } });

    const option = await screen.findByRole("option", { name: "README.md, file" });
    fireEvent.mouseDown(option);

    expect(box.value).toBe("@README.md ");
    expect(box.selectionStart).toBe("@README.md ".length);
    expect(box.selectionEnd).toBe("@README.md ".length);

    typeCharAtCaret(box, FOLLOW_UP[0] ?? "");
    expect(box.value).toBe("@README.md U");
    expect(box.selectionStart).toBe(12);

    while (queuedFrames.length > 0) {
      const cb = queuedFrames.shift();
      cb?.(16.6);
    }

    expect(box.selectionStart).toBe(12);
    expect(box.selectionEnd).toBe(12);

    for (const ch of FOLLOW_UP.slice(1)) {
      typeCharAtCaret(box, ch);
    }

    expect(box.value).toBe(EXPECTED_END);
    expect(box.value).not.toBe("@README.md 07 real mention and attachment persistenceU");
  });
});
