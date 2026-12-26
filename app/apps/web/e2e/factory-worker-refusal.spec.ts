import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import type { E2eServer } from "./support/server";

const unseen = "provider-from-the-future";
const requestId = "0190a1b2-c3d4-7e5f-8a9b-000000000007";

let server: E2eServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startFactoryServer();
});

test.afterAll(async () => {
  await server?.stop();
});

test("shows why the factory starts nothing with a provider it cannot use, and clears it", async ({
  page,
}, testInfo) => {
  const { id } = await openFactoryProject(server, page);
  const headers = { authorization: `Bearer ${server.token}` };
  const api = `${server.url}/api/projects/${id}`;

  const send = async (method: "PUT" | "PATCH" | "POST", url: string, data: object) => {
    const res = await page.request.fetch(url, { method, headers, data });
    expect(res.ok(), await res.text()).toBe(true);
  };
  const factory = async () => (await page.request.get(`${api}/factory`, { headers })).json();
  const openNotices = async () => {
    const res = await page.request.get(`${server.url}/api/inbox?status=open&projectId=${id}`, {
      headers,
    });
    return ((await res.json()) as { id: string }[]).filter((item) =>
      item.id.startsWith("factory:"),
    );
  };

  await send("PATCH", api, { defaultProvider: unseen });
  await send("PUT", `${api}/vision`, { vision: "# Vision\n- Say why nothing starts\n" });
  await send("PUT", `${api}/autonomy`, {
    mode: "software_factory",
    limits: { dailyBudgetUsd: 25 },
  });
  const item = {
    id: "item-refused",
    issue: {
      repo: "codeden-e2e/factory-demo",
      number: 7,
      title: "Waiting work",
      author: "owner",
      labels: [],
      created_at: 1_764_892_800,
    },
    work_type: "bug",
    trust: "trusted",
    last_request_id: requestId,
    data: { stage: "queued", request_id: requestId },
  };
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  db.prepare(
    "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) VALUES (?, ?, 'queued', ?, ?, ?, ?)",
  ).run(
    item.id,
    id,
    "issue:codeden-e2e/factory-demo#7",
    JSON.stringify(item),
    "2026-12-22T00:00:00Z",
    "2026-12-22T00:00:00Z",
  );
  db.close();

  await send("POST", `${api}/factory/tick`, {});
  await expect.poll(async () => (await factory()).workerRefusal?.code).toBe("unknown_provider");
  const refused = await factory();
  expect(refused.workerRefusal.provider).toBe(unseen);
  expect(refused.items[0].stage).toBe("queued");
  expect(await openNotices()).toHaveLength(1);

  await page.goto(`${server.url}/projects/${id}?tab=work`);
  await expect(page.getByTestId("factory-worker-refusal")).toContainText(
    refused.workerRefusal.message,
  );
  await page.screenshot({ path: testInfo.outputPath("panel.png") });
  await page.goto(`${server.url}/projects/${id}/factory/view`);
  await expect(page.getByTestId("factory-view-worker-refusal")).toContainText(unseen);
  await page.screenshot({ path: testInfo.outputPath("view.png") });
  await page.goto(`${server.url}/inbox`);
  await expect(page.getByText(refused.workerRefusal.message).first()).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("inbox.png") });

  await send("PATCH", api, { defaultProvider: null });
  await send("POST", `${api}/factory/tick`, {});
  await expect.poll(async () => (await factory()).workerRefusal).toBeNull();
  await expect.poll(async () => (await factory()).items[0].stage).toBe("building");
  await expect.poll(openNotices).toHaveLength(0);
  await page.goto(`${server.url}/projects/${id}?tab=work`);
  await expect(page.getByTestId("factory-panel")).toBeVisible();
  await expect(page.getByTestId("factory-worker-refusal")).toHaveCount(0);
});
