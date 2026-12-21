import type { AgentConfigFile, LoadedAgentConfig, LoadedHooks, Session } from "@codeden/contracts";
import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { DetailsPanel } from "@/components/workbench/details-panel";
import { LoadedConfig } from "@/components/workbench/loaded-config";
import { hookNotices, hookRows } from "@/components/workbench/loaded-hooks";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { applyLocale, useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function setLanguage(language: "en" | "ko") {
  useLocaleStore.setState({ language });
  applyLocale(language);
}

function makeRichSession(overrides: Partial<Session> = {}): Session {
  return makeSession({
    id: "s-diag-1",
    projectId: "p-storefront",
    role: "agent",
    status: "waiting",
    provider: "claude",
    model: "opus",
    effort: "high",
    autonomy: "supervised",
    purpose: "Check localization in diagnostics",
    workKey: "issue:1042",
    startedBy: { kind: "pm", id: "s-pm-storefront" },
    branch: "af/fix-1042",
    baseBranch: "main",
    worktreePath: "/tmp/wt/storefront/fix-1042",
    cwd: "/tmp/wt/storefront/fix-1042",
    scope: { projectId: "p-storefront", paths: ["app/apps/web/**"] },
    checks: {
      commands: [{ command: "pnpm test", timeoutSec: 120 }],
      untilPass: true,
      maxRounds: 2,
    },
    forkedFrom: {
      sessionId: "s-parent",
      checkpoint: 3,
      turnId: "turn-3",
      turnNumber: 3,
    },
    mcpServers: [
      { name: "codeden", state: "connected", origin: "config" },
      { name: "linear", state: "needs_sign_in", origin: "config" },
      { name: "plugin:sentry", state: "failed", origin: "plugin", error: "EOF" },
    ],
    ...overrides,
  });
}

function makeResponseStyleFile(overrides: Partial<AgentConfigFile> = {}): AgentConfigFile {
  return {
    root: "agentflow",
    path: "settings.json#responseStyle",
    role: "response_style",
    provider: "all",
    scope: "user",
    kind: "instructions",
    name: "응답 말투 (쉬운 설명 · 간결체)",
    description: "기본 응답 말투 · 쉬운 설명 · 간결체",
    exists: false,
    isDefault: true,
    absolutePath: "/tmp/af-data/settings.json",
    sizeBytes: 0,
    modifiedAt: null,
    ...overrides,
  };
}

function makeLoadedPayload(overrides: Partial<LoadedAgentConfig> = {}): LoadedAgentConfig {
  return {
    sessionId: "s-diag-1",
    provider: "claude",
    cwd: "/tmp/wt/storefront/fix-1042",
    memory: [
      makeResponseStyleFile(),
      {
        root: "project",
        projectId: "p-storefront",
        path: "CLAUDE.md",
        provider: "claude",
        scope: "project",
        kind: "memory",
        name: "CLAUDE.md",
        absolutePath: "/tmp/wt/storefront/fix-1042/CLAUDE.md",
        exists: true,
        sizeBytes: 120,
        modifiedAt: null,
        onDemand: true,
      },
    ],
    skills: [
      {
        provider: "claude",
        scope: "project",
        name: "lint-guard",
        file: {
          root: "project",
          projectId: "p-storefront",
          path: ".claude/skills/lint-guard/SKILL.md",
          provider: "claude",
          kind: "skill",
          scope: "project",
          name: "lint-guard",
          absolutePath: "/tmp/wt/storefront/fix-1042/.claude/skills/lint-guard/SKILL.md",
          exists: true,
          sizeBytes: 64,
          modifiedAt: null,
        },
        enabled: false,
        setIn: "/tmp/wt/storefront/fix-1042/.claude/settings.local.json",
      },
    ],
    subagents: [],
    mcpServers: [
      {
        provider: "codeden",
        scope: "user",
        name: "codeden",
        spec: { type: "http", url: "http://127.0.0.1:4319/mcp" },
        file: "(built in)",
        projectId: null,
      },
      {
        provider: "claude",
        scope: "user",
        name: "linear",
        spec: { type: "http", url: "https://mcp.linear.app/mcp" },
        file: "/tmp/home/.claude.json",
        projectId: null,
      },
    ],
    hooks: {
      sources: [
        {
          provider: "claude",
          scope: "user",
          projectId: null,
          file: "/tmp/home/.claude/settings.json",
          exists: true,
          disableAllHooks: true,
        },
        {
          provider: "claude",
          scope: "local",
          projectId: "p-storefront",
          file: "/tmp/wt/storefront/fix-1042/.claude/settings.local.json",
          exists: true,
          disableAllHooks: true,
        },
      ],
      hooks: [
        {
          provider: "claude",
          scope: "user",
          projectId: null,
          file: "/tmp/home/.claude/settings.json",
          event: "PreToolUse",
          matcher: "Bash",
          handler: { type: "command", command: "echo check" },
          enabled: true,
          groupIndex: 0,
          handlerIndex: 0,
        },
        {
          provider: "claude",
          scope: "local",
          projectId: "p-storefront",
          file: "/tmp/wt/storefront/fix-1042/.claude/settings.local.json",
          event: "Stop",
          matcher: null,
          handler: { type: "command", command: "echo done" },
          enabled: true,
          groupIndex: 0,
          handlerIndex: 0,
        },
      ],
      disabledBy: "/tmp/wt/storefront/fix-1042/.claude/settings.local.json",
    },
    ...overrides,
  };
}

describe("DetailsPanel and LoadedConfig i18n (#1042)", () => {
  it("localizes DetailsPanel and LoadedConfig in ko with default response style", async () => {
    setLanguage("ko");
    const client = createMockClient();
    vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(makeLoadedPayload());
    const session = makeRichSession();

    renderWithClient(<DetailsPanel session={session} />, client, { withRouter: true });

    const panel = await screen.findByTestId("details-panel");
    const diagnostics = within(screen.getByTestId("details-diagnostics"));
    expect(within(panel).getByText("검증된 세션 요약")).toBeTruthy();
    expect(within(panel).getByText("고정 필드")).toBeTruthy();
    expect(within(panel).getByText("계약")).toBeTruthy();
    expect(within(panel).getAllByText("확인 필요").length).toBeGreaterThan(0);
    expect(within(panel).getByText("포크 출처")).toBeTruthy();
    expect(within(panel).getByText("코드: 3번째 턴 이후 파일 상태")).toBeTruthy();
    expect(within(panel).getByText("대화: 3번째 턴 종료 시점까지")).toBeTruthy();
    expect(
      within(panel).getByText("통과할 때까지 계속 진행 (최대 2회) · 세션 시작 시 고정됨"),
    ).toBeTruthy();
    expect(within(panel).getByText("기준: main")).toBeTruthy();
    expect(within(panel).getAllByText("issue:1042").length).toBeGreaterThan(0);
    expect(within(panel).getByText("/tmp/wt/storefront/fix-1042")).toBeTruthy();

    expect(diagnostics.getByText("진단")).toBeTruthy();
    expect(diagnostics.getByText("예고 없이 변경될 수 있음")).toBeTruthy();
    expect(diagnostics.getByText("시작 주체")).toBeTruthy();
    expect(diagnostics.getByText(/프로젝트 매니저/)).toBeTruthy();
    expect(diagnostics.getByText("이 세션 소리 내어 읽기")).toBeTruthy();
    expect(diagnostics.getByText("설정 › 음성에서 소리 내어 읽기가 켜져 있을 때")).toBeTruthy();
    expect(diagnostics.getByText("세션 s-diag-1 · 이어가기 가능")).toBeTruthy();

    const loaded = within(await screen.findByTestId("loaded-config"));
    expect(loaded.getByText("불러온 설정")).toBeTruthy();
    expect(await loaded.findByText("claude · 기준 경로 /tmp/wt/storefront/fix-1042")).toBeTruthy();

    const memory = within(screen.getByTestId("loaded-memory"));
    expect(await memory.findByText("응답 말투 (쉬운 설명 · 간결체)")).toBeTruthy();
    expect(memory.getByText("settings.json#responseStyle")).toBeTruthy();
    expect(memory.getByText("CLAUDE.md")).toBeTruthy();
    expect(memory.getByText("프로젝트 · 필요 시")).toBeTruthy();
    const styleRow = memory.getByText("응답 말투 (쉬운 설명 · 간결체)").closest("[title]");
    expect(styleRow?.getAttribute("title")).toContain("/tmp/af-data/settings.json");
    expect(styleRow?.getAttribute("title")).toContain("settings.json#responseStyle");

    const skills = within(screen.getByTestId("loaded-skills"));
    expect(skills.getByText("프로젝트 · 꺼짐")).toBeTruthy();
    const skillLink = skills.getByRole("link", { name: "스킬 보기" });
    expect(skillLink.getAttribute("href")).toContain("tab=skills");
    expect(skillLink.getAttribute("href")).toContain("project=p-storefront");

    const subagents = within(screen.getByTestId("loaded-subagents"));
    expect(subagents.getByText("없음")).toBeTruthy();

    const mcp = within(screen.getByTestId("loaded-mcp"));
    expect(await mcp.findByText("연결됨")).toBeTruthy();
    expect(mcp.getByText("내장")).toBeTruthy();
    expect(mcp.getByText("로그인 필요")).toBeTruthy();
    expect(mcp.getByText("실패")).toBeTruthy();

    const hooks = within(screen.getByTestId("loaded-hooks"));
    expect(hooks.getByText("PreToolUse · Bash")).toBeTruthy();
    expect(hooks.getByText("Stop · 전체")).toBeTruthy();
    expect(hooks.getByText("로컬")).toBeTruthy();
    expect(hooks.getByText(/이 세션에서 훅이 꺼져 있습니다:/)).toBeTruthy();
    expect(hooks.getByText(/에도 disableAllHooks가 설정되어 있습니다\./)).toBeTruthy();
    const hookLink = hooks.getByRole("link", { name: "훅 보기" });
    expect(hookLink.getAttribute("href")).toContain("tab=hooks");
    expect(hookLink.getAttribute("href")).toContain("project=p-storefront");

    const configLink = loaded.getByRole("link", { name: "설정 보기" });
    expect(configLink.getAttribute("href")).toContain("tab=memory");
    expect(configLink.getAttribute("href")).toContain("project=p-storefront");

    const diagText = screen.getByTestId("details-diagnostics").textContent ?? "";
    for (const forbidden of [
      "Diagnostics",
      "What's loaded",
      "Edit configuration",
      "Switch skills",
      "Edit hooks",
      "Started by",
      "Read this session aloud",
      "May change without notice",
      "None",
    ]) {
      expect(diagText).not.toContain(forbidden);
    }
  });

  it.each([
    ["ko", "시작 주체", "오케스트레이터", "홈"],
    ["en", "Started by", "Orchestrator", "Home"],
  ] as const)(
    "renders orchestrator actor label in %s",
    async (language, fieldLabel, expectedActor, forbiddenActor) => {
      setLanguage(language);
      const client = createMockClient();
      vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(makeLoadedPayload());

      renderWithClient(
        <DetailsPanel session={makeRichSession({ startedBy: { kind: "orchestrator" } })} />,
        client,
        { withRouter: true },
      );

      const diagnostics = within(await screen.findByTestId("details-diagnostics"));
      const rowText = diagnostics.getByText(fieldLabel).parentElement?.textContent ?? "";
      expect(rowText).toContain(expectedActor);
      expect(rowText).not.toContain(forbiddenActor);
    },
  );

  it("renders concise response style and read-only links in en", async () => {
    setLanguage("en");
    const client = createMockClient();
    await client.updateSettings({ responseStyle: { preset: "concise" } });
    vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(
      makeLoadedPayload({
        memory: [
          makeResponseStyleFile({
            name: "응답 말투 (실용 · 핵심형)",
            description: "기본 응답 말투 · 실용 · 핵심형",
          }),
        ],
      }),
    );

    renderWithClient(<LoadedConfig session={makeRichSession()} />, client, { withRouter: true });

    const memory = within(await screen.findByTestId("loaded-memory"));
    expect(await memory.findByText("Response style (Practical & brief)")).toBeTruthy();
    expect(memory.getByText("settings.json#responseStyle")).toBeTruthy();
    expect(memory.queryByText(/응답 말투/)).toBeNull();

    const loaded = within(screen.getByTestId("loaded-config"));
    expect(loaded.getByText("What's loaded")).toBeTruthy();
    expect(loaded.getByRole("link", { name: "View configuration" }).getAttribute("href")).toContain(
      "tab=memory",
    );
    expect(loaded.getByRole("link", { name: "View skills" }).getAttribute("href")).toContain(
      "tab=skills",
    );
    const hooksLink = await loaded.findByRole("link", { name: "View hooks" });
    expect(hooksLink.getAttribute("href")).toContain("tab=hooks");

    for (const forbidden of ["Edit configuration", "Switch skills", "Edit hooks"]) {
      expect(loaded.queryByText(forbidden)).toBeNull();
    }
  });

  it.each([
    ["en", "Response style (Friendly & collaborative)"],
    ["ko", "응답 말투 (친근 · 협업형)"],
  ] as const)(
    "renders friendly response style from typed settings snapshot in %s",
    async (language, expectedLabel) => {
      setLanguage(language);
      const client = createMockClient();
      await client.updateSettings({ responseStyle: { preset: "friendly" } });
      vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(
        makeLoadedPayload({
          memory: [
            makeResponseStyleFile({
              name: "응답 말투 (친근 · 협업형)",
              description: "기본 응답 말투 · 친근 · 협업형",
            }),
          ],
        }),
      );

      renderWithClient(<LoadedConfig session={makeRichSession()} />, client, { withRouter: true });

      const memory = within(await screen.findByTestId("loaded-memory"));
      const labelEl = await memory.findByText(expectedLabel);
      expect(labelEl).toBeTruthy();
      expect(memory.getByText("settings.json#responseStyle")).toBeTruthy();
      const rowTitle = labelEl.closest("[title]")?.getAttribute("title") ?? "";
      expect(rowTitle).toContain("/tmp/af-data/settings.json");
      expect(rowTitle).toContain("settings.json#responseStyle");
    },
  );

  it.each([
    ["en", "Response style (Friendly & collaborative)", ["Practical & brief", "Custom"]],
    ["ko", "응답 말투 (친근 · 협업형)", ["실용 · 핵심형", "직접 입력"]],
  ] as const)(
    "ignores discordant name and description in %s and uses typed settings snapshot",
    async (language, expectedLabel, forbiddenLabels) => {
      setLanguage(language);
      const client = createMockClient();
      await client.updateSettings({ responseStyle: { preset: "friendly" } });
      vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(
        makeLoadedPayload({
          memory: [
            makeResponseStyleFile({
              name: "응답 말투 (실용 · 핵심형)",
              description: "Practical & brief · Custom · 직접 입력",
              isDefault: true,
            }),
          ],
        }),
      );

      renderWithClient(<LoadedConfig session={makeRichSession()} />, client, { withRouter: true });

      const memoryEl = await screen.findByTestId("loaded-memory");
      const memory = within(memoryEl);
      expect(await memory.findByText(expectedLabel)).toBeTruthy();
      expect(memory.getByText("settings.json#responseStyle")).toBeTruthy();
      for (const forbidden of forbiddenLabels) {
        expect(memoryEl.textContent ?? "").not.toContain(forbidden);
      }
    },
  );

  it.each([
    ["en", "Response style", "Response style (Custom)"],
    ["ko", "응답 말투", "응답 말투 (직접 입력)"],
  ] as const)(
    "shows generic label or unambiguous custom when snapshot is unavailable in %s",
    async (language, genericLabel, customLabel) => {
      setLanguage(language);
      const defaultClient = createMockClient();
      vi.spyOn(defaultClient, "getSnapshot").mockRejectedValue(new Error("offline"));
      vi.spyOn(defaultClient.agentConfig, "loaded").mockResolvedValue(
        makeLoadedPayload({
          memory: [
            makeResponseStyleFile({
              name: "응답 말투 (친근 · 협업형)",
              description: "Friendly & collaborative · Practical & brief",
              isDefault: true,
            }),
          ],
        }),
      );

      const first = renderWithClient(<LoadedConfig session={makeRichSession()} />, defaultClient, {
        withRouter: true,
      });
      await waitFor(() =>
        expect(first.queryClient.getQueryState(snapshotKey)?.status).toBe("error"),
      );
      const defaultMemoryEl = await screen.findByTestId("loaded-memory");
      const defaultMemory = within(defaultMemoryEl);
      expect(await defaultMemory.findByText(genericLabel)).toBeTruthy();
      expect(defaultMemory.getByText("settings.json#responseStyle")).toBeTruthy();
      for (const presetText of [
        "Plain & concise",
        "Practical & brief",
        "Friendly & collaborative",
        "Custom",
        "쉬운 설명 · 간결체",
        "실용 · 핵심형",
        "친근 · 협업형",
        "직접 입력",
      ]) {
        expect(defaultMemoryEl.textContent ?? "").not.toContain(presetText);
      }
      first.unmount();

      const customClient = createMockClient();
      vi.spyOn(customClient, "getSnapshot").mockRejectedValue(new Error("offline"));
      vi.spyOn(customClient.agentConfig, "loaded").mockResolvedValue(
        makeLoadedPayload({
          memory: [
            makeResponseStyleFile({
              name: "응답 말투 (친근 · 협업형)",
              description: "Friendly & collaborative",
              isDefault: false,
            }),
          ],
        }),
      );

      const second = renderWithClient(<LoadedConfig session={makeRichSession()} />, customClient, {
        withRouter: true,
      });
      await waitFor(() =>
        expect(second.queryClient.getQueryState(snapshotKey)?.status).toBe("error"),
      );
      const customMemory = within(await screen.findByTestId("loaded-memory"));
      expect(await customMemory.findByText(customLabel)).toBeTruthy();
      expect(customMemory.getByText("settings.json#responseStyle")).toBeTruthy();
    },
  );

  it.each([
    ["friendly", false],
    ["custom", true],
    ["none", false],
  ] as const)(
    "shows generic response style when snapshot preset %s conflicts with file.isDefault=%s",
    async (preset, isDefault) => {
      setLanguage("en");
      const client = createMockClient();
      await client.updateSettings({ responseStyle: { preset } });
      vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(
        makeLoadedPayload({
          memory: [
            makeResponseStyleFile({
              name: "응답 말투 (친근 · 협업형)",
              description: "Friendly & collaborative",
              isDefault,
            }),
          ],
        }),
      );

      const session = makeRichSession();
      const { queryClient } = renderWithClient(<LoadedConfig session={session} />, client, {
        withRouter: true,
      });
      await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
      const memoryEl = await screen.findByTestId("loaded-memory");
      const memory = within(memoryEl);
      expect(await memory.findByText("Response style")).toBeTruthy();
      expect(memory.getByText("settings.json#responseStyle")).toBeTruthy();
      for (const presetText of ["Friendly & collaborative", "Custom", "None", "Plain & concise"]) {
        expect(memoryEl.textContent ?? "").not.toContain(presetText);
      }
    },
  );

  it.each(["en", "ko"] as const)(
    "does not treat untrusted paths or spoofed roles as response style in %s",
    async (language) => {
      setLanguage(language);
      const client = createMockClient();
      await client.updateSettings({ responseStyle: { preset: "friendly" } });
      vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(
        makeLoadedPayload({
          memory: [
            {
              root: "project",
              projectId: "p-storefront",
              path: "settings.json#responseStyle",
              role: "response_style",
              provider: "claude",
              scope: "project",
              kind: "memory",
              name: "응답 말투 (친근 · 협업형)",
              description: "Friendly & collaborative",
              exists: true,
              isDefault: true,
              absolutePath: "/tmp/wt/storefront/fix-1042/settings.json#responseStyle",
              sizeBytes: 32,
              modifiedAt: null,
            },
            {
              root: "home",
              path: "settings.json#responseStyle",
              role: "response_style",
              provider: "claude",
              scope: "user",
              kind: "memory",
              name: "응답 말투 (실용 · 핵심형)",
              description: "Practical & brief",
              exists: true,
              isDefault: false,
              absolutePath: "/tmp/home/settings.json#responseStyle",
              sizeBytes: 16,
              modifiedAt: null,
            },
            {
              root: "agentflow",
              path: "INSTRUCTIONS.md",
              role: "response_style",
              provider: "all",
              scope: "user",
              kind: "instructions",
              name: "응답 말투 (친근 · 협업형)",
              description: "Friendly & collaborative",
              exists: true,
              isDefault: true,
              absolutePath: "/tmp/af-data/INSTRUCTIONS.md",
              sizeBytes: 40,
              modifiedAt: null,
            },
            {
              root: "agentflow",
              projectId: "p-storefront",
              path: "settings.json#responseStyle",
              role: "response_style",
              provider: "all",
              scope: "project",
              kind: "instructions",
              name: "응답 말투 (친근 · 협업형)",
              description: "Friendly & collaborative",
              exists: true,
              isDefault: true,
              absolutePath: "/tmp/wt/storefront/fix-1042/.agent-flow/settings.json#responseStyle",
              sizeBytes: 40,
              modifiedAt: null,
            },
          ],
        }),
      );

      const session = makeRichSession();
      const { queryClient } = renderWithClient(<LoadedConfig session={session} />, client, {
        withRouter: true,
      });
      await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
      const memoryEl = await screen.findByTestId("loaded-memory");
      const memory = within(memoryEl);
      expect(await memory.findByText("INSTRUCTIONS.md")).toBeTruthy();
      expect(memory.getAllByText("settings.json#responseStyle")).toHaveLength(3);
      for (const forbidden of [
        "Response style",
        "응답 말투",
        "Friendly & collaborative",
        "친근 · 협업형",
        "Practical & brief",
        "실용 · 핵심형",
        "Custom",
        "직접 입력",
      ]) {
        expect(memoryEl.textContent ?? "").not.toContain(forbidden);
      }
    },
  );

  it("localizes hookRows and hookNotices when invoked directly in ko locale", () => {
    setLanguage("ko");
    const payload: LoadedHooks = {
      sources: [
        {
          provider: "claude",
          scope: "user",
          projectId: null,
          file: "/tmp/home/.claude/settings.json",
          exists: true,
          disableAllHooks: true,
        },
        {
          provider: "claude",
          scope: "project",
          projectId: "p-storefront",
          file: "/tmp/repo/.claude/settings.json",
          exists: true,
          disableAllHooks: false,
        },
      ],
      hooks: [
        {
          provider: "claude",
          scope: "project",
          projectId: "p-storefront",
          file: "/tmp/repo/.claude/settings.json",
          event: "Stop",
          matcher: null,
          handler: { type: "command", command: "echo done" },
          enabled: true,
          groupIndex: 0,
          handlerIndex: 0,
        },
      ],
      disabledBy: null,
    };

    const rows = hookRows(payload);
    expect(rows[0]?.label).toBe("Stop · 전체");
    expect(rows[0]?.detail).toBe("프로젝트");

    const noticeNode = hookNotices(payload);
    renderWithClient(<div>{noticeNode}</div>);
    expect(
      screen.getByText(/우선순위가 더 높은 파일이 false로 재정의해 훅이 실행됩니다\./),
    ).toBeTruthy();
  });
});
