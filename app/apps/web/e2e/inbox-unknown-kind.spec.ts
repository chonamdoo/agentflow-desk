import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const FUTURE_TITLE = "Something this version has no name for";

for (const { width, height } of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
]) {
  test(`an inbox kind and notify this version does not know keep everything else at ${width}px`, async ({
    page,
  }, info) => {
    const server = await startE2eServer({ useAfStub: true });
    try {
      const headers = { authorization: `Bearer ${server.token}` };
      const post = async (path: string, data: unknown) => {
        const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
        expect(response.ok(), await response.text()).toBe(true);
        return response.json();
      };
      await post("/setup/complete", {});
      const path = join(server.userHome, "busy-shop");
      mkdirSync(path);
      const { project } = await post("/projects", {
        source: { type: "local", path },
        projectMode: "coding",
      });

      const write = (run: (db: DatabaseSync) => void) => {
        const db = new DatabaseSync(join(server.home, "agentflow.db"));
        try {
          db.exec("PRAGMA busy_timeout = 5000");
          run(db);
        } finally {
          db.close();
        }
      };
      const at = new Date().toISOString();
      const addItem = (id: string, kind: string, notify: string, title: string, status = "open") =>
        write((db) =>
          db
            .prepare(
              "INSERT INTO inbox_items (id, kind, notify, status, title, body, project_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .run(id, kind, notify, status, title, `Details of ${id}`, project.id, at, at),
        );
      write((db) =>
        db
          .prepare(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES ('chat-1', ?, 'agent', '{\"kind\":\"user\"}', 'Fix the cart', 'Fix the cart', 'task:cart', ?, 'claude', 'auto', 'idle', ?, ?, ?)",
          )
          .run(
            project.id,
            JSON.stringify({ projectId: project.id, write: true, paths: [] }),
            path,
            at,
            at,
          ),
      );
      addItem("known-1", "message", "needs_you", "Build finished");
      addItem("future-1", "future_kind", "future_notify", FUTURE_TITLE);

      const snapshot = await page.request.get(`${server.url}/api/snapshot`, { headers });
      expect((await snapshot.json()).inbox).toContainEqual(
        expect.objectContaining({ id: "future-1", kind: "future_kind", notify: "future_notify" }),
      );

      await page.setViewportSize({ width, height });
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/inbox`);
      const known = page.locator("#inbox-item-known-1");
      const future = page.locator("#inbox-item-future-1");
      await expect(known.getByText("Build finished")).toBeVisible();
      await expect(known.getByText("busy-shop")).toBeVisible();
      await expect(future.getByText(FUTURE_TITLE)).toBeVisible();
      await expect(future.getByText("Details of future-1")).toBeVisible();
      await expect(page.getByText(/^(지금 정할 것|Decide now) 2$/)).toBeVisible();
      await expect(page.getByText("future_kind")).toHaveCount(0);
      await page.screenshot({ path: info.outputPath(`inbox-${width}.png`), fullPage: true });

      const arrived = "Arrived while the page was open";
      addItem("future-2", "future_kind", "future_notify", arrived, "dismissed");
      await post("/inbox/restore", { ids: ["future-2"] });
      const live = page.locator("#inbox-item-future-2");
      await expect(live.getByText(arrived)).toBeVisible();
      await expect(page.getByText(/^(지금 정할 것|Decide now) 3$/)).toBeVisible();
      await expect(known).toBeVisible();

      await future.getByRole("button", { name: "Dismiss", exact: true }).click();
      await expect(page.getByText(/^(지금 정할 것|Decide now) 2$/)).toBeVisible();
      const listed = await page.request.get(`${server.url}/api/inbox/future-1`, { headers });
      expect(await listed.json()).toMatchObject({ id: "future-1", status: "dismissed" });

      await page.goto(`${server.url}/projects/${project.id}?tab=work`);
      await expect(page.getByRole("heading", { name: "busy-shop" }).first()).toBeVisible();
      await expect(
        page
          .getByTestId("project-section-conversations")
          .getByRole("link", { name: "Fix the cart" }),
      ).toBeVisible();
    } finally {
      await server.stop();
    }
  });
}
