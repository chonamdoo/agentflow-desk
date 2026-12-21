import { appendFileSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

function seedBoard(server: E2eServer, snapshot: Record<string, unknown>) {
  const tmp = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmp, JSON.stringify(snapshot));
  renameSync(tmp, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

test("MobileDeviceInspector renders enabled UI in project QA tab, surfaces baseline_not_found via UI click, and enforces iOS not_built", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const binDir = join(base, "fake-mobile-bin");
      mkdirSync(binDir, { recursive: true });
      const adbScript = `#!/bin/sh
if [ "$1" = "devices" ]; then
  printf "List of devices attached\\nemulator-5554\\tdevice product:sdk_gphone model:Pixel_7\\n"
  exit 0
fi
exit 0
`;
      writeFileSync(join(binDir, "adb"), adbScript, { mode: 0o755 });
      return {
        ...env,
        PATH: `${binDir}:${env.PATH ?? ""}`,
      };
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const addProj = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(addProj.ok()).toBe(true);
    const project = ((await addProj.json()) as { project: { id: string; path: string } }).project;

    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: project.id,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            cards: [
              {
                key: "card:qa-inspector-card",
                origin: "card:qa-inspector-card",
                title: "Mobile inspector E2E card",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-qa-1",
                run: "run-qa-inspector-1",
                card_state: "PR_OPEN",
              },
            ],
            runs: [
              {
                run: "run-qa-inspector-1",
                desired: "done",
                intent_pending: false,
                origin: "card:qa-inspector-card",
                request_id: "req-qa-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-qa-inspector-1"),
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

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);

    await page.getByTestId("af-card-select-run-run-qa-inspector-1").click();
    const runPanel = page.getByTestId("af-run-panel");
    await expect(runPanel).toBeVisible();
    await runPanel.getByTestId("af-run-tab-qa").click();

    const inspector = runPanel.getByTestId("mobile-device-inspector");
    await expect(inspector).toBeVisible();
    await expect(inspector.getByTestId("mobile-inspector-capability-blocked")).toHaveCount(0);

    const deviceSelect = inspector.getByTestId("mobile-inspector-device-select");
    await expect(deviceSelect).toBeVisible();
    await deviceSelect.selectOption("android:emulator-5554");

    await inspector.getByTestId("mobile-inspector-compare-btn").click();
    await expect(inspector.getByTestId("mobile-inspector-error")).toContainText(
      "baseline_not_found",
    );

    const iosHierarchy = await page.request.get(
      `${server.url}/api/qa/mobile/devices/ios/sim-e2e-1/hierarchy`,
      { headers },
    );
    expect(iosHierarchy.status()).toBe(501);
    expect((await iosHierarchy.json()).error).toMatchObject({
      code: "capability_unavailable",
      capability: "qa.ios_simulator_input",
      reason: "not_built",
    });

    const iosCompare = await page.request.post(
      `${server.url}/api/qa/mobile/devices/ios/sim-e2e-1/compare`,
      { headers, data: {} },
    );
    expect(iosCompare.status()).toBe(501);

    const iosFramestats = await page.request.get(
      `${server.url}/api/qa/mobile/devices/ios/sim-e2e-1/framestats/com.example.app`,
      { headers },
    );
    expect(iosFramestats.status()).toBe(501);
  } finally {
    await server.stop();
  }
});
