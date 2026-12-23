import { expect, test } from "@playwright/test";
import { startWorkTasksServer } from "./support/work-tasks-server";

for (const registered of [false, true]) {
  const kind = registered ? "registered with AgentFlow" : "added as a folder";
  test(`open work is stopped before a project ${kind} goes away`, async ({ page }, info) => {
    test.setTimeout(120_000);
    page.setDefaultTimeout(15_000);
    const server = await startWorkTasksServer();
    try {
      const headers = { authorization: `Bearer ${server.token}` };
      const api = async (method: string, path: string, data?: unknown) => {
        const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
        expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
        return res.json();
      };
      await api("POST", "/setup/complete", {});
      await api("PATCH", "/settings", {
        sessions: { pmWorkTasks: true },
        appearance: { language: "ko" },
      });
      const added = await api("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      const projectId: string = registered
        ? (await api("POST", "/af/project-add", { path: server.repo })).registration.project.id
        : added.project.id;
      await expect
        .poll(async () => (await api("GET", "/projects")).map((entry: { id: string }) => entry.id))
        .toContain(projectId);
      const { session: pm } = await api("POST", `/orchestration/projects/${projectId}/pm`, {
        provider: "claude",
      });
      const task = async (ref: string) =>
        (await api("GET", `/sessions/${pm.id}/work-tasks`)).tasks.find(
          (entry: { ref: string }) => entry.ref === ref,
        );
      const state = async (ref: string) => {
        const { status, reason } = await task(ref);
        return [status, reason];
      };
      const changes: unknown[] = [];
      page.on("request", (request) => {
        const { pathname } = new URL(request.url());
        if (
          pathname === "/api/af/project-remove" ||
          pathname.endsWith("/archive") ||
          (request.method() === "DELETE" && pathname === `/api/projects/${projectId}`)
        ) {
          changes.push([pathname, request.postDataJSON()]);
        }
      });

      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/projects/${projectId}/pm`);
      const box = page.getByRole("combobox", { name: "메시지" });
      await box.fill("/swarm 봄밤 낭독회 모집");
      await box.press("Enter");
      await page.getByTestId("swarm-batch-approve").click({ timeout: 30_000 });
      await expect
        .poll(() => state("poster"), { timeout: 30_000 })
        .toEqual(["needs_review", "result"]);
      await expect
        .poll(() => state("survey"), { timeout: 30_000 })
        .toEqual(["needs_review", "question"]);

      const poster = await task("poster");
      await page.goto(`${server.url}/sessions/${poster.sessionId}`);
      await page.locator("main").getByRole("button", { name: "더보기", exact: true }).click();
      await page.getByRole("menuitem", { name: "세션 보관" }).click();
      const own = page.getByRole("alertdialog", { name: "이 작업은 아직 끝나지 않았어요" });
      await expect(own.getByRole("listitem")).toHaveCount(1);
      await page.screenshot({ path: info.outputPath("session.png"), animations: "disabled" });
      await own.getByRole("button", { name: "작업을 멈추고 보관하기" }).click();
      await expect(page.getByText("작업을 멈추고 세션을 보관했어요.")).toBeVisible();
      const { session } = await api("GET", `/sessions/${poster.sessionId}`);
      expect(session.archivedAt).not.toBeNull();
      expect(changes.splice(0)).toEqual([
        [`/api/sessions/${poster.sessionId}/archive`, { force: false }],
        [`/api/sessions/${poster.sessionId}/archive`, { force: false, workTasks: "stop" }],
      ]);
      expect(await state("poster")).toEqual(["needs_review", "result"]);
      expect(await state("survey")).toEqual(["needs_review", "question"]);

      await api("POST", `/sessions/${pm.id}/archive`, { workTasks: "keep" });
      await page.goto(server.url);
      const all = page.getByRole("alertdialog", { name: /이 프로젝트에 끝나지 않은 작업이 \d개/ });
      const remove = async () => {
        await page.locator(`div[data-project-id="${projectId}"]`).hover();
        await page.getByTestId(`sidebar-project-delete-${projectId}`).click();
        await page.getByTestId(`archive-project-confirm-${projectId}`).click();
      };
      await page.setViewportSize({ width: 390, height: 844 });
      await page.getByTestId("mobile-nav-button").click();
      await remove();
      await expect(
        all.getByRole("button", { name: "모두 멈추고 프로젝트 제거하기" }),
      ).toBeInViewport({ ratio: 1 });
      await page.screenshot({
        path: info.outputPath("project-narrow.png"),
        animations: "disabled",
      });
      await all.getByRole("button", { name: "취소" }).click();
      expect(changes.splice(0)).toHaveLength(1);
      await page.setViewportSize({ width: 1280, height: 720 });
      await remove();
      await expect(all.getByRole("listitem").first()).toContainText("보관한 대화의 작업");
      await page.screenshot({ path: info.outputPath("project.png"), animations: "disabled" });
      expect(await state("survey")).toEqual(["needs_review", "question"]);
      await all.getByRole("button", { name: "모두 멈추고 프로젝트 제거하기" }).click();
      await expect(page.getByText("프로젝트를 목록에서 뺐어요.")).toBeVisible();
      await expect(page.locator(`div[data-project-id="${projectId}"]`)).toHaveCount(0);
      expect(await state("survey")).toEqual(["needs_review", "question"]);
      const left: { id: string }[] = await api("GET", "/projects");
      expect(left.map((project) => project.id)).not.toContain(projectId);
      expect(changes).toEqual(
        registered
          ? [
              ["/api/af/project-remove", { id: projectId }],
              ["/api/af/project-remove", { id: projectId, workTasks: "stop" }],
            ]
          : [
              [`/api/projects/${projectId}`, null],
              [`/api/projects/${projectId}`, { workTasks: "stop" }],
            ],
      );
    } finally {
      await server.stop();
    }
  });
}
