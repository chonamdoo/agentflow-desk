import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Locator, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("a plan is approved, answered and sent from the PM conversation", async ({ page }) => {
  test.setTimeout(180_000);
  page.setDefaultTimeout(15_000);
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "scripted-cli");
      mkdirSync(bin);
      writeFileSync(
        join(bin, "claude"),
        `#!/bin/sh\nexec '${process.execPath}' '${join(import.meta.dirname, "support/work-tasks-provider.mjs")}' "$@"\n`,
        { mode: 0o755 },
      );
      return {
        ...env,
        AFDESK_ISOLATED_BIN_DIR: bin,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
      };
    },
  });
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
    await api("POST", "/connectors", {
      id: "team-channel",
      kind: "slack",
      label: "홍보 채널",
      accountLabel: "홍보 채널",
      apiBaseUrl: "https://connector.invalid/api",
      persistenceMode: "memory_only",
      secrets: { botToken: "synthetic-channel-value" },
    });
    await api("POST", "/bots", {
      botId: "publisher",
      slug: "publisher",
      displayName: "publisher",
      agentHarness: "claude",
      subagentConfig: { mode: "off" },
    });
    await api("PUT", "/connectors/bots/publisher/bindings/team-channel", {
      mode: "send_with_approval",
      ownerOnlyChat: true,
    });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { session: pm } = await api("POST", `/orchestration/projects/${project.id}/pm`, {
      provider: "claude",
    });
    const tasks = async (): Promise<
      { ref: string; id: string; title: string; status: string; reason: string | null }[]
    > => (await api("GET", `/sessions/${pm.id}/work-tasks`)).tasks;
    const state = async (ref: string) => {
      const task = (await tasks()).find((entry) => entry.ref === ref);
      return [task?.status, task?.reason];
    };
    const answers: unknown[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && request.url().endsWith("/respond")) {
        answers.push(request.postDataJSON().response);
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    const box = page.getByRole("combobox", { name: "메시지" });
    await box.fill("/swarm 봄밤 낭독회 모집");
    await box.press("Enter");
    await expect(page.getByTestId("swarm-batch-approve")).toBeVisible({ timeout: 30_000 });
    expect((await tasks()).map((task) => task.status)).toEqual(Array(4).fill("not_started"));
    await expect(page.getByTestId("work-panel")).toHaveCount(0);
    await page.getByTestId("swarm-batch-approve").click();
    await expect(page.getByTestId("work-panel")).toBeVisible({ timeout: 30_000 });

    const card = (type: string, title: string): Locator =>
      page.locator(`[data-testid^="work-request-"][data-request-type="${type}"]`, {
        hasText: title,
      });
    const press = async (type: string, title: string, button: string) => {
      const target = card(type, title);
      await expect(target).toBeVisible({ timeout: 30_000 });
      await target.getByRole("button", { name: button, exact: true }).click();
      await expect(target).toHaveCount(0, { timeout: 30_000 });
    };

    await expect(card("result", "포스터 시안을 골라 주세요")).toBeVisible({ timeout: 30_000 });
    await page.goto(`${server.url}/inbox`);
    const waiting = page.getByTestId("inbox-work-requests");
    await expect(waiting).toBeVisible();
    await expect(waiting.getByRole("button")).toHaveCount(0);
    await waiting.getByRole("link", { name: /포스터 시안을 골라 주세요/ }).click();
    await expect(page).toHaveURL(/\/sessions\//);
    await expect(card("result", "포스터 시안을 골라 주세요")).toBeVisible();
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    await press("result", "포스터 시안을 골라 주세요", "차가운 색 고르기");
    await expect.poll(() => state("poster")).toEqual(["done", null]);
    await press("result", "문구를 확인해 주세요", "승인");
    await expect.poll(() => state("copy")).toEqual(["done", null]);
    await press("question", "어느 지역을 볼까요?", "부산");
    await press("result", "조사 결과를 확인해 주세요", "승인");
    await expect.poll(() => state("survey")).toEqual(["done", null]);

    const send = card("send", "홍보 채널");
    await expect(send).toContainText("C_PROMO", { timeout: 30_000 });
    await expect(send).toContainText("내일 10시에 신청을 엽니다.");
    const all = await tasks();
    const again = await page.request.post(
      `${server.url}/api/sessions/${pm.id}/work-tasks/${all.find((t) => t.ref === "copy")?.id}/resume`,
      { headers, data: {} },
    );
    expect([again.status(), (await again.json()).error.code]).toEqual([409, "task_already_done"]);
    await page.getByRole("button", { name: "더보기", exact: true }).click();
    await page.getByRole("menuitem", { name: /새로 시작/ }).click();
    await page.getByRole("button", { name: "Start fresh", exact: true }).click();
    const leftover = page.getByRole("alertdialog", { name: "끝나지 않은 작업이 1개 있어요" });
    await expect(leftover.getByRole("listitem")).toContainText([
      all.find((task) => task.ref === "notice")?.title ?? "",
    ]);
    await expect(leftover.getByRole("listitem")).toContainText("확인 필요");
    await leftover.getByRole("button", { name: "취소", exact: true }).click();
    await expect.poll(() => state("notice")).toEqual(["needs_review", "send"]);

    await page.goto(`${server.url}/inbox`);
    const row = waiting.getByRole("link");
    await expect(row).toHaveCount(1);
    const waitingCount = page.getByText(/^\d+개 확인 대기 중$/).first();
    const countWhileOn = (await waitingCount.textContent()) ?? "";
    await api("PATCH", "/settings", { sessions: { pmWorkTasks: false } });
    await page.reload();
    const turnOn = "설정의 일 나눠서 동시에 하기를 켜면 답할 수 있어요.";
    await expect(row).toContainText(turnOn);
    await expect(waitingCount).toHaveText(countWhileOn);
    await row.click();
    await expect(page).toHaveURL(/\/settings\/general/);
    const toggle = page.getByTestId("feature-toggle-sessions.pmWorkTasks");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-checked", "true");
    await page.goto(`${server.url}/inbox`);
    await expect(row).not.toContainText(turnOn);
    await row.click();
    await expect(page).toHaveURL(/\/sessions\//);
    await expect(send).toBeVisible();
    await page.goto(`${server.url}/projects/${project.id}/pm`);

    const requestId = async () =>
      (await api("GET", `/sessions/${pm.id}/work-tasks`)).tasks.find(
        (task: { ref: string }) => task.ref === "notice",
      )?.request?.id;
    const first = await requestId();
    await send.getByRole("button", { name: "보내기 승인", exact: true }).click();
    await expect
      .poll(async () => {
        const next = await requestId();
        return Boolean(next) && next !== first;
      })
      .toBe(true);
    await expect.poll(() => state("notice")).toEqual(["needs_review", "send"]);

    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      const notice = (await tasks()).find((task) => task.ref === "notice");
      const changed = db
        .prepare(
          "UPDATE pm_swarm_slices SET request_json = json_set(request_json, '$.phase', 'sending') WHERE slice_id = ?",
        )
        .run(notice?.id ?? "");
      expect(changed.changes).toBe(1);
    } finally {
      db.close();
    }
    await server.restart();
    headers.authorization = `Bearer ${server.token}`;
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    await expect.poll(() => state("notice")).toEqual(["needs_review", "send_check"]);
    await press("send_check", "홍보 채널", "보내졌어요");
    await expect
      .poll(async () => (await tasks()).map((task) => task.status))
      .toEqual(Array(4).fill("done"));
    await page.getByRole("button", { name: "끝난 작업 4" }).click();
    await expect(page.locator('[data-testid^="work-task-"]')).toHaveCount(4);

    expect(answers).toEqual([
      { kind: "answer", answers: { choice: ["option-2"] } },
      { kind: "approval", decision: "allow_once" },
      { kind: "answer", answers: { answer: ["부산"] } },
      { kind: "approval", decision: "allow_once" },
      { kind: "approval", decision: "allow_once" },
      { kind: "answer", answers: { choice: ["sent"] } },
    ]);
  } finally {
    await server.stop();
  }
});
