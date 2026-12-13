import { appendFileSync, existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

interface AfInvokerCallRecord {
  seq: number;
  kind: "read" | "write";
  argv: string[];
  exe: string;
  code: number;
  human: boolean;
}

function readAfCalls(server: E2eServer): AfInvokerCallRecord[] {
  const callsFile = join(server.home, "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf-8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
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

test.describe("C23 web board provider selection, start/pause/resume/abort, and run.done truth (#834)", () => {
  let server: E2eServer;

  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      useAfStub: true,
      env: (_base, env) => ({
        ...env,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
      }),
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

  test("blocks Agy-only start without substitution, runs Codex/Claude start->pause->resume->abort, and enforces run.done completion truth", async ({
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

    const disablePatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { providers: { disabled: ["claude", "codex"] } },
    });
    expect(disablePatch.ok(), await disablePatch.text()).toBe(true);

    const agyProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "agy" },
    });
    expect(agyProjPatch.ok(), await agyProjPatch.text()).toBe(true);

    await openProjectWorkTab(page, server, project.id);
    await page.getByTestId("af-action-new-task").click();

    const dialog = page.getByTestId("af-start-dialog");
    await expect(dialog).toBeVisible();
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
        task: "Should be refused by Rust",
        provider: "agy",
      },
    });
    expect(agyApiRes.status()).toBe(400);
    const agyApiJson = (await agyApiRes.json()) as { error?: { code?: string } };
    expect(agyApiJson.error?.code).toBe("unsupported_af_coding_provider");

    expect(readAfCalls(server).filter((call) => call.argv[0] === "start")).toHaveLength(0);

    const enablePatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { providers: { disabled: [] } },
    });
    expect(enablePatch.ok(), await enablePatch.text()).toBe(true);

    const codexProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "codex" },
    });
    expect(codexProjPatch.ok(), await codexProjPatch.text()).toBe(true);

    await page.goto(`${new URL(server.launchUrl).origin}/projects/${project.id}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-task-provider-select")).toHaveValue("codex");
    await expect(page.getByTestId("af-start-codex-model-hidden")).toBeVisible();

    await page.getByTestId("af-task-title-input").fill("Codex C23 lifecycle");
    await page.getByTestId("af-task-desc-input").fill("Verify start pause resume abort");
    const [codexStartRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/start") && res.request().method() === "POST",
      ),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(codexStartRes.ok(), await codexStartRes.text()).toBe(true);
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    const rawReceipt = (await codexStartRes.json()) as {
      origin?: string;
      run?: string;
      stdout?: string;
    };
    const parsedStdout = rawReceipt.stdout
      ? (JSON.parse(rawReceipt.stdout.trim().split("\n", 1)[0] ?? "{}") as {
          origin?: string;
          run?: string;
        })
      : {};
    const codexReceipt = {
      origin: rawReceipt.origin ?? parsedStdout.origin ?? "",
      run: rawReceipt.run ?? parsedStdout.run ?? "",
    };
    expect(codexReceipt.origin).toBeTruthy();
    expect(codexReceipt.run).toBeTruthy();

    const codexCard = page.getByTestId(`af-card-${codexReceipt.origin}`);
    await expect(codexCard.getByTestId("af-card-state")).toHaveText("WORKING");

    const startArgvs = readAfCalls(server)
      .filter((call) => call.argv[0] === "start")
      .map((call) => call.argv);
    expect(startArgvs).toHaveLength(1);
    expect(startArgvs[0]?.[startArgvs[0].indexOf("--provider") + 1]).toBe("codex");
    expect(startArgvs[0]).not.toContain("--managed");

    await page.getByTestId("af-action-new-task").click();
    await page.getByTestId("af-task-provider-select").selectOption("claude");
    await page.getByTestId("af-task-title-input").fill("Claude C23 start");
    await page.getByTestId("af-task-desc-input").fill("Verify claude provider arg");
    const [claudeStartRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/start") && res.request().method() === "POST",
      ),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(claudeStartRes.ok(), await claudeStartRes.text()).toBe(true);
    const claudeCalls = readAfCalls(server)
      .filter((call) => call.argv[0] === "start")
      .map((call) => call.argv);
    expect(claudeCalls).toHaveLength(2);
    expect(claudeCalls[1]?.[claudeCalls[1].indexOf("--provider") + 1]).toBe("claude");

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
                title: "C23 pause resume abort run",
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

    await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/abort-run") && res.status() === 200,
      ),
      lifecycleCard.getByTestId("af-action-abort").click(),
    ]);
    await expect(lifecycleCard.getByTestId("af-card-state")).toHaveText("CANCELLED");

    const allCalls = readAfCalls(server);
    expect(allCalls).toContainEqual(
      expect.objectContaining({ argv: ["pause", "--run", lifecycleRunId], code: 0 }),
    );
    expect(allCalls).toContainEqual(
      expect.objectContaining({ argv: ["resume", "--run", lifecycleRunId], code: 0 }),
    );
    expect(allCalls).toContainEqual(
      expect.objectContaining({ argv: ["abort", "--run", lifecycleRunId], code: 0, human: true }),
    );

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
                key: "card:c23-self-report",
                origin: "card:c23-self-report",
                title: "Self-report without run.done",
                provider: "claude",
                host: "e2e-host-id",
                request_id: "req-c23-1",
                run: "run-c23-truth",
                card_state: "DONE",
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
    await expect(truthCard.getByTestId("af-action-abort")).toBeVisible();

    await truthCard.getByTestId("af-card-select-run-run-c23-truth").click();
    const runPanel = page.getByTestId("af-run-panel");
    await expect(runPanel).toBeVisible();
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
            cards: [
              {
                key: "card:c23-self-report",
                origin: "card:c23-self-report",
                title: "Self-report without run.done",
                provider: "claude",
                host: "e2e-host-id",
                request_id: "req-c23-1",
                run: "run-c23-truth",
                card_state: "READY_TO_MERGE",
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

    expect(pageErrors).toEqual([]);
  });
});
