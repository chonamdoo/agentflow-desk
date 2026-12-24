import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const NEW_RELEASE = "0.7.14-aaaaaaaa";
const OLD_RELEASE = "0.7.13-bbbbbbbb";
const repoRoot = resolve(import.meta.dirname, "../../../..");
const serverBin =
  process.env.AFDESK_SERVER_BIN ||
  ["release", "debug"]
    .map((profile) => join(repoRoot, "server-rs/target", profile, "af-desk-server"))
    .find((candidate) => existsSync(candidate)) ||
  "";

let srv: E2eServer;
let recordFile = "";

function installRelease(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const root = join(base, "deployed");
  const release = join(root, "opt/afdesk/releases", NEW_RELEASE);
  const deployFolder = join(root, "var/lib/afdesk/deploy");
  mkdirSync(release, { recursive: true });
  mkdirSync(deployFolder, { recursive: true });
  copyFileSync(serverBin, join(release, "af-desk-server"));
  chmodSync(join(release, "af-desk-server"), 0o755);
  symlinkSync(release, join(root, "opt/afdesk/current"));
  recordFile = join(deployFolder, "record.json");
  return {
    ...env,
    AFDESK_SERVER_BIN: join(release, "af-desk-server"),
    AFDESK_SERVER_DEPLOYMENT_ROOT: root,
  };
}

function writeRecord(changes: Record<string, unknown>) {
  writeFileSync(
    recordFile,
    JSON.stringify({
      schema: 1,
      deployId: "20261223T010203Z-abcdef",
      kind: "deploy",
      startedFrom: "settled",
      phase: "settled",
      result: "confirmed",
      reason: null,
      verified: true,
      target: NEW_RELEASE,
      fallback: { release: OLD_RELEASE, fingerprint: "f".repeat(64), backup: null },
      dataVolumeSerial: "vol-secret-serial",
      startedAt: "2026-12-23T01:02:03Z",
      updatedAt: "2026-12-23T01:04:05Z",
      ...changes,
    }),
  );
}

async function openUpdates(page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  await page.request.post(`${server.url}/api/setup/complete`, { headers });
  const settings = await page.request.patch(`${server.url}/api/settings`, {
    headers,
    data: { appearance: { language: "ko" } },
  });
  expect(settings.ok()).toBe(true);
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/settings/updates`);
  await expect(page.getByTestId("web-update-card")).toBeVisible();
}

test.describe("server deployment result", () => {
  test.beforeAll(async () => {
    srv = await startE2eServer({ env: installRelease });
  });
  test.afterAll(async () => {
    await srv?.stop();
  });

  test("tells success, an automatic return, a halt and an unknown result apart", async ({
    page,
  }) => {
    const result = page.getByTestId("server-deployment-result");
    const reason = page.getByTestId("server-deployment-reason");
    writeRecord({});
    await openUpdates(page, srv);
    await expect(result).toHaveText("새 판이 실행 중");
    await expect(page.getByTestId("server-deployment-current")).toHaveText(NEW_RELEASE);
    await expect(page.getByTestId("server-deployment-previous")).toHaveText(OLD_RELEASE);
    await expect(reason).toHaveCount(0);

    writeRecord({
      result: "rolled_back",
      reason: "not_confirmed",
      verified: false,
      target: OLD_RELEASE,
      fallback: { release: NEW_RELEASE },
    });
    await page.reload();
    await expect(result).toHaveText("자동으로 되돌림 · 동작 확인 전");
    await expect(reason).toHaveText("새 판이 정상으로 뜨지 않았어요.");
    await expect(page.getByTestId("server-deployment-previous")).toHaveText("없음");

    writeRecord({ phase: "halted", result: null, reason: "db_changed", verified: false });
    await page.reload();
    await expect(result).toHaveText("사람 확인 필요");
    await expect(reason).toContainText("데이터베이스 구조가 바뀌어");

    writeFileSync(recordFile, "{broken");
    await page.reload();
    await expect(result).toHaveText("알 수 없음");

    writeRecord({ phase: "starting", result: null, verified: false });
    await page.reload();
    await expect(result).toHaveText("배포 중");
    writeRecord({});
    await expect(result).toHaveText("새 판이 실행 중", { timeout: 15_000 });

    const card = page.getByTestId("server-deployment");
    await expect(card.getByRole("button")).toHaveCount(0);
    for (const width of [320, 1280]) {
      await page.setViewportSize({ width, height: 800 });
      await expect(card).toBeVisible();
      expect(await card.evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);
    }
  });
});

test("the result stays hidden on a server that does not turn it on", async ({ page }) => {
  const plain = await startE2eServer();
  try {
    await openUpdates(page, plain);
    await expect(page.getByTestId("server-deployment")).toHaveCount(0);
  } finally {
    await plain.stop();
  }
});
