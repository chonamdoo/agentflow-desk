import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Request, test } from "@playwright/test";
import { processesMentioning } from "./support/process-sweep";
import { startE2eServer } from "./support/server";
import { setDocumentHidden } from "./support/tab-visibility";

const shellQuote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;

function fakeClaudeScript(base: string, versionText: string): string {
  return `
import { appendFileSync, existsSync } from "node:fs";
import { createInterface } from "node:readline";

const base = ${JSON.stringify(base)};
const versionText = ${JSON.stringify(versionText)};
const args = process.argv.slice(2);

if (args.includes("--version") || args.includes("-v")) {
  process.stdout.write(versionText + "\\n");
  process.exit(0);
}

const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
const releasePath = base + "/gate-release";
const logPath = base + "/stop-task-log.jsonl";
const children = ["child1", "child2"];
const stopped = new Set();

out({
  type: "system",
  subtype: "task_started",
  task_id: "bash-bg-1",
  task_type: "local_bash",
  description: "Shell check",
});

for (const cid of children) {
  out({
    type: "assistant",
    message: {
      content: [
        {
          type: "tool_use",
          id: cid,
          name: "Agent",
          input: { description: "Worker " + cid, subagent_type: "research", prompt: "work" },
        },
      ],
    },
  });
}

for (const cid of children) {
  out({
    type: "system",
    subtype: "task_started",
    task_id: "task-" + cid,
    tool_use_id: cid,
    task_type: "local_agent",
    description: "Worker " + cid,
  });
}

if (args.includes("--input-format")) {
  const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      return;
    }
    if (msg?.type === "control_request" && msg?.request?.subtype === "stop_task") {
      const reqId = String(msg.request_id ?? "");
      const taskId = String(msg.request.task_id ?? "");
      appendFileSync(logPath, JSON.stringify({ request_id: reqId, task_id: taskId }) + "\\n");
      out({
        type: "control_response",
        response: { subtype: "success", request_id: reqId, response: {} },
      });
      if (taskId.startsWith("task-")) {
        const cid = taskId.slice("task-".length);
        stopped.add(cid);
        out({
          type: "system",
          subtype: "task_notification",
          task_id: taskId,
          tool_use_id: cid,
          status: "stopped",
          summary: "Stopped by operator",
        });
      }
    }
  });
}

const started = Date.now();
while (!existsSync(releasePath) && Date.now() - started < 60_000) {
  await new Promise((done) => setTimeout(done, 50));
}

for (const cid of children) {
  if (!stopped.has(cid)) {
    out({
      type: "system",
      subtype: "task_notification",
      task_id: "task-" + cid,
      tool_use_id: cid,
      status: "completed",
      summary: "Completed " + cid,
    });
  }
}

out({
  type: "assistant",
  message: { content: [{ type: "text", text: "Parent finished cleanly" }] },
});
out({
  type: "result",
  subtype: "success",
  is_error: false,
  result: "Parent finished cleanly",
  session_id: "claude-e2e-1747",
});
process.exit(0);
`;
}

function createFakeClaudeBin(base: string, versionText: string): string {
  const script = join(base, "fake-claude.mjs");
  writeFileSync(script, fakeClaudeScript(base, versionText));
  const bin = join(base, "af-bin", "fake-claude");
  writeFileSync(
    bin,
    `#!/bin/sh\nexec ${shellQuote(process.execPath)} ${shellQuote(script)} "$@"\n`,
    { mode: 0o755 },
  );
  return bin;
}

