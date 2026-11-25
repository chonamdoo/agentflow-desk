import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Composer } from "@/components/composer/composer";
import { detectTrigger, rankCommands } from "@/components/composer/trigger";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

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

  it("renders grouped 명령어 and 스킬 sections with argumentHint, two-line rows, and /skill:<name>", async () => {
    const { box, onSend } = renderMainComposer();
    fireEvent.change(box, { target: { value: "/" } });

    const listbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    expect(await within(listbox).findByText("명령어")).toBeTruthy();
    expect(within(listbox).getByText("스킬")).toBeTruthy();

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
    expect(within(listbox).queryByText("명령어")).toBeNull();
    expect(within(listbox).getByText("스킬")).toBeTruthy();
    expect(within(listbox).getByText("/skill:react-best-practices")).toBeTruthy();

    fireEvent.keyDown(box, { key: "Enter" });
    expect(getDraft(useComposerStore.getState(), "skill-menu-test").text).toBe(
      "/react-best-practices ",
    );
    expect(onSend).not.toHaveBeenCalled();
  });

  it("wires BotWorkspace `/` and `/ 스킬` trigger with commands, bot skills, project skills, and safe insertion", async () => {
    const onRunBot = vi.fn();
    const listProjectSlashCommands = vi.fn<CodeDenClient["listProjectSlashCommands"]>(async () => [
      {
        name: "deploy-check",
        description: "Verify build and release readiness for this repo",
        kind: "skill",
        argumentHint: "[env]",
      },
      {
        name: "ignored-cmd",
        description: "Session command not merged as skill",
        kind: "command",
      },
    ]);

    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify({ skills: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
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
        listProjectSlashCommands={listProjectSlashCommands}
      />,
      createMockClient(),
    );

    const projectSelect = screen.getByTestId("bot-run-project-select") as HTMLSelectElement;
    fireEvent.change(projectSelect, { target: { value: "proj-1" } });
    await waitFor(() => {
      expect(listProjectSlashCommands).toHaveBeenCalledWith("proj-1", "claude");
    });

    const triggerBtn = screen.getByTestId("bot-run-slash-trigger-btn");
    fireEvent.click(triggerBtn);

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    expect(promptInput.value).toBe("/");

    const listbox = await screen.findByRole("listbox", { name: "명령어 및 스킬" });
    expect(within(listbox).getByText("명령어")).toBeTruthy();
    expect(within(listbox).getByText("스킬")).toBeTruthy();
    expect(within(listbox).getByText("/status")).toBeTruthy();
    expect(within(listbox).getByText("/dry-run")).toBeTruthy();
    expect(within(listbox).getByText("/pause")).toBeTruthy();
    expect(within(listbox).getByText("/resume")).toBeTruthy();
    expect(within(listbox).getByText("/skills")).toBeTruthy();
    expect(within(listbox).getByText("/skill:custom-triage")).toBeTruthy();
    expect(within(listbox).getByText("/skill:status-brief")).toBeTruthy();
    expect(within(listbox).getByText("/skill:pr-review-checklist")).toBeTruthy();
    expect(within(listbox).getByText("/skill:deploy-check")).toBeTruthy();
    expect(within(listbox).queryByText("/ignored-cmd")).toBeNull();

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
});
