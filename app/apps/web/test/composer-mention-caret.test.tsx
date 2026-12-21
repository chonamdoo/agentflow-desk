import { act, cleanup, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import { RoleChat } from "@/components/orchestration/role-chat";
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

  it("omits @ and / shortcut buttons across Composer and RoleChat and routes narrow overflow through Input tools (#2241)", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const freshClient: CodeDenClient = {
      ...client,
      getSnapshot: async () => ({
        ...snapshot,
        sessions: snapshot.sessions.filter((s) => s.role === "agent"),
        roleSessions: { orchestrator: null, pms: {} },
      }),
    };

    const setComposerWidth = (width: number) => {
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
        x: 0,
        y: 0,
        top: 0,
        left: 0,
        bottom: 120,
        right: width,
        width,
        height: 120,
        toJSON: () => ({}),
      } as DOMRect);
    };

    for (const language of ["en", "ko"] as const) {
      act(() => {
        useLocaleStore.getState().setLanguage(language);
      });
      const attachLabel = language === "ko" ? "파일 첨부" : "Attach files";
      const inputToolsLabel = language === "ko" ? "입력 도구" : "Input tools";
      const moreLabel = language === "ko" ? "더보기" : "More";
      const sendLabel = language === "ko" ? "전송" : "Send";
      const voicePattern = language === "ko" ? /받아쓰기/ : /Dictat/i;

      setComposerWidth(720);
      const { container } = renderWithClient(
        <Composer
          draftKey={`${KEY}-${language}`}
          source={{ kind: "project", projectId: PROJECT, provider: "fake" }}
          placeholder="Message"
          options={null}
          sending={false}
          onSend={vi.fn()}
        />,
        freshClient,
      );
      expect(container.querySelector(".message-shortcuts")).toBeNull();
      expect(screen.queryByRole("button", { name: /^@\s*(Mention|멘션)$/ })).toBeNull();
      expect(screen.queryByRole("button", { name: /^\/\s*(Skills|스킬)$/ })).toBeNull();
      expect(screen.getByRole("button", { name: attachLabel })).toBe(
        container.querySelector("button.message-attach"),
      );
      expect(container.querySelector("button.message-more")).toBeNull();
      expect(screen.queryByRole("button", { name: moreLabel })).toBeNull();
      expect(screen.getByRole("button", { name: voicePattern })).toBe(
        container.querySelector(".message-voice button"),
      );
      expect(screen.getByRole("button", { name: sendLabel })).toBe(
        container.querySelector("button[data-composer-submit]"),
      );
      cleanup();

      setComposerWidth(360);
      const { container: overflowContainer } = renderWithClient(
        <Composer
          draftKey={`${KEY}-overflow-${language}`}
          source={{ kind: "project", projectId: PROJECT, provider: "fake" }}
          placeholder="Message"
          options={
            <div className="message-settings">
              <button type="button">Permissions</button>
            </div>
          }
          hasOverflowOptions
          sending={false}
          onSend={vi.fn()}
        />,
        freshClient,
      );
      expect(overflowContainer.querySelector(".message-shortcuts")).toBeNull();
      expect(overflowContainer.querySelector("button.message-more")).toBeNull();
      expect(screen.queryByRole("button", { name: moreLabel })).toBeNull();
      const tools = overflowContainer.querySelector(".message-tools");
      expect(tools?.getAttribute("data-expanded")).toBe("false");
      const inputTools = screen.getByRole("button", { name: inputToolsLabel });
      expect(inputTools).toBe(overflowContainer.querySelector("button.message-attach"));
      fireEvent.keyDown(inputTools, { key: "Enter" });
      expect(await screen.findByRole("menuitem", { name: attachLabel })).toBeTruthy();
      const moreItem = screen.getByRole("menuitemcheckbox", { name: moreLabel });
      expect(moreItem.getAttribute("aria-checked")).toBe("false");
      fireEvent.click(moreItem);
      expect(tools?.getAttribute("data-expanded")).toBe("true");
      fireEvent.keyDown(inputTools, { key: "Enter" });
      const expandedMoreItem = await screen.findByRole("menuitemcheckbox", { name: moreLabel });
      expect(expandedMoreItem.getAttribute("aria-checked")).toBe("true");
      fireEvent.click(expandedMoreItem);
      expect(tools?.getAttribute("data-expanded")).toBe("false");
      fireEvent.keyDown(inputTools, { key: "Enter" });
      expect(
        (await screen.findByRole("menuitemcheckbox", { name: moreLabel })).getAttribute(
          "aria-checked",
        ),
      ).toBe("false");
      cleanup();

      const { container: steerContainer } = renderWithClient(
        <Composer
          draftKey={`${KEY}-steer-${language}`}
          source={{ kind: "project", projectId: PROJECT, provider: "fake" }}
          placeholder="Message"
          options={null}
          running
          canSteer
          sending={false}
          onSend={vi.fn()}
        />,
        freshClient,
      );
      expect(steerContainer.querySelector("button.message-more")).toBeNull();
      expect(screen.getByRole("button", { name: inputToolsLabel })).toBe(
        steerContainer.querySelector("button.message-attach"),
      );
      cleanup();
    }

    setComposerWidth(360);
    const { container: roleContainer } = renderWithClient(
      <RoleChat kind="pm" projectId={PROJECT} focusedStart empty={() => null} />,
      freshClient,
      { withRouter: true },
    );
    await screen.findByTestId("role-chat-start");
    expect(roleContainer.querySelector(".message-shortcuts")).toBeNull();
    expect(screen.queryByRole("button", { name: /^@\s*(Mention|멘션)$/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^\/\s*(Skills|스킬)$/ })).toBeNull();
    expect(roleContainer.querySelector("button.message-more")).toBeNull();
    expect(screen.queryByRole("button", { name: "더보기" })).toBeNull();
    expect(screen.getByRole("button", { name: "파일 첨부" })).toBe(
      roleContainer.querySelector("button.message-attach"),
    );
    expect(roleContainer.querySelectorAll('button[data-composer-picker="model"]')).toHaveLength(1);
    expect(roleContainer.querySelector(".message-tools a")).toBeNull();
    expect(roleContainer.querySelector(".message-voice button")).not.toBeNull();
    cleanup();

    const { container: homeContainer } = renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      freshClient,
      { withRouter: true },
    );
    await screen.findByTestId("role-chat-start");
    expect(homeContainer.querySelector(".message-shortcuts")).toBeNull();
    expect(homeContainer.querySelector("button.message-more")).toBeNull();
    expect(screen.queryByRole("button", { name: "더보기" })).toBeNull();
    expect(screen.getByRole("button", { name: "파일 첨부" })).toBe(
      homeContainer.querySelector("button.message-attach"),
    );
    expect(homeContainer.querySelectorAll('button[data-composer-picker="model"]')).toHaveLength(1);
    expect(homeContainer.querySelector('[data-composer-picker="context"]')).toBeNull();
  });

  it("opens, dismisses, reopens, and inserts @ and / via real typing (#2241)", async () => {
    const box = renderComposer();
    expect(document.querySelector(".message-shortcuts")).toBeNull();

    fireEvent.change(box, { target: { value: "@", selectionStart: 1, selectionEnd: 1 } });
    await screen.findByRole("option", { name: "README.md, file" });

    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();

    fireEvent.change(box, { target: { value: "@R", selectionStart: 2, selectionEnd: 2 } });
    const reopenedMention = await screen.findByRole("option", { name: "README.md, file" });
    fireEvent.mouseDown(reopenedMention);
    expect(box.value).toBe("@README.md ");
    expect(box.selectionStart).toBe("@README.md ".length);

    fireEvent.change(box, { target: { value: "/", selectionStart: 1, selectionEnd: 1 } });
    const slashList = await screen.findByRole("listbox", { name: "Commands & skills" });
    const commandsGroup = await within(slashList).findByRole("group", { name: "Commands" });
    expect(
      await within(commandsGroup).findByRole("option", { name: "/compact, command" }),
    ).toBeTruthy();
    const skillsGroup = await within(slashList).findByRole("group", { name: "Skills" });
    expect(
      await within(skillsGroup).findByRole("option", { name: "/skill:review-diff, skill" }),
    ).toBeTruthy();

    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();

    fireEvent.change(box, { target: { value: "/rev", selectionStart: 4, selectionEnd: 4 } });
    const reopenedSlash = await screen.findByRole("listbox", { name: "Commands & skills" });
    const reopenedSkills = await within(reopenedSlash).findByRole("group", { name: "Skills" });
    const skillOption = await within(reopenedSkills).findByRole("option", {
      name: "/skill:review-diff, skill",
    });
    fireEvent.mouseDown(skillOption);
    expect(box.value).toBe("/skill:review-diff ");
    expect(box.selectionStart).toBe("/skill:review-diff ".length);
    expect(box.selectionEnd).toBe("/skill:review-diff ".length);
  });
});