test("1747 web stops only target claude subagent, preserves sibling and parent, survives reload", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let dir = "";
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      dir = base;
      const bin = createFakeClaudeBin(base, "2.1.353 (Claude Code)");
      return {
        ...env,
        AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        AFDESK_TEST_PROVIDER_BIN: bin,
      };
    },
  });

  try {
    const api = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };

    await page.addInitScript(() => {
      const origNow = Date.now.bind(Date);
      const win = window as unknown as { __afTimeOffset?: number };
      win.__afTimeOffset = 0;
      Date.now = () => origNow() + (win.__afTimeOffset ?? 0);
    });
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PATCH", `/projects/${project.id}`, {
      defaultProvider: "claude",
      autonomy: "supervised",
    });
    const { session } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      autonomy: "supervised",
      input: { text: "run parallel subagents" },
    });

    await page.goto(`${server.url}/sessions/${session.id}`);

    const child1Card = page
      .locator('[data-testid="subagent-card"]')
      .filter({ hasText: "Worker child1" });
    const child2Card = page
      .locator('[data-testid="subagent-card"]')
      .filter({ hasText: "Worker child2" });

    await expect(child1Card).toBeVisible({ timeout: 20_000 });
    await expect(child2Card).toBeVisible({ timeout: 20_000 });
    await expect(child1Card).toHaveAttribute("data-status", "in_progress");
    await expect(child2Card).toHaveAttribute("data-status", "in_progress");
    await expect(child1Card.getByTestId("subagent-stop-button")).toBeVisible({ timeout: 15_000 });
    await expect(child2Card.getByTestId("subagent-stop-button")).toBeVisible({ timeout: 15_000 });

    const subtasks = page.getByTestId("working-subtasks");
    await expect(subtasks).toHaveText("하위 작업 2");
    await subtasks.click();
    const subtaskRows = page.getByTestId("subtasks-sheet").getByTestId("subtask-row");
    await expect(subtaskRows).toHaveCount(2);
    await subtaskRows.filter({ hasText: "Worker child2" }).click();
    await expect(page.getByTestId("subtasks-sheet")).toHaveCount(0);
    await expect(page.getByTestId("child-thread-stop-button")).toHaveAttribute(
      "aria-label",
      "Worker child2 멈추기",
    );
    await page.getByRole("button", { name: /^(오른쪽 패널 토글|Toggle right panel)$/ }).click();

    const movingMarks = () =>
      page.evaluate(
        () =>
          document
            .getAnimations()
            .filter((a) => a.effect?.getComputedTiming().iterations === Infinity).length,
      );
    expect(await movingMarks()).toBeGreaterThan(0);

    const isHealth = (request: Request) => new URL(request.url()).pathname === "/api/health";
    const parentElapsed = page
      .locator('[data-testid^="working-turn-"]')
      .filter({ has: page.getByTestId("working-subtasks") })
      .locator(".el");
    const ticking = (await parentElapsed.textContent()) ?? "";
    await expect(parentElapsed).not.toHaveText(ticking, { timeout: 3_000 });
    await setDocumentHidden(page, true);
    const frozen = (await parentElapsed.textContent()) ?? "";
    await expect(page.waitForRequest(isHealth, { timeout: 6_000 })).rejects.toThrow();
    await expect(parentElapsed).toHaveText(frozen);
    const resumedHealth = page.waitForResponse(
      (response) => isHealth(response.request()) && response.status() === 200,
      { timeout: 3_000 },
    );
    await page.evaluate(() => {
      const win = window as unknown as { __afTimeOffset?: number };
      win.__afTimeOffset = (win.__afTimeOffset ?? 0) + 31_000;
      try {
        Object.defineProperty(document, "hidden", { configurable: true, get: () => false });
        Object.defineProperty(document, "visibilityState", {
          configurable: true,
          get: () => "visible",
        });
        document.dispatchEvent(new Event("visibilitychange"));
      } finally {
        win.__afTimeOffset = 0;
      }
    });
    await resumedHealth;
    await expect(parentElapsed).not.toHaveText(frozen, { timeout: 3_000 });

    await page.context().setOffline(true);
    await expect(page.getByTestId("host-disconnect-banner")).toHaveCount(1);
    await expect.poll(movingMarks).toBe(0);
    await page.context().setOffline(false);
    await expect(page.getByTestId("host-disconnect-banner")).toHaveCount(0);

    const stopRequestPromise = page.waitForRequest(
      (req) =>
        req.method() === "POST" && req.url().endsWith(`/api/sessions/${session.id}/subagents/stop`),
    );
    await child1Card.getByTestId("subagent-stop-button").click();
    const stopRequest = await stopRequestPromise;
    const stopBody = stopRequest.postDataJSON() as Record<string, unknown>;
    expect(Object.keys(stopBody).sort()).toEqual(["controlId", "itemId"]);
    const child1ControlId = typeof stopBody.controlId === "string" ? stopBody.controlId : "";
    expect(child1ControlId.length).toBeGreaterThan(0);
    const stopConnectionId = stopRequest.headers()["x-af-connection-id"] ?? "";

    await expect(page.getByText("하위 작업 멈춤을 요청했습니다.")).toBeVisible({ timeout: 10_000 });
    await expect(child1Card).toHaveAttribute("data-status", "cancelled", { timeout: 15_000 });
    await expect(child1Card).toContainText("Stopped by operator");
    await expect(child1Card.getByTestId("subagent-stop-button")).toHaveCount(0);

    await expect(child2Card).toHaveAttribute("data-status", "in_progress");
    await expect(child2Card.getByTestId("subagent-stop-button")).toBeVisible();

    const persistedStorage = await page.evaluate(() => ({
      local: JSON.stringify(localStorage),
      session: JSON.stringify(sessionStorage),
    }));
    expect(persistedStorage.local).not.toContain("controlId");
    expect(persistedStorage.session).not.toContain("controlId");
    expect(persistedStorage.local).not.toContain("connectionId");
    expect(persistedStorage.session).not.toContain("connectionId");
    expect(persistedStorage.local).not.toContain(child1ControlId);
    expect(persistedStorage.session).not.toContain(child1ControlId);
    if (stopConnectionId) {
      expect(persistedStorage.local).not.toContain(stopConnectionId);
      expect(persistedStorage.session).not.toContain(stopConnectionId);
    }

    const exportPayload = JSON.stringify(await api("GET", `/sessions/${session.id}/export`));
    expect(exportPayload).not.toContain("controlId");
    expect(exportPayload).not.toContain("connectionId");
    expect(exportPayload).not.toContain(child1ControlId);
    if (stopConnectionId) {
      expect(exportPayload).not.toContain(stopConnectionId);
    }

    writeFileSync(join(dir, "gate-release"), "");

    await expect(child2Card).toHaveAttribute("data-status", "completed", { timeout: 15_000 });
    await expect(child2Card).toContainText("Completed child2");
    await expect(page.getByText("Parent finished cleanly")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("subagent-stop-button")).toHaveCount(0);

    const stopLogLines = readFileSync(join(dir, "stop-task-log.jsonl"), "utf8")
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line) as { request_id: string; task_id: string });
    expect(stopLogLines).toHaveLength(1);
    expect(stopLogLines[0]?.task_id).toBe("task-child1");

    await page.reload();
    await expect(child1Card).toHaveAttribute("data-status", "cancelled", { timeout: 15_000 });
    await expect(child1Card).toContainText("Stopped by operator");
    await expect(child2Card).toHaveAttribute("data-status", "completed", { timeout: 15_000 });
    await expect(child2Card).toContainText("Completed child2");
    await expect(page.getByText("Parent finished cleanly")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("subagent-stop-button")).toHaveCount(0);

    await child2Card.getByRole("button").first().click();
    await expect(
      page.getByText(
        "도우미에게는 직접 말할 수 없어요. 바꿀 점은 작업 대화의 입력창에서 말하세요.",
      ),
    ).toBeVisible();
    await page.screenshot({ path: test.info().outputPath("helper-note.png") });
  } finally {
    try {
      if (dir) writeFileSync(join(dir, "gate-release"), "");
    } finally {
      await server.stop();
    }
    await expect.poll(() => processesMentioning(dir), { timeout: 10_000 }).toEqual([]);
  }
});

