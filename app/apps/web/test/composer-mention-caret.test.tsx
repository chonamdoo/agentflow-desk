import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import {
  readComposerSelection,
  readComposerText,
  setComposerText,
} from "./composer-test-helpers";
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
  return screen.getByRole("combobox", { name: "Message" });
}

function typeCharAtCaret(box: HTMLElement, ch: string) {
  const current = readComposerText(box);
  const sel = readComposerSelection(box);
  const start = sel.start;
  const end = sel.end;
  const nextValue = `${current.slice(0, start)}${ch}${current.slice(end)}`;
  const nextCaret = start + ch.length;
  setComposerText(box, nextValue, { start: nextCaret, end: nextCaret });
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
    setComposerText(box, "@", { start: 1, end: 1 });

    const option = await screen.findByRole("option", { name: "README.md, file" });
    fireEvent.mouseDown(option);

    expect(readComposerText(box)).toBe("@README.md ");
    expect(readComposerSelection(box).start).toBe("@README.md ".length);
    expect(readComposerSelection(box).end).toBe("@README.md ".length);

    typeCharAtCaret(box, FOLLOW_UP[0] ?? "");
    expect(readComposerText(box)).toBe("@README.md U");
    expect(readComposerSelection(box).start).toBe(12);

    while (queuedFrames.length > 0) {
      const cb = queuedFrames.shift();
      cb?.(16.6);
    }

    expect(readComposerSelection(box).start).toBe(12);
    expect(readComposerSelection(box).end).toBe(12);

    for (const ch of FOLLOW_UP.slice(1)) {
      typeCharAtCaret(box, ch);
    }

    expect(readComposerText(box)).toBe(EXPECTED_END);
    expect(readComposerText(box)).not.toBe("@README.md 07 real mention and attachment persistenceU");
  });
});
