import type { LoadedAgentConfig, LoadedHooks, Session } from "@codeden/contracts";
import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { DetailsPanel } from "@/components/workbench/details-panel";
import { LoadedConfig } from "@/components/workbench/loaded-config";
import { hookNotices, hookRows } from "@/components/workbench/loaded-hooks";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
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

function makeLoadedPayload(overrides: Partial<LoadedAgentConfig> = {}): LoadedAgentConfig {
  return {
    sessionId: "s-diag-1",
    provider: "claude",
    cwd: "/tmp/wt/storefront/fix-1042",
    memory: [
      {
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
      },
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
  it("localizes DetailsPanel and LoadedConfig in ko with friendly response style", async () => {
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
    expect(memory.getByText("응답 말투 (쉬운 설명 · 간결체)")).toBeTruthy();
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

  it("renders friendly response style and read-only links in en", async () => {
    setLanguage("en");
    const client = createMockClient();
    vi.spyOn(client.agentConfig, "loaded").mockResolvedValue(
      makeLoadedPayload({
        memory: [
          {
            root: "agentflow",
            path: "settings.json#responseStyle",
            role: "response_style",
            provider: "all",
            scope: "user",
            kind: "instructions",
            name: "응답 말투 (실용 · 핵심형)",
            description: "기본 응답 말투 · 실용 · 핵심형",
            exists: false,
            isDefault: true,
            absolutePath: "/tmp/af-data/settings.json",
            sizeBytes: 0,
            modifiedAt: null,
          },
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
