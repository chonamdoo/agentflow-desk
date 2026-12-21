import { appendFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("real server CL-27l probe-all, sync-cli, local QA sessions/devices UI, and personal actions", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);

    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = (await created.json()) as { project: { id: string } };
    const projectId = project.id;

    const tmpBoard = join(server.afStateDir, "board.seed.json");
    writeFileSync(
      tmpBoard,
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id: projectId,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: {
              prs: [],
              cards: [
                {
                  key: "card:wave3-qa-1",
                  origin: "card:wave3-qa-1",
                  title: "QA Parity Run",
                  provider: "claude",
                  host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                  request_id: "req-wave3-qa-1",
                  run: "run-qa-1",
                  card_state: "READY_TO_MERGE",
                },
              ],
              runs: [
                {
                  run: "run-qa-1",
                  desired: "done",
                  intent_pending: false,
                  origin: "card:wave3-qa-1",
                  request_id: "req-wave3-qa-1",
                  attempt: { task: "t1", n: 1 },
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                  worktree: server.repo,
                  card_state: "READY_TO_MERGE",
                },
              ],
              requests: [],
              scope: { grade: "A", root: server.repo },
              control: { hold: null },
            },
          },
        ],
      }),
    );
    renameSync(tmpBoard, join(server.afStateDir, "board.json"));
    appendFileSync(join(server.afStateDir, "events.log"), '{"event":"fixture_seeded"}\n');

    await page.goto(server.launchUrl);

    await page.goto(`${server.url}/settings/providers`);
    const probeResponse = page.waitForResponse(
      (r) =>
        r.url().includes("/api/provider-accounts/probe-all") && r.request().method() === "POST",
    );
    await page.getByTestId("probe-all-provider-accounts-btn").click();
    const probeRes = await probeResponse;
    expect(probeRes.ok(), await probeRes.text()).toBe(true);
    await expect(page.getByTestId("probe-all-provider-accounts-summary")).toBeVisible();

    await page.goto(`${server.url}/agents`);
    const syncResponse = page.waitForResponse(
      (r) => r.url().includes("/api/agent-config/sync-cli") && r.request().method() === "POST",
    );
    await page.getByTestId("agent-config-sync-cli-btn").click();
    await page.getByTestId("agent-config-sync-cli-confirm-btn").click();
    const syncRes = await syncResponse;
    expect(syncRes.status(), await syncRes.text()).toBe(200);
    await expect(page.getByTestId("agent-config-sync-cli-outcomes")).toBeVisible();

    await page.goto(`${server.url}/projects/${projectId}?tab=work`);
    await page.getByTestId("af-card-select-run-run-qa-1").click();

    const browserSessionsReq = page.waitForResponse(
      (r) => r.url().includes("/api/qa/browser/sessions") && r.request().method() === "GET",
    );
    const mobileDevicesReq = page.waitForResponse(
      (r) => r.url().includes("/api/qa/mobile/devices") && r.request().method() === "GET",
    );
    await page.getByTestId("af-run-tab-qa").click();
    const [sessionsRes, devicesRes] = await Promise.all([browserSessionsReq, mobileDevicesReq]);
    expect(sessionsRes.ok(), await sessionsRes.text()).toBe(true);
    expect(devicesRes.ok(), await devicesRes.text()).toBe(true);
    await expect(page.getByTestId("qa-local-sessions-panel")).toBeVisible();

    const snapResp = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapResp.ok(), await snapResp.text()).toBe(true);
    const snapJson = (await snapResp.json()) as {
      capabilities?: { items?: Record<string, { state?: string }> };
    };
    const actionAvailable =
      snapJson.capabilities?.items?.["personal_assist.action"]?.state === "available";

    await page.goto(`${server.url}/channels`);
    await expect(page.getByTestId("personal-manager")).toBeVisible();
    await expect(
      page.getByTestId(actionAvailable ? "personal-actions-panel" : "personal-actions-unavailable"),
    ).toBeVisible();
  } finally {
    await server.stop();
  }
});
