import { fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import { RoleChat } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { useComposerStore } from "@/stores/composer";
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
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("keeps QA in order across a delayed frame after picking a home bot (#1215)", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const bot = { botId: "qa", slug: "bot-qa-check", displayName: "QA check", state: "active" };
    vi.spyOn(window, "fetch").mockImplementation(async (url) => {
      if (!String(url).endsWith("/api/bots")) throw new Error("Unexpected request");
      return Response.json({ bots: [bot] });
    });
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, {
      ...client,
      getSnapshot: async () => ({
        ...snapshot,
        sessions: snapshot.sessions.filter((s) => s.role === "agent"),
        roleSessions: { orchestrator: null, pms: {} },
      }),
    });
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    typeCharAtCaret(box, "@");
    const option = await screen.findByRole("option", { name: /QA check/ });
    const frames: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => frames.push(cb));
    fireEvent.mouseDown(option);
    expect(box.value).toBe("@bot-qa-check ");
    typeCharAtCaret(box, "Q");
    for (const frame of frames.splice(0)) frame(16.6);
    typeCharAtCaret(box, "A");
    expect(box.value).toBe("@bot-qa-check QA");
    expect(box.selectionStart).toBe(box.value.length);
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

  it("keeps caret immediately after mid-sentence mention picked with Enter or Tab", async () => {
    const queuedFrames: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      queuedFrames.push(cb);
      return queuedFrames.length;
    });

    const box = renderComposer();
    fireEvent.change(box, {
      target: { value: "check @ please", selectionStart: 7, selectionEnd: 7 },
    });
    await screen.findByRole("option", { name: "README.md, file" });

    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("check @README.md  please");
    expect(box.selectionStart).toBe("check @README.md ".length);
    expect(box.selectionEnd).toBe("check @README.md ".length);

    typeCharAtCaret(box, "n");
    while (queuedFrames.length > 0) {
      queuedFrames.shift()?.(16.6);
    }
    typeCharAtCaret(box, "o");
    typeCharAtCaret(box, "w");
    expect(box.value).toBe("check @README.md now please");

    fireEvent.change(box, {
      target: { value: "see @ later", selectionStart: 5, selectionEnd: 5 },
    });
    await screen.findByRole("option", { name: "README.md, file" });

    fireEvent.keyDown(box, { key: "Tab" });
    expect(box.value).toBe("see @README.md  later");
    expect(box.selectionStart).toBe("see @README.md ".length);
    expect(box.selectionEnd).toBe("see @README.md ".length);

    typeCharAtCaret(box, "o");
    typeCharAtCaret(box, "k");
    expect(box.value).toBe("see @README.md ok later");
  });

  it("does not schedule delayed setSelectionRange calls after subsequent user edits", async () => {
    const queuedFrames: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      queuedFrames.push(cb);
      return queuedFrames.length;
    });

    const box = renderComposer();
    const selSpy = vi.spyOn(box, "setSelectionRange");
    fireEvent.change(box, { target: { value: "@", selectionStart: 1, selectionEnd: 1 } });
    const option = await screen.findByRole("option", { name: "README.md, file" });

    selSpy.mockClear();
    fireEvent.mouseDown(option);
    expect(selSpy).toHaveBeenCalledTimes(1);
    expect(selSpy).toHaveBeenLastCalledWith(11, 11);

    selSpy.mockClear();
    fireEvent.change(box, {
      target: { value: "@README.md U", selectionStart: 12, selectionEnd: 12 },
    });
    while (queuedFrames.length > 0) {
      queuedFrames.shift()?.(16.6);
    }

    expect(selSpy).not.toHaveBeenCalled();
  });
});
