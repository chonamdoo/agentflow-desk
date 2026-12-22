import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Composer } from "@/components/composer/composer";
import { orderSuggestions, SuggestionMenu } from "@/components/composer/suggestion-menu";
import { detectTrigger, rankCommands } from "@/components/composer/trigger";
import { botSuggestions } from "@/components/composer/use-suggestions";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

function ClientWrapper({ children }: { children: ReactNode }) {
  const [client] = useState(() => createMockClient());
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      }),
  );
  return (
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    </ClientProvider>
  );
}

const clientWrapper = ClientWrapper;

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
  it("excludes a slug shadowed by another active name regardless of spacing, case and order", () => {
    const first = { botId: "a", slug: "qa-review", displayName: "품질", state: "active" };
    const other = { botId: "b", slug: "beta", displayName: "QA- REVIEW", state: "active" };
    for (const rows of [
      [first, other],
      [other, first],
    ]) {
      expect(botSuggestions(rows, "품질")).toEqual([]);
      expect(botSuggestions(rows, "").map((b) => b.insert)).toEqual(["@beta"]);
    }
    expect(
      botSuggestions([first, { ...other, state: "estopped" }], "품질").map((b) => b.insert),
    ).toEqual(["@qa-review"]);
  });
  it("matches Korean filenames at the caret without opening for email addresses", () => {
    expect(detectTrigger("참고 @자료/계획", 9)).toEqual({
      kind: "mention",
      start: 3,
      query: "자료/계획",
    });
    expect(detectTrigger("mail@자료", 7)).toBeNull();
  });
  it("replaces the existing command without duplicating its name or changing arguments", async () => {
    const { box, onSend } = renderMainComposer();
    fireEvent.change(box, {
      target: { value: "/compact Fix build", selectionStart: 8, selectionEnd: 8 },
    });
    const list = await screen.findByRole("listbox");
    fireEvent.mouseDown(await within(list).findByText("/compact"));
    expect(box.value).toBe("/compact Fix build");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("reopens a dismissed command menu when / is typed again", async () => {
    const { box, onSend } = renderMainComposer();
    fireEvent.change(box, { target: { value: "/" } });
    await screen.findByText("/compact");
    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    fireEvent.change(box, { target: { value: "" } });
    fireEvent.change(box, { target: { value: "/" } });

    expect(await screen.findByRole("listbox")).toBeTruthy();
    expect(box.value).toBe("/");
    expect(onSend).not.toHaveBeenCalled();
  });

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

  it("dismisses and reopens an empty Skills menu without sending", async () => {
    const { box, onSend } = renderMainComposer();
    fireEvent.change(box, { target: { value: "/unavailable" } });
    await screen.findByRole("listbox");
    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    fireEvent.change(box, { target: { value: "" } });
    fireEvent.change(box, { target: { value: "/unavailable" } });

    expect(await screen.findByRole("listbox")).toBeTruthy();
    expect(box.value).toBe("/unavailable");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("detects /skill: triggers and ranks skill: prefixed queries", () => {
    expect(detectTrigger("/skill:", 7)).toEqual({
      kind: "command",
      query: "skill:",
      start: 0,
    });
    expect(detectTrigger("/skill:react", 12)).toEqual({
      kind: "command",
      query: "skill:react",
      start: 0,
    });
    const ranked = rankCommands(
      [
        { name: "compact", kind: "command" },
        { name: "react-best-practices", kind: "skill" },
        { name: "status-brief", kind: "skill" },
      ],
      "skill:react",
    );
    expect(ranked.map((item) => item.name)).toEqual(["react-best-practices"]);
  });

  it("renders grouped Commands and Skills sections with argumentHint, two-line rows, and /skill:<name>", async () => {
    const { box, onSend } = renderMainComposer();
    fireEvent.change(box, { target: { value: "/" } });

    const listbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    expect(await within(listbox).findByText("Commands")).toBeTruthy();
    expect(within(listbox).getByText("Skills")).toBeTruthy();

    expect(within(listbox).getByText("/btw")).toBeTruthy();
    expect(within(listbox).getByText("<question>")).toBeTruthy();
    expect(
      within(listbox).getByText("Ask a quick side question without altering context"),
    ).toBeTruthy();

    expect(within(listbox).getByText("/skill:react-best-practices")).toBeTruthy();
    expect(within(listbox).getByText("arguments")).toBeTruthy();
    expect(within(listbox).getByText("/skill:code-review")).toBeTruthy();
    expect(within(listbox).getByText("[base-ref]")).toBeTruthy();

    const options = within(listbox).getAllByRole("option");
    expect(options.map((opt, idx) => `${idx}:${opt.getAttribute("data-index")}`)).toEqual([
      "0:0",
      "1:1",
      "2:2",
      "3:3",
    ]);
    expect(options[0]?.textContent).toContain("/btw");
    expect(options[2]?.textContent).toContain("/skill:react-best-practices");

    fireEvent.change(box, { target: { value: "/skill:react" } });
    await waitFor(() => {
      const filtered = within(listbox).getAllByRole("option");
      expect(filtered).toHaveLength(1);
    });
    expect(within(listbox).queryByText("Commands")).toBeNull();
    expect(within(listbox).getByText("Skills")).toBeTruthy();
    expect(within(listbox).getByText("/skill:react-best-practices")).toBeTruthy();

    fireEvent.keyDown(box, { key: "Enter" });
    expect(getDraft(useComposerStore.getState(), "skill-menu-test").text).toBe(
      "/skill:react-best-practices ",
    );
    expect(onSend).not.toHaveBeenCalled();
  });

  it("wires BotWorkspace `/` trigger with commands, bot skills, catalog skills, and safe insertion without project selector friction", async () => {
    const onRunBot = vi.fn();

    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          skills: [
            {
              skillId: "custom-triage",
              name: "custom-triage",
              description: "Custom bot triage skill",
            },
            {
              skillId: "deploy-check",
              name: "deploy-check",
              description: "Verify build and release readiness for this repo",
              argumentHint: "[env]",
            },
          ],
        }),
        {
          status: 200,
          headers: { "content-type": "application/json" },
        },
      ),
    );

    renderWithClient(
      <BotWorkspace
        bots={[
          makeBot({
            skills: [
              {
                skillId: "custom-triage",
                name: "custom-triage",
                description: "Custom bot triage skill",
              },
            ],
          }),
        ]}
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
        onRunBot={onRunBot}
      />,
      createMockClient(),
    );

    expect(screen.queryByTestId("bot-run-project-select")).toBeNull();

    expect(screen.queryByTestId("bot-run-slash-trigger-btn")).toBeNull();
    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: "/", selectionStart: 1, selectionEnd: 1 } });
    expect(promptInput.value).toBe("/");

    const listbox = await screen.findByRole("listbox", { name: "명령어 및 스킬" });
    expect(within(listbox).getByRole("group", { name: "명령어" })).toBeTruthy();
    expect(within(listbox).getByRole("group", { name: "스킬" })).toBeTruthy();
    expect(within(listbox).getByText("명령어")).toBeTruthy();
    expect(within(listbox).getByText("스킬")).toBeTruthy();
    expect(within(listbox).getByText("/status")).toBeTruthy();
    expect(within(listbox).queryByText("/dry-run")).toBeNull();
    expect(within(listbox).getByText("/pause")).toBeTruthy();
    expect(within(listbox).getByText("/resume")).toBeTruthy();
    expect(within(listbox).getByText("/skills")).toBeTruthy();
    expect(within(listbox).getByText("/skill:custom-triage")).toBeTruthy();
    expect(within(listbox).getByText("/skill:status-brief")).toBeTruthy();
    expect(within(listbox).getByText("/skill:pr-review-checklist")).toBeTruthy();
    expect(await within(listbox).findByText("/skill:deploy-check")).toBeTruthy();

    fireEvent.change(promptInput, { target: { value: "/skill:deploy" } });
    await waitFor(() => {
      expect(within(listbox).getAllByRole("option")).toHaveLength(1);
    });

    fireEvent.keyDown(promptInput, { key: "Enter" });
    expect(promptInput.value).toBe("/skill:deploy-check ");
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.change(promptInput, { target: { value: "/" } });
    const reopened = await screen.findByRole("listbox", { name: "명령어 및 스킬" });
    const statusBriefOpt = within(reopened).getByText("/skill:status-brief");
    fireEvent.mouseDown(statusBriefOpt);
    expect(promptInput.value).toBe("/skill:status-brief ");
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.change(promptInput, { target: { value: "/" } });
    expect(await screen.findByRole("listbox", { name: "명령어 및 스킬" })).toBeTruthy();
    fireEvent.keyDown(promptInput, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("keeps file-first and interleaved mentions in keyboard order", () => {
    const file = { id: "a", label: "a.md", icon: "file" as const, insert: "@a.md" };
    const bot = { id: "qa", label: "QA", icon: "bot" as const, insert: "@qa" };
    const dir = { id: "src", label: "src", icon: "dir" as const, insert: "@src" };
    const pick = vi.fn();
    const menu = (active: number) => (
      <SuggestionMenu
        id="mixed-mentions"
        title="Bots and files"
        items={[file, bot, dir]}
        active={active}
        onHover={vi.fn()}
        onPick={pick}
      />
    );
    const view = render(menu(0));
    const rows = screen.getAllByRole("option");
    expect(rows.map((row) => row.getAttribute("data-index"))).toEqual(["0", "1", "2"]);
    expect(rows[0]?.getAttribute("aria-selected")).toBe("true");
    view.rerender(menu(1));
    const selected = screen.getByRole("option", { selected: true });
    expect(selected).toBe(screen.getAllByRole("option")[1]);
    fireEvent.mouseDown(selected);
    expect(pick).toHaveBeenCalledWith(bot);
  });

  it("labels bot and file categories without changing the selected option or insertion", () => {
    const bot = { id: "qa", label: "QA", icon: "bot" as const, insert: "@review" };
    const file = { id: "qa", label: "qa", icon: "file" as const, insert: "@qa" };
    const pick = vi.fn();
    const menu = (mixed: boolean) => (
      <SuggestionMenu
        id="mentions"
        title={mixed ? "Bots and files" : "Bots"}
        items={mixed ? [bot, file] : [bot]}
        active={mixed ? 1 : 0}
        onHover={vi.fn()}
        onPick={pick}
      />
    );
    const { rerender } = render(menu(true));
    const bots = screen.getByRole("group", { name: "Bots" });
    const files = screen.getByRole("group", { name: "Files" });
    expect(within(bots).getByText("Bots")).toBeTruthy();
    expect(within(files).getByText("Files")).toBeTruthy();
    const first = within(bots).getByRole("option");
    const second = within(files).getByRole("option");
    expect(first.id).not.toEqual(second.id);
    expect(second.getAttribute("aria-selected")).toBe("true");
    expect(second.getAttribute("data-index")).toBe("1");
    fireEvent.mouseDown(first);
    expect(pick).toHaveBeenCalledWith(bot);
    rerender(menu(false));
    expect(screen.getAllByText("Bots")).toHaveLength(1);
    expect(screen.queryByRole("group", { name: "Files" })).toBeNull();
  });

  it("orders mixed SuggestionMenu items canonically with role=group and matching data-index", () => {
    const ordered = orderSuggestions([
      {
        id: "s1",
        label: "/skill:alpha",
        group: "skill",
        icon: "skill",
        insert: "/skill:alpha",
      },
      {
        id: "c1",
        label: "/status",
        group: "command",
        icon: "command",
        insert: "/status",
      },
    ]);
    expect(ordered.map((item) => item.id)).toEqual(["c1", "s1"]);

    render(
      <SuggestionMenu
        id="mixed-menu"
        title="Commands & skills"
        items={[
          {
            id: "s1",
            label: "/skill:alpha",
            group: "skill",
            icon: "skill",
            insert: "/skill:alpha",
          },
          {
            id: "c1",
            label: "/status",
            group: "command",
            icon: "command",
            insert: "/status",
          },
        ]}
        active={0}
        onHover={() => {}}
        onPick={() => {}}
      />,
    );

    const listbox = screen.getByRole("listbox", { name: "Commands & skills" });
    expect(within(listbox).getByRole("group", { name: "Commands" })).toBeTruthy();
    expect(within(listbox).getByRole("group", { name: "Skills" })).toBeTruthy();
    const options = within(listbox).getAllByRole("option");
    expect(options.map((o) => `${o.getAttribute("data-index")}:${o.textContent}`)).toEqual([
      "0:/status",
      "1:/skill:alpha",
    ]);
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
      { wrapper: clientWrapper },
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
      { wrapper: clientWrapper },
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
