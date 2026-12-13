import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SkillsView } from "@/components/agents/memory-editor";
import type { BotPinnedSkill } from "@/components/agents/skill-sync-api";
import { SkillSyncPanel } from "@/components/agents/skill-sync-panel";
import { BotPinnedSkillsSection } from "@/components/bots/bot-pinned-skills-section";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function makePinnedSkill(overrides: Partial<BotPinnedSkill> = {}): BotPinnedSkill {
  return {
    botId: "bot-c32",
    skillId: "release-audit",
    name: "release-audit",
    description: "Pinned release audit workflow",
    gitCommit: "1111111111111111111111111111111111111111",
    treeSha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    version: "1.0.0",
    origin: "imported",
    pinnedBy: "owner",
    pinnedAt: 1_700_000_000_000,
    triggers: ["/skill:release-audit"],
    allowedTools: [],
    instructionsBytes: 120,
    ...overrides,
  };
}

describe("SkillsView progressive 3-provider discovery", () => {
  afterEach(() => vi.restoreAllMocks());

  it("lists claude, codex, and agy skills first without reading any SKILL.md until selected", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          enabled: false,
          state: "disabled",
          applied: [],
          removed: [],
          rejected: [],
          trustedKeys: [],
        }),
        {
          status: 200,
          headers: { "content-type": "application/json" },
        },
      ),
    );
    const client = createMockClient();
    const baseFiles = await client.agentConfig.list({ projectId: "p-storefront" });
    vi.spyOn(client.agentConfig, "list").mockResolvedValue({
      ...baseFiles,
      files: [
        ...baseFiles.files,
        {
          root: "home",
          path: ".gemini/antigravity-cli/skills/agy-check/SKILL.md",
          provider: "agy",
          kind: "skill",
          scope: "user",
          name: "agy-check",
          description: "AGY skill metadata",
          absolutePath: "/home/user/.gemini/antigravity-cli/skills/agy-check/SKILL.md",
          exists: true,
          sizeBytes: 96,
          modifiedAt: null,
        },
      ],
    });
    const readSpy = vi.spyOn(client.agentConfig, "read").mockResolvedValue({
      root: "home",
      path: ".claude/skills/frontend-design/SKILL.md",
      absolutePath: "/home/user/.claude/skills/frontend-design/SKILL.md",
      exists: true,
      content: "# Skill body\n",
      sha256: "abc",
    });

    renderWithClient(<SkillsView projectId="p-storefront" />, client, { withRouter: true });

    await screen.findByText("frontend-design");
    expect(screen.getByText("release-notes")).toBeTruthy();
    expect(screen.getByText("agy-check")).toBeTruthy();
    expect(readSpy).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByRole("button", { name: /frontend-design/ }));
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(1));
    expect(readSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: ".claude/skills/frontend-design/SKILL.md" }),
    );

    fireEvent.click(screen.getByRole("button", { name: /release-notes/ }));
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(2));
    expect(readSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: ".codex/skills/release-notes/SKILL.md" }),
    );

    fireEvent.click(screen.getByRole("button", { name: /agy-check/ }));
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(3));
    expect(readSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: ".gemini/antigravity-cli/skills/agy-check/SKILL.md" }),
    );
  });
});

