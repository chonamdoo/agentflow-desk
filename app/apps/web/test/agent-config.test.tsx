import type { AgentConfigScope, LoadedHooks, Session } from "@codeden/contracts";
import { EditorView } from "@codemirror/view";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HooksList } from "@/components/agents/hooks-list";
import { McpServers } from "@/components/agents/mcp-servers";
import { MemoryEditor, SkillsView } from "@/components/agents/memory-editor";
import { PatchView } from "@/components/agents/patch-dialog";
import { LoadedConfig } from "@/components/workbench/loaded-config";
import { httpAgentConfigApi } from "@/lib/api/http-features";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { AgentsPage } from "@/routes/agents";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

describe("McpServers", () => {
  it("lists servers and removes one after a diff preview", async () => {
    const client = createMockClient();
    const diffMcp = vi.spyOn(client.agentConfig, "diffMcp");
    const removeMcp = vi.spyOn(client.agentConfig, "removeMcp");
    renderWithClient(<McpServers projectId="p-storefront" />, client);
    expect(await screen.findByText("playwright")).toBeTruthy();
    // CodeDen's own server is read-only.
    expect(screen.queryByRole("button", { name: "Remove codeden" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Remove linear" }));
    await waitFor(() =>
      expect(diffMcp).toHaveBeenCalledWith({ provider: "claude", scope: "user", name: "linear" }),
    );
    const confirm = (await screen.findByRole("button", {
      name: "Remove server",
    })) as HTMLButtonElement;
    await waitFor(() => expect(confirm.disabled).toBe(false));
    expect(screen.getByTestId("patch-view").textContent).toContain("-");
    fireEvent.click(confirm);
    await waitFor(() => expect(removeMcp).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByText("linear")).toBeNull());
  });
});

describe("the note on saved MCP servers", () => {
  afterEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

  it.each([
    [
      "en",
      "p-storefront",
      /doesn't connect them to chats or bots automatically/,
      /Marketplace are managed separately/,
    ],
    [
      "ko",
      "p-storefront",
      /대화와 봇에는 자동으로 연결되지 않아요/,
      /마켓플레이스에서 설치한 서버는 따로 관리해요/,
    ],
    ["en", null, /doesn't connect them/, /Marketplace/],
  ] as const)(
    "says in %s (%s) that they aren't connected",
    async (lang, projectId, saved, market) => {
      useLocaleStore.getState().setLanguage(lang);
      renderWithClient(<McpServers projectId={projectId} />);
      const note = (await screen.findByTestId("mcp-saved-only")).textContent;
      expect(note).toMatch(saved);
      expect(note).toMatch(market);
    },
  );

  it.each([
    ["en", "Servers you add show up here."],
    ["ko", "추가한 서버가 여기에 보여요."],
  ] as const)("promises nothing more in %s when the list is empty", async (lang, text) => {
    useLocaleStore.getState().setLanguage(lang);
    const client = createMockClient();
    vi.spyOn(client.agentConfig, "listMcp").mockResolvedValue({ servers: [] });
    renderWithClient(<McpServers projectId="p-storefront" />, client);
    expect(await screen.findByText(text)).toBeTruthy();
    expect(screen.getByTestId("mcp-saved-only")).toBeTruthy();
    expect(document.body.textContent).not.toContain("give your agents extra tools");
  });

  it("belongs to the saved list, not to the Marketplace", async () => {
    renderWithClient(<AgentsPage tab="mcp" projectId="p-storefront" />);
    fireEvent.click(await screen.findByTestId("agents-mcp-subtab-manual"));
    expect(await screen.findByTestId("mcp-saved-only")).toBeTruthy();
    fireEvent.click(screen.getByTestId("agents-mcp-subtab-marketplace"));
    expect(screen.queryByTestId("mcp-saved-only")).toBeNull();
  });
});

describe("HooksList", () => {
  it("lists hooks read-only by settings file without write actions", async () => {
    const client = createMockClient();
    renderWithClient(<HooksList projectId="p-storefront" />, client);
    expect(await screen.findByText("~/.claude/hooks/block-rm-rf.sh")).toBeTruthy();
    expect(screen.getByText("pnpm biome format --write")).toBeTruthy();
    expect(screen.getByText("Local (private)")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Add hook/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Disable / })).toBeNull();
    expect(screen.queryByRole("button", { name: /Delete / })).toBeNull();
  });

  it("shows a file's disableAllHooks notice even when no hooks are listed", async () => {
    const client = createMockClient();
    vi.spyOn(client.agentConfig, "listHooks").mockResolvedValue({
      sources: [
        {
          provider: "claude",
          scope: "user",
          projectId: null,
          file: "C:\\Users\\you\\.claude\\settings.json",
          exists: true,
          disableAllHooks: true,
        },
      ],
      hooks: [],
    });
    renderWithClient(<HooksList projectId={null} />, client);
    expect(await screen.findByText("No hooks configured")).toBeTruthy();
    expect(screen.getByText(/This file sets disableAllHooks/)).toBeTruthy();
    expect(screen.getByText("C:\\Users\\you\\.claude\\settings.json")).toBeTruthy();
  });
});

describe("SkillsView", () => {
  it("displays read-only skill visibility chips without switch controls", async () => {
    const client = createMockClient();
    renderWithClient(<SkillsView projectId="p-storefront" />, client, {
      withRouter: true,
    });
    await screen.findByText("playwright-e2e");
    expect(await screen.findByText("name-only")).toBeTruthy();
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it("renders AGY skills without a skill switch and offers AGY when creating a skill", async () => {
    const client = createMockClient();
    const baseFiles = await client.agentConfig.list({ projectId: "p-storefront" });
    vi.spyOn(client.agentConfig, "list").mockResolvedValue({
      ...baseFiles,
      files: [
        ...baseFiles.files,
        {
          root: "home",
          path: ".gemini/antigravity-cli/skills/plan/SKILL.md",
          provider: "agy",
          kind: "skill",
          scope: "user",
          name: "plan",
          description: "Plan tasks",
          absolutePath: "C:\\Users\\you\\.gemini\\antigravity-cli\\skills\\plan\\SKILL.md",
          exists: true,
          sizeBytes: 120,
          modifiedAt: null,
        },
      ],
    });
    renderWithClient(<SkillsView projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByText("Antigravity")).toBeTruthy();
    expect(screen.getByText("plan")).toBeTruthy();
    await screen.findByText("name-only");
    expect(screen.queryByRole("switch", { name: /plan:/ })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /New skill/ }));
    expect(await screen.findByRole("button", { name: "Antigravity" })).toBeTruthy();
  });
});

describe("ConfigFilesView on a phone", () => {
  afterEach(() => vi.restoreAllMocks());

  it("opens a file in the list's place and keeps its draft across Back", async () => {
    vi.spyOn(window, "matchMedia").mockImplementation(
      (query: string) =>
        ({
          matches: query === "(max-width: 767.98px)",
          media: query,
          onchange: null,
          addListener: () => {},
          removeListener: () => {},
          addEventListener: () => {},
          removeEventListener: () => {},
          dispatchEvent: () => false,
        }) as MediaQueryList,
    );
    renderWithClient(<MemoryEditor projectId="p-storefront" />, createMockClient());
    const rowName = /^\.claude\/rules\/testing\.md/;
    // The list comes first: no file is open.
    const row = await screen.findByRole("button", { name: rowName });
    expect(screen.queryByRole("button", { name: "Back to files" })).toBeNull();
    fireEvent.click(row);
    const back = await screen.findByRole("button", { name: "Back to files" });
    expect(screen.queryByRole("button", { name: rowName })).toBeNull();

    // Edit the open file, go back to the list and open it again: the draft is still there.
    const editor = screen.getByTestId("config-file-editor");
    await waitFor(() => expect(editor.querySelector(".cm-editor")).toBeTruthy());
    const view = EditorView.findFromDOM(editor.querySelector(".cm-editor") as HTMLElement);
    view?.dispatch({ changes: { from: 0, insert: "- Run the tests first.\n" } });
    const save = screen.getByRole("button", { name: "Review & save" }) as HTMLButtonElement;
    await waitFor(() => expect(save.disabled).toBe(false));
    fireEvent.click(back);
    expect(screen.queryByRole("button", { name: "Review & save" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: rowName }));
    expect(
      (screen.getByRole("button", { name: "Review & save" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });
});

describe("LoadedConfig", () => {
  const session = (
    id: string,
    projectId: string | null,
    provider = "claude",
    mcpServers?: Session["mcpServers"],
  ) =>
    makeSession({
      id,
      projectId,
      role: "agent",
      status: "idle",
      provider,
      purpose: "Test",
      workKey: `test:${id}`,
      ...(mcpServers !== undefined ? { mcpServers } : {}),
    });

  it("shows each MCP server's live state where the provider reports it", async () => {
    const live: Session["mcpServers"] = [
      { name: "codeden", state: "connected" },
      { name: "linear", state: "needs_sign_in" },
      { name: "playwright", state: "failed", error: "spawn npx ENOENT" },
      { name: "plugin:sentry:sentry", state: "starting" },
      // Left out of the thread's notice, still listed here.
      { name: "claude.ai Gmail", state: "needs_sign_in", origin: "account" },
    ];
    renderWithClient(
      <LoadedConfig session={session("s1", "p-storefront", "claude", live)} />,
      createMockClient(),
      { withRouter: true },
    );
    const list = within(await screen.findByTestId("loaded-mcp"));
    await list.findByText("plugin:sentry:sentry");
    // The row's line: name, scope and live state.
    const state = (name: string) => list.getByText(name).parentElement?.textContent ?? "";
    expect(state("codeden")).toContain("connected");
    expect(state("linear")).toContain("needs sign-in");
    expect(state("playwright")).toContain("failed");
    // The error is the row's tooltip; a server config didn't list is still shown.
    expect(list.getByText("playwright").closest("[title]")?.getAttribute("title")).toContain(
      "spawn npx ENOENT",
    );
    expect(state("plugin:sentry:sentry")).toContain("starting");
    expect(state("claude.ai Gmail")).toContain("needs sign-in");
  });

  it("keeps config-only MCP rows for providers without live state", async () => {
    const live: Session["mcpServers"] = [{ name: "linear", state: "failed" }];
    renderWithClient(
      <LoadedConfig session={session("s2", null, "opencode", live)} />,
      createMockClient(),
      { withRouter: true },
    );
    const list = within(await screen.findByTestId("loaded-mcp"));
    await list.findByText("linear");
    expect(list.queryAllByTestId("mcp-state")).toHaveLength(0);
  });

  it("marks skills that are switched off for the session", async () => {
    const client = createMockClient();
    const base = await client.agentConfig.loaded("s1");
    const [first, ...rest] = base.skills;
    if (!first) throw new Error("the mock world has skills");
    vi.spyOn(client.agentConfig, "loaded").mockResolvedValue({
      ...base,
      skills: [{ ...first, enabled: false, visibility: undefined }, ...rest],
    });
    renderWithClient(<LoadedConfig session={session("s1", "p-storefront")} />, client, {
      withRouter: true,
    });
    const skills = within(await screen.findByTestId("loaded-skills"));
    expect(await skills.findByText(`${first.scope} · off`)).toBeTruthy();
    const link = skills.getByRole("link", { name: "View skills" }) as HTMLAnchorElement;
    expect(link.getAttribute("href")).toContain("tab=skills");
  });

  it("shows memory, skills, subagents and MCP servers for a session", async () => {
    renderWithClient(<LoadedConfig session={session("s1", "p-storefront")} />, createMockClient(), {
      withRouter: true,
    });
    expect(await screen.findByText("frontend-design")).toBeTruthy();
    expect(screen.getByText("code-reviewer")).toBeTruthy();
    expect(screen.getByText("CLAUDE.md")).toBeTruthy();
    expect(screen.getAllByText("built in").length).toBeGreaterThan(0);
    // Hooks that apply: event and matcher, what runs, and a link to the Hooks tab.
    const hooks = within(screen.getByTestId("loaded-hooks"));
    expect(hooks.getByText("PreToolUse · Bash")).toBeTruthy();
    expect(hooks.getByText("~/.claude/hooks/block-rm-rf.sh")).toBeTruthy();
    expect(hooks.getByText("prompt: Did the agent run the tests?")).toBeTruthy();
    // A group without a matcher matches everything.
    expect(hooks.getByText("Notification · all")).toBeTruthy();
    expect(hooks.getByText("Stop · all")).toBeTruthy();
    const edit = hooks.getByRole("link", { name: "View hooks" }) as HTMLAnchorElement;
    expect(edit.getAttribute("href")).toContain("tab=hooks");
    expect(edit.getAttribute("href")).toContain("project=p-storefront");
  });

  describe("disableAllHooks and matchers", () => {
    const user = "C:\\Users\\you\\.claude\\settings.json";
    const project = "C:\\Code\\storefront\\.claude\\settings.json";
    const local = "C:\\Code\\storefront\\.claude\\settings.local.json";
    const source = (scope: AgentConfigScope, file: string, disableAllHooks: boolean) => ({
      provider: "claude" as const,
      scope,
      projectId: scope === "user" ? null : "p-storefront",
      file,
      exists: true,
      disableAllHooks,
    });
    const hook = (file: string, event: string, matcher: string | null, command: string) => ({
      ...source("local", file, false),
      event,
      matcher,
      handler: { type: "command", command },
      enabled: true,
      groupIndex: 0,
      handlerIndex: 0,
    });
    /** Render What's loaded with these hooks; returns the hooks list and its notices. */
    async function renderHooks(hooks: LoadedHooks) {
      const client = createMockClient();
      const base = await client.agentConfig.loaded("s1");
      vi.spyOn(client.agentConfig, "loaded").mockResolvedValue({ ...base, hooks });
      renderWithClient(<LoadedConfig session={session("s1", null)} />, client, {
        withRouter: true,
      });
      const list = within(await screen.findByTestId("loaded-hooks"));
      const notices = list.queryAllByText(/disableAllHooks/).map((n) => n.textContent);
      return { list, notices };
    }

    it("shows a missing or empty matcher as all", async () => {
      const { list } = await renderHooks({
        sources: [source("local", local, false)],
        hooks: [
          hook(local, "PreToolUse", "", "./guard.sh"),
          hook(local, "PostToolUse", null, "./format.sh"),
          hook(local, "PostToolUse", "Edit|Write", "./lint.sh"),
        ],
        disabledBy: null,
      });
      expect(list.getByText("PreToolUse · all")).toBeTruthy();
      expect(list.getByText("PostToolUse · all")).toBeTruthy();
      expect(list.getByText("PostToolUse · Edit|Write")).toBeTruthy();
    });

    it("names the file that turns hooks off and flags every other file that sets it", async () => {
      const { notices } = await renderHooks({
        sources: [
          source("user", user, true),
          source("project", project, false),
          source("local", local, true),
        ],
        hooks: [hook(local, "PreToolUse", "Bash", "./guard.sh")],
        disabledBy: local,
      });
      expect(notices).toEqual([
        `Hooks are off for this session: ${local} sets disableAllHooks.`,
        `${user} also sets disableAllHooks.`,
      ]);
    });

    it("says when a higher-precedence false overrides a file's true", async () => {
      const { list, notices } = await renderHooks({
        sources: [source("user", user, true), source("project", project, false)],
        hooks: [hook(project, "Stop", null, "notify")],
        disabledBy: null,
      });
      expect(notices).toEqual([
        `${user} sets disableAllHooks, but a file with higher precedence sets it to false, so hooks run.`,
      ]);
      expect(list.queryByText(/Hooks are off/)).toBeNull();
    });
  });

  it("hides hooks for providers without them", async () => {
    const client = createMockClient();
    const base = await client.agentConfig.loaded("s1");
    const loaded = vi.spyOn(client.agentConfig, "loaded");
    loaded.mockResolvedValueOnce({ ...base, provider: "codex", hooks: null });
    renderWithClient(<LoadedConfig session={session("s2", null, "codex")} />, client, {
      withRouter: true,
    });
    expect(await screen.findByText("frontend-design")).toBeTruthy();
    expect(screen.queryByTestId("loaded-hooks")).toBeNull();
  });
});

describe("AgentsPage", () => {
  it("renders native-file SSOT banner in page header and all five tabs", async () => {
    renderWithClient(<AgentsPage tab="skills" projectId="p-storefront" />, createMockClient(), {
      withRouter: true,
    });
    expect(await screen.findByText("Provider dev settings")).toBeTruthy();
    expect(
      screen.getByText("Native files are the source of truth — edits show up in the CLI too"),
    ).toBeTruthy();
    const strip = within(screen.getByTestId("agents-tab-strip"));
    expect(strip.getByRole("button", { name: "Memory" })).toBeTruthy();
    expect(strip.getByRole("button", { name: "Skills" }).getAttribute("aria-current")).toBe("page");
    expect(strip.getByRole("button", { name: "Subagents" })).toBeTruthy();
    expect(strip.getByRole("button", { name: "MCP servers" })).toBeTruthy();
    expect(strip.getByRole("button", { name: "Hooks" })).toBeTruthy();
  });
});

describe("PatchView", () => {
  it("renders every patch line", () => {
    renderWithClient(<PatchView patch={"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n"} />);
    expect(screen.getByText("-old")).toBeTruthy();
    expect(screen.getByText("+new")).toBeTruthy();
  });
});

describe("httpAgentConfigApi server contract parity", () => {
  it("parses server hooks, skills with overrides, newly created skills, and session loaded payloads", async () => {
    const routes: Record<string, unknown> = {
      "/agent-config/hooks?projectId=p1": {
        sources: [
          {
            provider: "claude",
            scope: "user",
            projectId: null,
            file: "/home/u/.claude/settings.json",
            exists: true,
            disableAllHooks: false,
          },
          {
            provider: "claude",
            scope: "project",
            projectId: "p1",
            file: "/repo/.claude/settings.json",
            exists: false,
            disableAllHooks: false,
          },
          {
            provider: "claude",
            scope: "local",
            projectId: "p1",
            file: "/repo/.claude/settings.local.json",
            exists: true,
            disableAllHooks: true,
          },
        ],
        hooks: [
          {
            provider: "claude",
            scope: "user",
            projectId: null,
            file: "/home/u/.claude/settings.json",
            event: "PreToolUse",
            matcher: "Bash",
            handler: { type: "command", command: "echo guard" },
            enabled: true,
            groupIndex: 0,
            handlerIndex: 0,
          },
        ],
        disabledBy: "/repo/.claude/settings.local.json",
      },
      "/agent-config/skills?projectId=p1": {
        skills: [
          {
            provider: "claude",
            scope: "project",
            name: "lint-guard",
            description: "Run lint",
            file: {
              root: "project",
              projectId: "p1",
              path: ".claude/skills/lint-guard/SKILL.md",
              provider: "claude",
              kind: "skill",
              scope: "project",
              name: "lint-guard",
              absolutePath: "/repo/.claude/skills/lint-guard/SKILL.md",
              exists: true,
              sizeBytes: 64,
              modifiedAt: null,
            },
            enabled: false,
            setIn: "/repo/.claude/settings.local.json",
          },
        ],
      },
      "/sessions/s1/agent-config/loaded": {
        sessionId: "s1",
        provider: "claude",
        cwd: "/repo",
        memory: [
          {
            root: "agentflow",
            path: "INSTRUCTIONS.md",
            provider: "all",
            kind: "instructions",
            scope: "project",
            name: "INSTRUCTIONS.md",
            absolutePath: "/repo/.agent-flow/INSTRUCTIONS.md",
            exists: true,
            sizeBytes: 32,
            modifiedAt: null,
          },
        ],
        skills: [
          {
            provider: "claude",
            scope: "project",
            name: "lint-guard",
            file: {
              root: "project",
              projectId: "p1",
              path: ".claude/skills/lint-guard/SKILL.md",
              provider: "claude",
              kind: "skill",
              scope: "project",
              name: "lint-guard",
              absolutePath: "/repo/.claude/skills/lint-guard/SKILL.md",
              exists: true,
              sizeBytes: 64,
              modifiedAt: null,
            },
            enabled: true,
            visibility: "name-only",
            setIn: "/repo/.claude/settings.json",
          },
        ],
        subagents: [],
        mcpServers: [
          {
            provider: "claude",
            scope: "project",
            name: "local-tools",
            spec: { type: "stdio", command: "node", args: ["server.js"] },
            file: "/repo/.mcp.json",
            projectId: "p1",
          },
        ],
        hooks: {
          sources: [
            {
              provider: "claude",
              scope: "local",
              projectId: "p1",
              file: "/repo/.claude/settings.local.json",
              exists: true,
              disableAllHooks: true,
            },
          ],
          hooks: [
            {
              provider: "claude",
              scope: "user",
              projectId: null,
              file: "/home/u/.claude/settings.json",
              event: "PreToolUse",
              matcher: "Bash",
              handler: { type: "command", command: "echo guard" },
              enabled: true,
              groupIndex: 0,
              handlerIndex: 0,
            },
          ],
          disabledBy: "/repo/.claude/settings.local.json",
        },
      },
    };
    const fakeFetcher = {
      get: async <T,>(path: string, parse?: (v: unknown) => T) => {
        const val = routes[path];
        return parse ? parse(val) : (val as T);
      },
      post: async <T,>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse({}) : {}) as T,
      call: async <T,>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse({}) : {}) as T,
      raw: async () => new Response(),
    };
    const api = httpAgentConfigApi(fakeFetcher as never);
    const hooksRes = await api.listHooks("p1");
    expect(hooksRes.sources).toHaveLength(3);
    expect(hooksRes.hooks).toHaveLength(1);
    const skillsRes = await api.listSkills("p1");
    expect(skillsRes.skills[0]?.enabled).toBe(false);
    const loadedRes = await api.loaded("s1");
    expect(loadedRes.cwd).toBe("/repo");
    expect(loadedRes.hooks?.disabledBy).toBe("/repo/.claude/settings.local.json");
    expect(loadedRes.skills[0]?.visibility).toBe("name-only");

    const client = createMockClient();
    vi.spyOn(client.agentConfig, "listHooks").mockResolvedValue(hooksRes);
    vi.spyOn(client.agentConfig, "list").mockResolvedValue({
      files: skillsRes.skills.map((s) => s.file),
      autoMemoryDir: null,
    });
    vi.spyOn(client.agentConfig, "listSkills").mockResolvedValue(skillsRes);
    vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(loadedRes);

    renderWithClient(<HooksList projectId="p1" />, client);
    expect(await screen.findByText(/This file sets disableAllHooks/)).toBeTruthy();
    expect(screen.getByText("echo guard")).toBeTruthy();

    renderWithClient(<SkillsView projectId="p1" />, client, { withRouter: true });
    expect(await screen.findByText("off")).toBeTruthy();

    renderWithClient(
      <LoadedConfig
        session={makeSession({
          id: "s1",
          projectId: "p1",
          role: "agent",
          status: "idle",
          provider: "claude",
          purpose: "Test",
          workKey: "test:s1",
        })}
      />,
      client,
      { withRouter: true },
    );
    const loadedHooks = within(await screen.findByTestId("loaded-hooks"));
    expect(loadedHooks.getByText("PreToolUse · Bash")).toBeTruthy();
    expect(loadedHooks.getByRole("link", { name: "View hooks" }).getAttribute("href")).toContain(
      "tab=hooks",
    );
  });
});
