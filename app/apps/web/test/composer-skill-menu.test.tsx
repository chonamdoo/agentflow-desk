import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Composer } from "@/components/composer/composer";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { ClientWrapper, renderWithClient } from "./utils";

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-skill-1",
    name: "Skill Test Bot",
    role: "테스트 봇",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "default",
    harnessLabel: "claude",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

function renderMainComposer() {
  const onSend = vi.fn();
  const client: CodeDenClient = {
    ...createMockClient(),
    listProjectSlashCommands: vi.fn(async () => [
      {
        name: "btw",
        description: "Ask a quick side question without altering context",
        kind: "command" as const,
        argumentHint: "<question>",
      },
      {
        name: "compact",
        description: "Summarise the conversation to free context",
        kind: "command" as const,
      },
      {
        name: "react-best-practices",
        description: "React and Next.js performance optimization guidelines",
        kind: "skill" as const,
      },
      {
        name: "code-review",
        description: "Review changes against repo standards and spec",
        kind: "skill" as const,
        argumentHint: "[base-ref]",
      },
    ]),
  };
  renderWithClient(
    <Composer
      draftKey="skill-menu-test"
      source={{ kind: "project", projectId: "p-1", provider: "claude" }}
      placeholder="Message the agent"
      options={null}
      sending={false}
      onSend={onSend}
    />,
    client,
  );
  return {
    onSend,
    box: screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement,
  };
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("composer skill & command menu", () => {
  it("keeps the first word of an ordinary draft when Skills is opened twice", async () => {
    const { box, onSend } = renderMainComposer();
    fireEvent.change(box, { target: { value: "Fix build" } });
    fireEvent.change(box, { target: { value: "/ Fix build", selectionStart: 1, selectionEnd: 1 } });
    await screen.findByRole("listbox");
    fireEvent.keyDown(box, { key: "Escape" });
    fireEvent.change(box, { target: { value: "Fix build" } });
    fireEvent.change(box, { target: { value: "/ Fix build", selectionStart: 1, selectionEnd: 1 } });

    const list = await screen.findByRole("listbox");
    fireEvent.mouseDown(await within(list).findByText("/compact"));
    expect(box.value).toBe("/compact Fix build");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("executes /pause, /resume, /status, /skills locally without postBotRun, keeps /skill:<name> [args] runnable, and normalizes claude-code provider", async () => {
    const onRunBot = vi.fn();
    const onToggleBotState = vi.fn();
    const listProjectSlashCommands = vi.fn<CodeDenClient["listProjectSlashCommands"]>(
      async () => [],
    );

    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("skills endpoint offline"));

    const { rerender } = render(
      <BotWorkspace
        bots={[makeBot({ harnessLabel: "claude-code", status: "idle" })]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[
          {
            id: "proj-1",
            name: "agentflow-app",
            kind: "af_project",
            categoryLabel: "/repos/agentflow",
            updatedAt: "",
          },
        ]}
        focusBotTrigger={1}
        boardSnapshot={{
          kind: "snapshot",
          epoch: 1,
          seq: 1,
          asOf: 1_700_000_000_000,
          workingCount: 0,
          needsYouCount: 0,
          bots: [],
          rows: [],
          nextCursor: null,
        }}
        onDispatchTicket={() => {}}
        onToggleBotState={onToggleBotState}
        onRunBot={onRunBot}
        listProjectSlashCommands={listProjectSlashCommands}
      />,
      { wrapper: ClientWrapper },
    );

    expect(screen.queryByTestId("bot-run-project-select")).toBeNull();

    const input = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    const form = screen.getByTestId("bot-run-form");

    fireEvent.change(input, { target: { value: "/pause" } });
    fireEvent.submit(form);
    expect(onToggleBotState).toHaveBeenCalledWith("bot-skill-1", "paused");
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "/status" } });
    fireEvent.submit(form);
    expect(screen.getByTestId("bot-status-summary-panel")).toBeTruthy();
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "/skills" } });
    fireEvent.submit(form);
    const skillsPanel = screen.getByTestId("bot-skills-panel");
    expect(skillsPanel.textContent).toContain("/skill:status-brief");
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "/skill:status-brief check today" } });
    fireEvent.submit(form);
    expect(onRunBot).toHaveBeenCalledWith("bot-skill-1", "/skill:status-brief check today");

    rerender(
      <BotWorkspace
        bots={[makeBot({ harnessLabel: "claude-code", status: "paused" })]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onToggleBotState={onToggleBotState}
        onRunBot={onRunBot}
        listProjectSlashCommands={listProjectSlashCommands}
      />,
    );

    const pausedInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    const pausedSubmit = screen.getByTestId("bot-run-submit-btn") as HTMLButtonElement;
    expect(pausedInput.disabled).toBe(false);

    fireEvent.change(pausedInput, { target: { value: "regular prompt" } });
    expect(pausedSubmit.disabled).toBe(true);
    fireEvent.submit(screen.getByTestId("bot-run-form"));
    expect(onRunBot).toHaveBeenCalledTimes(1);

    fireEvent.change(pausedInput, { target: { value: "/resume" } });
    expect(pausedSubmit.disabled).toBe(false);
    fireEvent.submit(screen.getByTestId("bot-run-form"));
    expect(onToggleBotState).toHaveBeenCalledWith("bot-skill-1", "active");
    expect(onRunBot).toHaveBeenCalledTimes(1);
  });

  it("supports ArrowUp/ArrowDown wrap, Tab completion, IME isComposing & modifier guards, draft-preserving `/`, Escape -> `/` reopen, and active index clamping", async () => {
    const onSend = vi.fn();
    const { box } = renderMainComposer();
    fireEvent.change(box, { target: { value: "/" } });
    const mainListbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    const mainOptions = await within(mainListbox).findAllByRole("option");
    expect(mainOptions).toHaveLength(4);

    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.getAttribute("aria-activedescendant")).toBe(mainOptions[3]?.id);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(mainOptions[0]?.id);

    fireEvent.keyDown(box, { key: "Enter", isComposing: true });
    expect(getDraft(useComposerStore.getState(), "skill-menu-test").text).toBe("/");

    fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    expect(getDraft(useComposerStore.getState(), "skill-menu-test").text).toBe("/");

    fireEvent.keyDown(box, { key: "Tab" });
    expect(getDraft(useComposerStore.getState(), "skill-menu-test").text).toBe("/btw ");
    expect(onSend).not.toHaveBeenCalled();

    cleanup();

    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("network down"));
    const onRunBot = vi.fn();
    const { rerender } = render(
      <BotWorkspace
        bots={[
          makeBot({
            skills: [
              { skillId: "extra-1", name: "extra-1", description: "Extra 1" },
              { skillId: "extra-2", name: "extra-2", description: "Extra 2" },
            ],
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
      { wrapper: ClientWrapper },
    );

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: "이번 PR 정리해줘" } });
    fireEvent.change(promptInput, {
      target: { value: "/ 이번 PR 정리해줘", selectionStart: 1, selectionEnd: 1 },
    });
    expect(promptInput.value).toBe("/ 이번 PR 정리해줘");
    const prefixedMenu = await screen.findByRole("listbox", { name: "명령어 및 스킬" });
    expect(within(prefixedMenu).getByText("/status")).toBeTruthy();

    fireEvent.keyDown(promptInput, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    fireEvent.change(promptInput, { target: { value: "/" } });
    const reopenedMenu = await screen.findByRole("listbox", { name: "명령어 및 스킬" });

    const botOpts = within(reopenedMenu).getAllByRole("option");
    fireEvent.keyDown(promptInput, { key: "ArrowUp" });
    expect(promptInput.getAttribute("aria-activedescendant")).toBe(botOpts[botOpts.length - 1]?.id);

    rerender(
      <BotWorkspace
        bots={[makeBot({ botId: "bot-skill-1", skills: [] })]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
    );
    const shrunkOpts = within(
      await screen.findByRole("listbox", { name: "명령어 및 스킬" }),
    ).getAllByRole("option");
    expect(promptInput.getAttribute("aria-activedescendant")).toBe(
      shrunkOpts[shrunkOpts.length - 1]?.id,
    );

    fireEvent.keyDown(promptInput, { key: "Enter", keyCode: 229 });
    expect(promptInput.value).toBe("/");
    fireEvent.keyDown(promptInput, { key: "Enter", shiftKey: true });
    expect(promptInput.value).toBe("/");
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.keyDown(promptInput, { key: "ArrowDown" });
    expect(promptInput.getAttribute("aria-activedescendant")).toBe(shrunkOpts[0]?.id);
    fireEvent.keyDown(promptInput, { key: "Tab" });
    expect(promptInput.value).toBe("/status ");
  });
});
