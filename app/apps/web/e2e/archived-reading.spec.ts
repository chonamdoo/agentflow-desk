import { expect, test } from "@playwright/test";
import { startWorkTasksServer } from "./support/work-tasks-server";

test("an archived chat is read-only, comes back when asked, and keeps the work left behind", async ({
  page,
}, info) => {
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
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const pmPath = `/orchestration/projects/${project.id}/pm`;
    const { session: pm } = await api("POST", pmPath, { provider: "claude" });
    const state = async (ref: string) => {
      const { tasks } = await api("GET", `/sessions/${pm.id}/work-tasks`);
      const task = tasks.find((entry: { ref: string }) => entry.ref === ref);
      return [task.status, task.reason];
    };
    const chat = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "회의록 정리",
      workKey: "task:archived-reading",
    });
    const archived = async (id: string) =>
      (await api("GET", `/sessions/${id}`)).session.archivedAt !== null;
    const notice = page.getByTestId("archived-notice");
    const message = page.getByRole("combobox", { name: "메시지" });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    await message.fill("/swarm 봄밤 낭독회 모집");
    await message.press("Enter");
    await page.getByTestId("swarm-batch-approve").click({ timeout: 30_000 });
    await expect
      .poll(() => state("survey"), { timeout: 30_000 })
      .toEqual(["needs_review", "question"]);

    await expect
      .poll(async () => (await api("GET", `/sessions/${chat.sessionId}`)).session.status)
      .not.toBe("running");
    await api("POST", `/sessions/${chat.sessionId}/archive`, {});
    await api("POST", `/sessions/${pm.id}/archive`, { workTasks: "keep" });

    await page.goto(`${server.url}/projects/${project.id}?tab=work&archived=true`);
    await expect(page.getByRole("link", { name: /열기$/ })).toHaveCount(2);
    await expect(page.getByRole("button", { name: /보관 해제$/ })).toHaveCount(1);
    await page.screenshot({ path: info.outputPath("list.png") });
    await page.setViewportSize({ width: 390, height: 844 });
    const restore = page.getByRole("button", { name: "회의록 정리 보관 해제" });
    await restore.scrollIntoViewIfNeeded();
    await expect(restore).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("link", { name: "회의록 정리 열기" })).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: info.outputPath("list-narrow.png") });
    await page.setViewportSize({ width: 1280, height: 720 });

    await page.getByRole("link", { name: "회의록 정리 열기" }).click();
    await expect(notice).toContainText("이어서 쓰려면 보관을 해제하세요.");
    await expect(message).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("chat.png") });
    await notice.getByRole("button", { name: "보관 해제" }).click();
    await expect(page.getByText("회의록 정리 대화를 되돌렸어요.")).toBeVisible();
    await expect(message).toBeVisible();
    expect(await archived(chat.sessionId)).toBe(false);

    await page.goto(`${server.url}/sessions/${pm.id}`);
    await expect(notice).toContainText("보관한 대화라 읽기만 할 수 있어요.");
    await expect(message).toHaveCount(0);
    await expect(page.getByTestId("work-requests")).toBeVisible();
    await page.screenshot({ path: info.outputPath("pm.png") });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByTestId("work-strip")).toBeVisible();
    await page.screenshot({ path: info.outputPath("pm-narrow.png") });
    await page.setViewportSize({ width: 1280, height: 720 });
    await notice.getByRole("link", { name: "지금 PM 대화 열기" }).click();
    await expect(page).toHaveURL(new RegExp(`/projects/${project.id}/pm$`));
    await expect(notice).toHaveCount(0);
    expect(await archived(pm.id)).toBe(true);
  } finally {
    await server.stop();
  }
});

