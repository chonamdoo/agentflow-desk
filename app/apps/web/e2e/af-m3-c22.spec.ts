import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

let server: E2eServer;
let repoB: string;

interface AfInvokerCallRecord {
  seq: number;
  kind: "read" | "write";
  argv: string[];
  exe: string;
  code: number;
  human: boolean;
}

const readAfCalls = (): AfInvokerCallRecord[] => {
  const callsFile = join(server.home, "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf-8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
};

const seedE2eSnapshot = (snapshot: Record<string, unknown>) => {
  const seededBoard = join(server.afStateDir, "board.seed.json");
  writeFileSync(seededBoard, JSON.stringify(snapshot));
  renameSync(seededBoard, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
};

const expectHumanCall = async (argv: string[]) => {
  await expect
    .poll(readAfCalls)
    .toContainEqual(expect.objectContaining({ argv, code: 0, human: true, exe: server.afBin }));
};

const openPage = async (page: Page, path: string) => {
  await page.goto(server.launchUrl);
  const origin = new URL(server.launchUrl).origin;
  if (path !== "/") {
    await page.goto(`${origin}${path}`);
  }
};

test.describe("M3 C22 UI: global hold and multi-project badges", () => {
  test.beforeAll(async () => {
    server = await startE2eServer({ useAfStub: true });
    const repoBParent = join(server.home, "..", "repo-b-parent");
    mkdirSync(repoBParent, { recursive: true });
    repoB = makeTempRepo(repoBParent);
    const res = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: "{}",
    });
    expect(res.ok).toBe(true);
  });
  test.afterAll(async () => {
    await server?.stop();
  });

  test("전체 일시정지 → 해제", async ({ page }) => {
    const repoA = server.repo;

    seedE2eSnapshot({
      schema: "af-board/1",
      state_root: server.afStateDir,
      global: { hold: null },
      projects: [
        {
          id: "proj-alpha",
          path: repoA,
          kit: {
            version: "0.2.0",
            digest: "sha-a",
            capabilities: ["run"],
            differs_from_machine: false,
          },
          board: {
            cards: [
              {
                key: "card:alpha-1",
                origin: "card:alpha-1",
                title: "Alpha live task",
                provider: "claude",
                host: "e2e-host-id",
                request_id: "req-a1",
                run: "run-alpha-1",
                card_state: "WORKING",
              },
            ],
            runs: [
              {
                run: "run-alpha-1",
                desired: "live",
                worktree: join(repoA, "wt", "run-alpha-1"),
                intent_pending: false,
                origin: "card:alpha-1",
                request_id: "req-a1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "WORKING",
              },
            ],
            scope: { grade: "A", root: repoA },
            control: { hold: null },
          },
        },
        {
          id: "proj-beta",
          path: repoB,
          kit: {
            version: "0.2.0",
            digest: "sha-b",
            capabilities: ["run"],
            differs_from_machine: false,
          },
          board: {
            cards: [
              {
                key: "card:beta-1",
                origin: "card:beta-1",
                title: "Beta live task",
                provider: "codex",
                host: "e2e-host-id",
                request_id: "req-b1",
                run: "run-beta-1",
                card_state: "WORKING",
              },
            ],
            runs: [
              {
                run: "run-beta-1",
                desired: "live",
                worktree: join(repoB, "wt", "run-beta-1"),
                intent_pending: false,
                origin: "card:beta-1",
                request_id: "req-b1",
                attempt: { task: "t2", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "WORKING",
              },
            ],
            scope: { grade: "A", root: repoB },
            control: { hold: null },
          },
        },
      ],
    });

    await openPage(page, "/");

    await expect(page.getByTestId("sidebar-inbox")).toBeVisible();
    const stopTrigger = page.getByTestId("statusbar-stop-trigger");
    await expect(stopTrigger).not.toHaveAttribute("data-idle", "true");
    await stopTrigger.click();
    await page.getByTestId("af-global-hold-pause").click();
    await expectHumanCall(["hold", "--global", "--pause"]);

    await expect(page.getByTestId("af-global-hold-banner")).toBeVisible();
    await expect(page.getByTestId("af-global-hold-banner")).toContainText(
      "전체 자동 작업 잠김 (멈춤)",
    );

    await page.getByTestId("af-global-hold-clear").click();
    await expectHumanCall(["hold", "--global", "--clear"]);
    await expect(page.getByTestId("af-global-hold-banner")).toHaveCount(0);
  });
});
