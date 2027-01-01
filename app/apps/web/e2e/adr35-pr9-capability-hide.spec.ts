import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";
import { buildSkillZip } from "./support/skill-zip";

const AVAILABLE_CAPABILITY_IDS = [
  "bots.workflow_handoff_steps",
  "bots.workflow_triggers_skills",
  "bots.routine_run_once_on_wake",
  "automations.extended_guards",
  "sessions.pr_feedback",
  "settings.utility_model",
  "channels.webhook_bot_wake",
] as const;

const DISABLED_CAPABILITY_IDS = [
  "af.stage_models",
  "af.parallel_review",
  "af.effort_max",
  "af.unverified_start_models",
] as const;

const PINNED_SKILL_ID = "pr9-verify-skill";

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

test("ADR-0035 PR9: real af-desk-server capability flags decide which surfaces the web shows", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server: E2eServer = await startE2eServer({ useAfStub: true, env: withClaudeDiscovery });
  const screenshotDir = process.env.AF_PR9_SCREENSHOT_DIR ?? "";
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});

    await api(server, page, "POST", "/providers/claude/refresh-models", {});
    const snap = await api<{
      capabilities?: { items?: Record<string, { state: string; reason?: string }> };
    }>(server, page, "GET", "/snapshot");
    for (const id of DISABLED_CAPABILITY_IDS) {
      expect(snap.capabilities?.items?.[id]).toEqual({
        state: "unavailable",
        reason: "disabled",
      });
    }
    for (const id of AVAILABLE_CAPABILITY_IDS) {
      expect(snap.capabilities?.items?.[id]).toEqual({ state: "available" });
    }

    const createdProject = await api<{ project?: { id: string }; id?: string }>(
      server,
      page,
      "POST",
      "/projects",
      { path: server.repo },
    );
    const projectId = createdProject.project?.id ?? createdProject.id ?? "";
    expect(projectId).toBeTruthy();

    const projDb = new DatabaseSync(join(server.home, "projection.db"), { timeout: 5_000 });
    try {
      projDb.exec(`
        CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT);
        CREATE TABLE IF NOT EXISTS runs (origin TEXT, project TEXT NOT NULL, run TEXT NOT NULL, card_state TEXT, desired TEXT, row_json TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS cards (project TEXT NOT NULL, key TEXT NOT NULL, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
        CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
      `);
      projDb.prepare("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, ?)").run(
        projectId,
        server.repo,
        JSON.stringify({
          version: "2.0.0-alpha.2",
          digest: "sha256-test",
          capabilities: ["afdesk/1", "afdesk/5", "afdesk/6"],
          differs_from_machine: false,
        }),
      );
      projDb
        .prepare(
          "INSERT INTO cards (project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .run(
          projectId,
          "card:pr9-1",
          "card:pr9-1",
          "PR9 verify card",
          "claude",
          "local",
          null,
          "run-pr9-1",
          "RUNNING",
          null,
        );
      projDb
        .prepare(
          "INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .run(
          "card:pr9-1",
          projectId,
          "run-pr9-1",
          "RUNNING",
          "run",
          JSON.stringify({
            run: "run-pr9-1",
            origin: "card:pr9-1",
            provider: "claude",
            card_state: "RUNNING",
            prs: [
              {
                run: "run-pr9-1",
                sha: "abcdef1234567890abcdef1234567890abcdef12",
                url: "https://example.com/pr/1",
                merged: false,
              },
            ],
            review: {
              floor: "single",
              required: 1,
              max_parallel: 2,
              independence: "single",
              slots: [
                {
                  reviewer: "claude",
                  model_requested: "claude-sonnet-5-5",
                  model_observed: "claude-sonnet-5-5",
                  effort: "high",
                  verdict: "approve",
                  seq: 1,
                },
              ],
            },
          }),
        );
      projDb
        .prepare("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)")
        .run("state_root", server.afStateDir);
    } finally {
      projDb.close();
    }

    const createdBot = await api<{ bot?: { botId: string } }>(server, page, "POST", "/bots", {
      displayName: "PR9 Verify Bot",
      role: "Capability hide verifier",
      kind: "assistant",
      autonomyLevel: 1,
    });
    const pr9BotId = createdBot.bot?.botId ?? "";
    expect(pr9BotId).toBeTruthy();
    await api(server, page, "POST", `/bots/${encodeURIComponent(pr9BotId)}/workflows`, {
      workflowId: "wf_delegate_blocked",
      name: "Saved Delegate Flow",
      steps: [
        {
          kind: "delegate_af",
          stepName: "delegate_1",
          repoId: projectId,
          taskSummary: "Blocked delegate task",
          inputStateKeys: [],
          outputKey: "af_1",
        },
      ],
    });
    const skillZip = buildSkillZip([
      {
        path: `${PINNED_SKILL_ID}/SKILL.md`,
        content: `---\nname: ${PINNED_SKILL_ID}\nversion: 1.0.0\ndescription: Verify workflow skills section\n---\n# PR9 Verify Skill\n`,
      },
    ]);
    await api(server, page, "POST", `/bots/${encodeURIComponent(pr9BotId)}/skills/import`, {
      zipBase64: skillZip.toString("base64"),
      fileName: `${PINNED_SKILL_ID}.zip`,
    });
    const botSkills = await api<{
      skills?: Array<{ skillId?: string; name?: string; pinnedBy?: string }>;
    }>(server, page, "GET", `/bots/${encodeURIComponent(pr9BotId)}/skills`);
    expect(botSkills.skills).toHaveLength(1);
    expect(botSkills.skills?.[0]?.skillId).toBe(PINNED_SKILL_ID);
    expect(botSkills.skills?.[0]?.name).toBe(PINNED_SKILL_ID);
    expect(botSkills.skills?.[0]?.pinnedBy).toBe("owner");

    await test.step("Settings shows the prFeedback row, the utility section and its picker and command palette entries", async () => {
      await page.goto(`${server.url}/settings/general`);
      const rail = page.getByTestId("settings-rail");
      await expect(rail).toBeVisible();
      const pickerValues = await page
        .getByTestId("settings-section-picker")
        .locator("[data-section]")
        .evaluateAll((links) => links.map((link) => link.getAttribute("data-section")));
      expect(pickerValues).toContain("general");
      expect(pickerValues).toContain("utility");
      expect(pickerValues).not.toContain("code-review");
      await expect(page.getByTestId("settings-pr-feedback-row")).toBeVisible();
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-settings.png"),
          fullPage: true,
        });
      }

      await page.keyboard.press("Control+k");
      await expect(page.getByRole("dialog")).toBeVisible();
      await page.keyboard.type("유틸리티");
      await expect(page.getByRole("dialog")).toContainText("유틸리티 모델");
      await page.keyboard.press("Escape");

      await page.getByTestId("settings-edit-workflows-btn").click();
      await expect(page.getByTestId("af-workflow-dialog")).toBeVisible();
      await expect(page.getByTestId("af-workflow-model-summary")).toHaveCount(0);
      await expect(page.getByTestId("af-review-panel")).toHaveCount(0);
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-af-workflow.png"),
          fullPage: true,
        });
      }
      await page.keyboard.press("Escape");
    });

    await test.step("Channels catalog shows the webhook ingress card and the inbound email card", async () => {
      await page.goto(`${server.url}/channels`);
      await page.getByTestId("channels-advanced-toggle").click();
      await page.getByTestId("channels-tab-catalog").click();
      await expect(page.getByTestId("catalog-inbound-email-card")).toBeVisible();
      await expect(page.getByTestId("catalog-webhook-ingress-card")).toBeVisible();
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-channels.png"),
          fullPage: true,
        });
      }
    });

    await test.step("Bots inspector shows delegate steps, trigger/skills sections, and the run_once_on_wake routine default", async () => {
      await page.goto(`${server.url}/bots`);
      await expect(page.getByTestId("bots-page")).toBeVisible();
      const botLink = page
        .getByTestId("sidebar-bots-section")
        .getByRole("link", { name: /PR9 Verify Bot/ })
        .first();
      await expect(botLink).toBeVisible();
      await botLink.click();
      await expect(page.getByTestId("bot-workspace")).toBeVisible();
      const toggleInspectorBtn = page.getByTestId("toggle-inspector-btn");
      await expect(page.getByTestId("bot-inspector")).toBeHidden();
      await page.getByTestId("ambient-actions").click();
      await expect(toggleInspectorBtn).toBeVisible();
      await toggleInspectorBtn.click();
      const inspector = page.getByTestId("bot-inspector");
      await expect(inspector).toBeVisible();
      await inspector.getByRole("tab", { name: "설정" }).click();

      const wfDisclosure = inspector.getByTestId("inspector-disclosure-workflows");
      if (!(await wfDisclosure.evaluate((el) => (el as HTMLDetailsElement).open))) {
        await wfDisclosure.locator("summary").click();
      }
      await expect(inspector.getByTestId("workflow-card-wf_delegate_blocked")).toBeVisible();
      await expect(inspector.getByTestId("workflow-run-wf_delegate_blocked")).toBeEnabled();
      await expect(inspector.getByTestId("workflow-dry-run-wf_delegate_blocked")).toBeEnabled();
      await expect(
        inspector.getByTestId("workflow-delegate-blocked-wf_delegate_blocked"),
      ).toHaveCount(0);
      await inspector.getByTestId("workflow-create-btn").click();
      const stepKinds = await inspector
        .getByTestId("workflow-add-step-kind")
        .locator("option")
        .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
      expect(stepKinds).toContain("ai");
      expect(stepKinds).toContain("review");
      expect(stepKinds).toContain("delegate_af");
      await expect(inspector.getByTestId("workflow-trigger-section")).toBeVisible();
      await expect(inspector.getByTestId("workflow-skills-section")).toBeVisible();
      await expect(
        inspector
          .getByTestId("workflow-skills-section")
          .getByRole("button", { name: PINNED_SKILL_ID, exact: true }),
      ).toBeVisible();
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-bots-workflow.png"),
          fullPage: true,
        });
      }

      const rtDisclosure = inspector.getByTestId("inspector-disclosure-routines");
      if (!(await rtDisclosure.evaluate((el) => (el as HTMLDetailsElement).open))) {
        await rtDisclosure.locator("summary").click();
      }
      await inspector.getByTestId("routine-create-btn").click();
      const missedSelect = inspector.getByTestId("routine-missed-policy-select");
      await expect(missedSelect).toHaveValue("run_once_on_wake");
      const missedValues = await missedSelect
        .locator("option")
        .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
      expect(missedValues).toContain("run_once_on_wake");
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-bots-routine.png"),
          fullPage: true,
        });
      }
    });

    await test.step("Automations editor shows extended guards and saves every guard value it offers", async () => {
      await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/automations`);
      await page
        .getByRole("link", { name: /New automation|새 자동화/ })
        .first()
        .click();
      await expect(page.getByTestId("automation-editor")).toBeVisible();
      await page.getByTestId("advanced").locator("summary").click();
      const extendedGuards = page.getByTestId("automation-extended-guards");
      await expect(extendedGuards).toBeVisible();
      await expect(extendedGuards).toContainText(/UTC/);
      await extendedGuards.scrollIntoViewIfNeeded();
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-automations.png"),
          fullPage: true,
        });
      }

      const storedGuards = async (automationId: string) => {
        const item = await api<{ automation: { guards: unknown } }>(
          server,
          page,
          "GET",
          `/automations/${encodeURIComponent(automationId)}?format=list`,
        );
        return item.automation.guards;
      };
      const policies = [
        { label: "건너뛰기", value: "skip-if-running" },
        { label: "뒤에 줄 서기", value: "queue" },
        { label: "그대로 실행", value: "run-anyway" },
      ];
      for (const [index, policy] of policies.entries()) {
        await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/automations/new`);
        await page
          .getByRole("textbox", { name: "이름", exact: true })
          .fill(`Guards ${policy.value}`);
        await page.locator('[contenteditable="true"]').first().click();
        await page.keyboard.type("Run deterministic check.");
        await page.getByTestId("advanced").locator("summary").click();
        await page.getByRole("button", { name: policy.label, exact: true }).click();
        const custom = index > 0;
        if (custom) {
          await page.getByLabel("동시 실행 수").fill("2");
          await page.getByLabel("하루 최대 실행 수").fill("3");
          await page.getByRole("switch", { name: "조용한 시간" }).click();
          await page.getByRole("switch", { name: "놓친 실행 따라잡기" }).click();
        }
        const created = page.waitForResponse(
          (res) =>
            new URL(res.url()).pathname === "/api/automations" && res.request().method() === "POST",
        );
        await page.getByRole("button", { name: "저장", exact: true }).click();
        const response = await created;
        expect(response.status()).toBe(201);
        const { automation } = (await response.json()) as { automation: { id: string } };
        expect(await storedGuards(automation.id)).toEqual({
          overlapPolicy: policy.value,
          maxConcurrent: custom ? 2 : 1,
          maxPerDay: custom ? 3 : null,
          quietHours: custom ? { start: "22:00", end: "07:00" } : null,
          catchUpMissed: custom,
        });
      }
    });

    await test.step("AF Start dialog hides stage model badges, unverified models, review panels, and max effort", async () => {
      await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}?tab=work`);
      await expect(page.getByTestId("project-work-view")).toBeVisible();
      await expect(page.getByTestId("af-run-reviewers")).toHaveCount(0);

      const newTaskBtn = page.getByTestId("af-action-new-task");
      await expect(newTaskBtn).toBeVisible();
      await newTaskBtn.click();
      await expect(page.getByTestId("af-start-dialog")).toBeVisible();
      const modelSelect = page.getByTestId("af-task-model-select");
      await page.getByTestId("af-task-provider-select").selectOption("codex");
      await expect(modelSelect).toHaveCount(0);
      await expect(page.getByTestId("af-start-codex-model-hidden")).toBeVisible();
      await page.getByTestId("af-task-provider-select").selectOption("claude");
      await expect(modelSelect).toBeVisible();
      await modelSelect.selectOption(discoveredModel);
      const effortValues = await page
        .getByTestId("af-task-effort-select")
        .locator("option")
        .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
      expect(effortValues).not.toContain("max");
      await expect(page.getByTestId("af-start-model-source-badge")).toHaveCount(0);
      await expect(page.getByTestId("af-review-preflight-banner")).toHaveCount(0);
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-af-start.png"),
          fullPage: true,
        });
      }
      await page.keyboard.press("Escape");

      const selectRunBtn = page.getByTestId("af-card-select-run-run-pr9-1");
      await expect(selectRunBtn).toBeVisible();
      await selectRunBtn.click();
      const runPanel = page.getByTestId("af-run-panel");
      await expect(runPanel).toBeVisible();
      await expect(runPanel.getByTestId("af-run-reviewers")).toHaveCount(0);
    });
  } finally {
    await server.stop();
  }
});