test("1747 web hides subagent stop button fail-closed on unsupported old claude version", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let dir = "";
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      dir = base;
      const bin = createFakeClaudeBin(base, "2.1.352 (Claude Code)");
      return {
        ...env,
        AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        AFDESK_TEST_PROVIDER_BIN: bin,
      };
    },
  });

  try {
    const api = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PATCH", `/projects/${project.id}`, {
      defaultProvider: "claude",
      autonomy: "supervised",
    });
    const { session } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      autonomy: "supervised",
      input: { text: "run parallel subagents on old claude" },
    });

    await page.goto(`${server.url}/sessions/${session.id}`);

    const child1Card = page
      .locator('[data-testid="subagent-card"]')
      .filter({ hasText: "Worker child1" });
    await expect(child1Card).toBeVisible({ timeout: 20_000 });
    await expect(child1Card).toHaveAttribute("data-status", "in_progress");
    await expect(page.getByTestId("subagent-stop-button")).toHaveCount(0);

    writeFileSync(join(dir, "gate-release"), "");
    await expect(child1Card).toHaveAttribute("data-status", "completed", { timeout: 15_000 });
    await expect(child1Card).toContainText("Completed child1");
    await expect(page.getByTestId("subagent-stop-button")).toHaveCount(0);
  } finally {
    try {
      if (dir) writeFileSync(join(dir, "gate-release"), "");
    } finally {
      await server.stop();
    }
    await expect.poll(() => processesMentioning(dir), { timeout: 10_000 }).toEqual([]);
  }
});