describe("SkillSyncPanel", () => {
  afterEach(() => vi.restoreAllMocks());

  it("renders status and non-auto-applied proposals, and surfaces sync_disabled without side effects", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/skills/sync/status")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            server: "http://127.0.0.1:9999/mcp",
            channel: "stable",
            lastAcceptedRevision: 4,
            lastSigner: "key-1",
            lastSyncAt: "2026-12-13T00:00:00Z",
            state: "ok",
            reason: null,
            lastError: null,
            ttlMs: 60000,
            trustedKeys: ["key-1"],
            applied: [{ name: "tdd", release: "tdd@1.0.0", at: "2026-12-13T00:00:00Z" }],
            removed: [],
            rejected: [],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/proposals")) {
        return new Response(
          JSON.stringify({
            channel: "stable",
            lastAcceptedRevision: 4,
            proposals: [
              {
                botId: "bot-c32",
                botName: "Review Bot",
                skill: "tdd",
                pinnedVersion: "1.0.0",
                availableVersion: "2.0.0",
                release: "tdd@2.0.0",
              },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/run") && init?.method === "POST") {
        return new Response(
          JSON.stringify({ code: "sync_disabled", message: "skills sync is not configured" }),
          { status: 409, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });

    renderWithClient(<SkillSyncPanel />, createMockClient());

    expect((await screen.findByTestId("skills-sync-state")).textContent).toContain("ok");
    const proposals = await screen.findByTestId("skills-sync-proposals");
    expect(proposals.textContent).toContain("자동 적용 안 함");
    expect(proposals.textContent).toContain("1.0.0 → 2.0.0");

    fireEvent.click(screen.getByTestId("skills-sync-run-btn"));
    const feedback = await screen.findByTestId("skills-sync-feedback");
    expect(feedback.textContent).toContain("sync_disabled");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/api/skills/sync/run"),
      expect.objectContaining({ method: "POST" }),
    );
  });
});

describe("BotPinnedSkillsSection", () => {
  afterEach(() => vi.restoreAllMocks());

  it("separates pinned vs unpinned catalog skills and keeps 0 side effects on read-only 403 and offline errors", async () => {
    const onRefreshSkills = vi.fn(async () => undefined);
    const onMutationCompleted = vi.fn();

    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            code: "owner_approval_required",
            message: "Only a desktop owner or ssh-attach session may modify bot skills.",
          }),
          { status: 403, headers: { "content-type": "application/json" } },
        ),
      )
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ ok: true, removed: true }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );

    renderWithClient(
      <BotPinnedSkillsSection
        botId="bot-c32"
        pinnedSkills={[makePinnedSkill()]}
        recommendedSkills={[
          { name: "release-audit", description: "Already pinned" },
          { name: "status-brief", description: "Catalog recommendation" },
        ]}
        loading={false}
        loadError={null}
        estopActive={false}
        bootHold={false}
        onRefreshSkills={onRefreshSkills}
        onMutationCompleted={onMutationCompleted}
      />,
      createMockClient(),
    );

    expect(screen.getByTestId("bot-skills-catalog-guard-note").textContent).toContain(
      "카탈로그 공개만으로 실행되지 않습니다",
    );

    const pinnedList = screen.getByTestId("bot-pinned-skills-list");
    expect(within(pinnedList).getByTestId("bot-pinned-skill-release-audit")).toBeTruthy();
    expect(within(pinnedList).getByTestId("skill-origin-pinned").textContent).toContain("고정됨");

    const recommendedList = screen.getByTestId("bot-recommended-skills-list");
    expect(within(recommendedList).queryByTestId("bot-recommended-skill-release-audit")).toBeNull();
    expect(within(recommendedList).getByTestId("bot-recommended-skill-status-brief")).toBeTruthy();
    expect(within(recommendedList).getByTestId("skill-origin-recommended").textContent).toContain(
      "자동 추천 · 미고정",
    );

    fireEvent.click(screen.getByTestId("bot-unpin-skill-release-audit"));
    expect((await screen.findByTestId("bot-skills-mutation-error")).textContent).toContain(
      "owner_approval_required",
    );
    expect(onRefreshSkills).toHaveBeenCalledTimes(0);
    expect(onMutationCompleted).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByTestId("bot-unpin-skill-release-audit"));
    expect((await screen.findByTestId("bot-skills-mutation-error")).textContent).toContain(
      "offline",
    );
    expect(onRefreshSkills).toHaveBeenCalledTimes(0);
    expect(onMutationCompleted).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByTestId("bot-unpin-skill-release-audit"));
    expect((await screen.findByTestId("bot-skills-mutation-ok")).textContent).toContain(
      "이전 실행 승인은 무효화",
    );
    expect(onRefreshSkills).toHaveBeenCalledTimes(1);
    expect(onMutationCompleted).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledTimes(3);
  });
});