test("a message sent just after another window archived the chat is kept", async ({
  page,
}, info) => {
  const server = await startWorkTasksServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "회의록 정리",
      workKey: "task:archived-elsewhere",
    });
    let quiet = false;
    await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
      const upstream = socket.connectToServer();
      upstream.onMessage((message) => {
        if (!quiet) socket.send(message);
      });
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);
    const message = page.getByRole("combobox", { name: "메시지" });
    await expect(message).toBeEnabled();
    quiet = true;
    await api("POST", `/sessions/${sessionId}/archive`, {});
    await message.fill("아직 안 보낸 글");
    const answered = page.waitForResponse(`**/api/sessions/${sessionId}/messages`);
    await page.getByRole("button", { name: "전송", exact: true }).click();
    const refused = await answered;
    expect(refused.status()).toBe(409);
    expect((await refused.json()).error.code).toBe("session_archived");
    const notice = page.getByTestId("archived-notice");
    await expect(notice).toContainText("쓰던 글이 남아 있어요.");
    await expect(message).toHaveCount(0);
    await expect(page.getByText("그사이 보관된 대화예요.")).toBeVisible();
    await page.screenshot({ path: info.outputPath("refused.png") });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(notice.getByRole("button", { name: "쓰던 글 복사" })).toBeInViewport({ ratio: 1 });
    await expect(notice.getByRole("button", { name: "보관 해제" })).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: info.outputPath("refused-narrow.png"), animations: "disabled" });
    quiet = false;
    await notice.getByRole("button", { name: "보관 해제" }).click();
    await expect(message).toHaveValue("아직 안 보낸 글");
    expect((await api("GET", `/sessions/${sessionId}`)).turns).toHaveLength(0);
  } finally {
    await server.stop();
  }
});

test("a message to a PM chat that was just archived is followed to the current PM chat", async ({
  page,
}, info) => {
  const server = await startWorkTasksServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { session: pm } = await api("POST", `/orchestration/projects/${project.id}/pm`, {
      provider: "claude",
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${pm.id}`);
    const message = page.getByRole("combobox", { name: "메시지" });
    await expect(message).toBeEnabled();
    await page.route("**/pm/messages", async (route) => {
      await api("POST", `/sessions/${pm.id}/archive`, {});
      await expect(page.getByTestId("archived-notice")).toBeVisible();
      await route.continue();
    });
    await message.fill("낭독회 날짜를 알려 줘");
    const answered = page.waitForResponse("**/pm/messages");
    await page.getByRole("button", { name: "전송", exact: true }).click();
    const { sessionId } = await (await answered).json();
    expect(sessionId).not.toBe(pm.id);
    await expect(page).toHaveURL(new RegExp(`/projects/${project.id}/pm$`));
    await expect(page.getByText("이전 PM 대화가 보관돼서 지금 PM 대화로 보냈어요.")).toBeVisible();
    const transcript = page.getByRole("main");
    await expect(transcript.getByText("낭독회 날짜를 알려 줘")).toBeVisible();
    await expect(transcript.getByText("네, 했어요.")).toBeVisible();
    await expect(message).toHaveValue("");
    await expect(page.getByTestId("archived-notice")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("moved.png") });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: info.outputPath("moved-narrow.png"), animations: "disabled" });
    expect((await api("GET", `/sessions/${pm.id}`)).turns).toHaveLength(0);
  } finally {
    await server.stop();
  }
});

test("a message to a main chat that was just archived is followed home", async ({ page }, info) => {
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
      appearance: { language: "ko" },
      providers: { orchestrator: { provider: "claude" } },
    });
    const { sessionId: before } = await api("POST", "/orchestration/orchestrator/messages", {
      content: "안녕",
    });
    await expect
      .poll(async () => (await api("GET", `/sessions/${before}`)).session.status)
      .not.toBe("running");
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${before}`);
    const message = page.getByRole("combobox", { name: "메시지" });
    await expect(message).toBeEnabled();
    await page.route("**/orchestrator/messages", async (route) => {
      await api("POST", `/sessions/${before}/archive`, {});
      await expect(page.getByTestId("archived-notice")).toBeVisible();
      await route.continue();
    });
    await message.fill("오늘 할 일을 알려 줘");
    const answered = page.waitForResponse("**/orchestrator/messages");
    await page.getByRole("button", { name: "전송", exact: true }).click();
    const { sessionId } = await (await answered).json();
    expect(sessionId).not.toBe(before);
    await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expect(page.getByText("이전 대화가 보관돼서 지금 대화로 보냈어요.")).toBeVisible();
    await expect(page.getByRole("main").getByText("오늘 할 일을 알려 줘")).toBeVisible();
    await expect(page.getByTestId("archived-notice")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("moved-home.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({
      path: info.outputPath("moved-home-narrow.png"),
      animations: "disabled",
    });
    expect((await api("GET", `/sessions/${before}`)).turns).toHaveLength(1);
  } finally {
    await server.stop();
  }
});
