import { appendFileSync, existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

interface ExternalAfStubCallRecord {
  seq: number;
  kind: "read" | "write";
  argv: string[];
  exe: string;
  code: number;
  human: boolean;
}

function readExternalAfStubCalls(server: E2eServer): ExternalAfStubCallRecord[] {
  const callsFile = join(server.home, "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf-8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
}

function readExternalAfStubWriteCalls(server: E2eServer): ExternalAfStubCallRecord[] {
  return readExternalAfStubCalls(server).filter((call) => call.kind === "write");
}

function seedBoard(server: E2eServer, snapshot: Record<string, unknown>) {
  const tmp = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmp, JSON.stringify(snapshot));
  renameSync(tmp, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

async function openProjectWorkTab(page: Page, server: E2eServer, projectId: string) {
  await page.goto(server.launchUrl);
  const origin = new URL(server.launchUrl).origin;
  await page.goto(`${origin}/projects/${projectId}?tab=work`);
}

function flagValue(argv: readonly string[], flag: string): string | undefined {
  const idx = argv.indexOf(flag);
  return idx >= 0 ? argv[idx + 1] : undefined;
}

test.describe("C23 web board against real af-desk-server with external af-stub executor (#834)", () => {
  let server: E2eServer;

  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      useAfStub: true,
      env: withClaudeDiscovery,
    });
    const headers = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };
    const setupRes = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers,
      body: "{}",
    });
    expect(setupRes.ok, await setupRes.text()).toBe(true);
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("enforces real-server policy/auth/read-only/revocation/offline 0-side-effect guards, inherited provider/workflow/model/effort args, lifecycle, and run.done truth", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const headers = { authorization: `Bearer ${server.token}` };
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "C23 Board Repo", path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = (await created.json()) as { project: { id: string; path: string } };
    const afProjectId = "proj-c23-e2e";

    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            cards: [],
            runs: [],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    const refreshed = await page.request.post(`${server.url}/api/providers/claude/refresh-models`, {
      headers,
      data: {},
    });
    expect(refreshed.ok(), await refreshed.text()).toBe(true);

    const disablePatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: {
        providers: {
          disabled: ["claude", "codex"],
          agent: { provider: "auto" },
        },
      },
    });
    expect(disablePatch.ok(), await disablePatch.text()).toBe(true);

    const autoProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "auto" },
    });
    expect(autoProjPatch.ok(), await autoProjPatch.text()).toBe(true);

    await openProjectWorkTab(page, server, project.id);

    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-dialog")).toBeVisible();
    const providerSelect = page.getByTestId("af-task-provider-select");
    await expect(providerSelect).toHaveValue("agy");
    await expect(page.getByTestId("af-start-provider-blocked")).toHaveAttribute(
      "data-block-code",
      "unsupported_af_coding_provider",
    );
    await expect(page.getByTestId("af-start-provider-blocked")).toContainText(
      "자동 대체하지 않습니다",
    );
    await expect(page.getByTestId("af-start-dialog-submit")).toBeDisabled();

    await providerSelect.selectOption("claude");
    await expect(page.getByTestId("af-start-provider-blocked")).toHaveAttribute(
      "data-block-code",
      "provider_disabled",
    );
    await expect(page.getByTestId("af-start-dialog-submit")).toBeDisabled();

    const agyApiRes = await page.request.post(`${server.url}/api/af/start`, {
      headers,
      data: {
        project: afProjectId,
        title: "Agy direct call",
        task: "Should be refused by real af-desk-server",
        provider: "agy",
      },
    });
    expect(agyApiRes.status()).toBe(400);
    const agyApiJson = (await agyApiRes.json()) as { error?: { code?: string } };
    expect(agyApiJson.error?.code).toBe("unsupported_af_coding_provider");

    const disabledClaudeApiRes = await page.request.post(`${server.url}/api/af/start`, {
      headers,
      data: {
        project: afProjectId,
        title: "Disabled claude direct call",
        task: "Should be refused by real af-desk-server policy",
        provider: "claude",
      },
    });
    expect(disabledClaudeApiRes.ok()).toBe(false);
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const enablePatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { providers: { disabled: [] } },
    });
    expect(enablePatch.ok(), await enablePatch.text()).toBe(true);

    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.ok(), await pairRes.text()).toBe(true);
    const pairJson = (await pairRes.json()) as { code: string };
    expect(pairJson.code).toBeTruthy();

    const exchangeRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pairJson.code,
        scope: "mobile:readonly",
        deviceName: "c23-readonly-e2e",
      },
    });
    expect(exchangeRes.ok(), await exchangeRes.text()).toBe(true);
    const readonlySession = (await exchangeRes.json()) as {
      sessionId: string;
      sessionToken: string;
      scope: string;
      boundHost: string;
    };
    expect(readonlySession.scope).toBe("mobile:readonly");
    const readonlyBaseUrl = `http://${readonlySession.boundHost}`;
    const readonlyHeaders = {
      authorization: `Bearer ${readonlySession.sessionToken}`,
      "content-type": "application/json",
    };

    const readonlySnapRes = await fetch(`${readonlyBaseUrl}/api/snapshot`, {
      headers: readonlyHeaders,
    });
    expect(readonlySnapRes.status).toBe(200);

    const readonlyStartRes = await fetch(`${readonlyBaseUrl}/api/af/start`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({
        project: afProjectId,
        title: "Readonly start attempt",
        task: "Must be denied with 403",
        provider: "claude",
      }),
    });
    expect(readonlyStartRes.status).toBe(403);

    const readonlyResumeRes = await fetch(`${readonlyBaseUrl}/api/af/resume`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({ project: afProjectId, run: "0190a1b2-c3d4-7e5f-8a9b-000000000001" }),
    });
    expect(readonlyResumeRes.status).toBe(403);
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const revokeRes = await page.request.delete(
      `${server.url}/api/network/devices/${readonlySession.sessionId}`,
      { headers },
    );
    expect(revokeRes.ok(), await revokeRes.text()).toBe(true);

    const revokedStartRes = await fetch(`${readonlyBaseUrl}/api/af/start`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({
        project: afProjectId,
        title: "Revoked token start attempt",
        task: "Must be denied with 401",
        provider: "claude",
      }),
    });
    expect(revokedStartRes.status).toBe(401);

    const revokedResumeRes = await fetch(`${readonlyBaseUrl}/api/af/resume`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({ project: afProjectId, run: "0190a1b2-c3d4-7e5f-8a9b-000000000001" }),
    });
    expect(revokedResumeRes.status).toBe(401);
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const claudeProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "claude" },
    });
    expect(claudeProjPatch.ok(), await claudeProjPatch.text()).toBe(true);

    await page.goto(`${new URL(server.launchUrl).origin}/projects/${project.id}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-task-provider-select")).toHaveValue("claude");
    await page.getByTestId("af-start-flow-chip-bugfix").click();
    await expect(page.getByTestId("af-task-composition-select")).toHaveValue("bugfix");
    await page.getByTestId("af-task-model-select").selectOption(discoveredModel);
    await page.getByTestId("af-task-effort-select").selectOption("high");
    await expect(page.getByTestId("af-start-managed-notice")).toBeVisible();
    await page.getByTestId("af-task-title-input").fill("Claude inherited workflow model effort");
    await page
      .getByTestId("af-task-desc-input")
      .fill("Verify inherited claude provider with bugfix workflow, discovered model, and effort");

    const [claudeStartRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/start") && res.request().method() === "POST",
      ),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(claudeStartRes.ok(), await claudeStartRes.text()).toBe(true);
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();

    const claudeStartArgv = readExternalAfStubWriteCalls(server)
      .filter((call) => call.argv[0] === "start")
      .map((call) => call.argv);
    expect(claudeStartArgv).toHaveLength(1);
    expect(flagValue(claudeStartArgv[0] ?? [], "--provider")).toBe("claude");
    expect(flagValue(claudeStartArgv[0] ?? [], "--composition")).toBe("bugfix");
    expect(flagValue(claudeStartArgv[0] ?? [], "--model")).toBe(`worker=claude:${discoveredModel}`);
    expect(flagValue(claudeStartArgv[0] ?? [], "--effort")).toBe("worker=high");
    expect(claudeStartArgv[0]).toContain("--managed");

    const codexProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "codex" },
    });
    expect(codexProjPatch.ok(), await codexProjPatch.text()).toBe(true);

    await page.goto(`${new URL(server.launchUrl).origin}/projects/${project.id}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-task-provider-select")).toHaveValue("codex");
    await expect(page.getByTestId("af-start-codex-model-hidden")).toBeVisible();
    await page.getByTestId("af-task-title-input").fill("Codex inherited host worker");
    await page.getByTestId("af-task-desc-input").fill("Verify codex start without managed model");

    const [codexStartRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/start") && res.request().method() === "POST",
      ),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(codexStartRes.ok(), await codexStartRes.text()).toBe(true);
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();

    const startArgvs = readExternalAfStubWriteCalls(server)
      .filter((call) => call.argv[0] === "start")
      .map((call) => call.argv);
    expect(startArgvs).toHaveLength(2);
    expect(flagValue(startArgvs[1] ?? [], "--provider")).toBe("codex");
    expect(flagValue(startArgvs[1] ?? [], "--composition")).toBe("core-stage1");
    expect(startArgvs[1]).not.toContain("--managed");
    expect(startArgvs[1]).not.toContain("--model");

    const lifecycleRunId = "0190a1b2-c3d4-7e5f-8a9b-000000000001";
    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            cards: [
              {
                key: "card:c23-lifecycle",
                origin: "card:c23-lifecycle",
                title: "C23 pause resume offline abort run",
                provider: "codex",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "0190a1b2-c3d4-7e5f-8a9b-000000000010",
                run: lifecycleRunId,
                card_state: "WORKING",
              },
            ],
            runs: [
              {
                run: lifecycleRunId,
                desired: "live",
                intent_pending: false,
                origin: "card:c23-lifecycle",
                request_id: "0190a1b2-c3d4-7e5f-8a9b-000000000010",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", lifecycleRunId),
                card_state: "WORKING",
              },
            ],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    const lifecycleCard = page.getByTestId("af-card-card:c23-lifecycle");
    await expect(lifecycleCard.getByTestId("af-card-state")).toHaveText("WORKING");

    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/pause") && res.status() === 200),
      lifecycleCard.getByTestId("af-action-pause").click(),
    ]);
    await expect(lifecycleCard.getByTestId("af-card-state")).toHaveText("PAUSED");

    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/resume") && res.status() === 200),
      lifecycleCard.getByTestId("af-action-resume").click(),
    ]);
    await expect(lifecycleCard.getByTestId("af-card-state")).toHaveText("IDLE");

    const writesBeforeOffline = readExternalAfStubWriteCalls(server).length;
    await page.context().setOffline(true);
    const abortBtn = lifecycleCard.getByTestId("af-action-abort");
    const clickedOffline = await abortBtn
      .isEnabled()
      .then(async (enabled) => {
        if (!enabled) return false;
        await abortBtn.click();
        return true;
      })
      .catch(() => false);

    if (clickedOffline) {
      await expect(page.getByTestId("af-request-banner")).toHaveAttribute(
        "data-banner-state",
        "unknown",
      );
    } else {
      await expect(abortBtn).toBeDisabled();
    }
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(writesBeforeOffline);
    await expect(lifecycleCard.getByTestId("af-card-state")).toHaveText("IDLE");

    await page.context().setOffline(false);
    const retryBtn = page.getByTestId("af-request-banner-retry");
    if (await retryBtn.isVisible().catch(() => false)) {
      await Promise.all([
        page.waitForResponse(
          (res) => res.url().endsWith("/api/af/abort-run") && res.status() === 200,
        ),
        retryBtn.click(),
      ]);
    } else {
      await expect(abortBtn).toBeEnabled();
      await Promise.all([
        page.waitForResponse(
          (res) => res.url().endsWith("/api/af/abort-run") && res.status() === 200,
        ),
        abortBtn.click(),
      ]);
    }
    await expect(lifecycleCard.getByTestId("af-card-state")).toHaveText("CANCELLED");

    const allWriteCalls = readExternalAfStubWriteCalls(server);
    expect(allWriteCalls).toHaveLength(writesBeforeOffline + 1);
    expect(allWriteCalls).toContainEqual(
      expect.objectContaining({ argv: ["pause", "--run", lifecycleRunId], code: 0 }),
    );
    expect(allWriteCalls).toContainEqual(
      expect.objectContaining({ argv: ["resume", "--run", lifecycleRunId], code: 0 }),
    );
    expect(allWriteCalls.filter((call) => call.argv[0] === "abort")).toEqual([
      expect.objectContaining({ argv: ["abort", "--run", lifecycleRunId], code: 0, human: true }),
    ]);

    const prSha = "0123456789abcdef0123456789abcdef01234567";
    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            prs: [
              {
                run: "run-c23-pr-open",
                sha: prSha,
                url: "https://github.com/org/repo/pull/834",
                merged: false,
              },
            ],
            cards: [
              {
                key: "card:c23-self-report",
                origin: "card:c23-self-report",
                title: "Self-report DONE without run.done",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-1",
                run: "run-c23-truth",
                card_state: "DONE",
              },
              {
                key: "card:c23-ready-no-run",
                origin: "card:c23-ready-no-run",
                title: "READY_TO_MERGE with missing runs row",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-2",
                run: "run-c23-missing",
                card_state: "READY_TO_MERGE",
              },
              {
                key: "card:c23-pr-open-live",
                origin: "card:c23-pr-open-live",
                title: "PR_OPEN while desired=live",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-3",
                run: "run-c23-pr-open",
                card_state: "PR_OPEN",
              },
            ],
            runs: [
              {
                run: "run-c23-truth",
                desired: "live",
                intent_pending: false,
                origin: "card:c23-self-report",
                request_id: "req-c23-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-truth"),
                card_state: "DONE",
              },
              {
                run: "run-c23-pr-open",
                desired: "live",
                intent_pending: false,
                origin: "card:c23-pr-open-live",
                request_id: "req-c23-3",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-pr-open"),
                card_state: "PR_OPEN",
              },
            ],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    const truthCard = page.getByTestId("af-card-card:c23-self-report");
    await expect(truthCard).toBeVisible();
    await expect(truthCard).toHaveAttribute("data-run-done", "false");
    await expect(truthCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(truthCard.getByTestId("af-card-run-done-missing")).toBeVisible();
    await expect(truthCard.getByTestId("af-action-publish")).toHaveCount(0);

    const missingRunCard = page.getByTestId("af-card-card:c23-ready-no-run");
    await expect(missingRunCard).toHaveAttribute("data-run-done", "false");
    await expect(missingRunCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(missingRunCard.getByTestId("af-action-publish")).toHaveCount(0);

    const prOpenCard = page.getByTestId("af-card-card:c23-pr-open-live");
    await expect(prOpenCard).toHaveAttribute("data-run-done", "false");
    await expect(prOpenCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(prOpenCard.getByTestId("af-card-run-done-missing")).toContainText("PR_OPEN");
    await expect(prOpenCard.getByTestId("af-card-pr-link")).toHaveCount(0);
    await expect(prOpenCard.getByTestId("af-action-merge")).toHaveCount(0);

    await truthCard.getByTestId("af-card-select-run-run-c23-truth").click();
    const runPanel = page.getByTestId("af-run-panel");
    await expect(runPanel).toHaveAttribute("data-run-done", "false");
    await expect(runPanel.getByTestId("af-run-panel-state")).toHaveText("WORKING");
    await expect(runPanel.getByTestId("af-run-done-missing")).toBeVisible();

    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            prs: [
              {
                run: "run-c23-pr-open",
                sha: prSha,
                url: "https://github.com/org/repo/pull/834",
                merged: false,
              },
            ],
            cards: [
              {
                key: "card:c23-self-report",
                origin: "card:c23-self-report",
                title: "Self-report DONE without run.done",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-1",
                run: "run-c23-truth",
                card_state: "READY_TO_MERGE",
              },
              {
                key: "card:c23-pr-open-live",
                origin: "card:c23-pr-open-live",
                title: "PR_OPEN while desired=live",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-3",
                run: "run-c23-pr-open",
                card_state: "PR_OPEN",
              },
            ],
            runs: [
              {
                run: "run-c23-truth",
                desired: "done",
                intent_pending: false,
                origin: "card:c23-self-report",
                request_id: "req-c23-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-truth"),
                card_state: "READY_TO_MERGE",
              },
              {
                run: "run-c23-pr-open",
                desired: "done",
                intent_pending: false,
                origin: "card:c23-pr-open-live",
                request_id: "req-c23-3",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-pr-open"),
                card_state: "PR_OPEN",
              },
            ],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    await expect(truthCard).toHaveAttribute("data-run-done", "true");
    await expect(truthCard.getByTestId("af-card-state")).toHaveText("READY_TO_MERGE");
    await expect(truthCard.getByTestId("af-card-run-done-missing")).toHaveCount(0);
    await expect(truthCard.getByTestId("af-action-publish")).toBeVisible();
    await expect(runPanel).toHaveAttribute("data-run-done", "true");
    await expect(runPanel.getByTestId("af-run-panel-state")).toHaveText("READY_TO_MERGE");
    await expect(runPanel.getByTestId("af-run-done-missing")).toHaveCount(0);

    await expect(prOpenCard).toHaveAttribute("data-run-done", "true");
    await expect(prOpenCard.getByTestId("af-card-state")).toHaveText("PR_OPEN");
    await expect(prOpenCard.getByTestId("af-card-pr-link")).toBeVisible();
    await expect(prOpenCard.getByTestId("af-action-merge")).toBeVisible();

    expect(pageErrors).toEqual([]);
  });
});
