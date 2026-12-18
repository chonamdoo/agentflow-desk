import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function providerScript(base: string) {
  return `
import { existsSync, writeFileSync } from "node:fs";
import { spawn } from "node:child_process";
const base = ${JSON.stringify(base)};
const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
const gate = async (name) => {
  while (!existsSync(base + "/gate-" + name)) await new Promise((done) => setTimeout(done, 50));
};
const start = (name) => {
  const child = spawn("/bin/sleep", ["120"], { stdio: "ignore" });
  writeFileSync(base + "/" + name + ".pid", String(child.pid));
  out({ type: "assistant", message: { content: [{ type: "tool_use", id: name, name: "Agent", input: { description: name, subagent_type: "research", prompt: "p" } }] } });
  out({ type: "system", subtype: "task_started", task_id: "task-" + name, tool_use_id: name, task_type: "local_agent", description: name });
  return child;
};
const todos = (done) => {
  const items = ["one", "two", "three", "four"].map((id, index) => ({ id, content: "Item " + id, status: index < done ? "completed" : "pending" }));
  out({ type: "assistant", message: { content: [{ type: "tool_use", id: "todo-" + done, name: "TodoWrite", input: { todos: items } }] } });
  out({ type: "user", message: { content: [{ type: "tool_result", tool_use_id: "todo-" + done, is_error: false, content: "ok" }] } });
};
writeFileSync(base + "/provider.pid", String(process.pid));
todos(1);
const first = start("first-child");
await gate("second");
todos(2);
start("second-child");
first.kill();
await new Promise((done) => first.once("exit", done));
out({ type: "system", subtype: "task_notification", task_id: "task-first-child", tool_use_id: "first-child", status: "completed", summary: "first result" });
await gate("never");
`;
}

for (const { end, label } of [
  { end: "stop", label: "Cancelled" },
  { end: "crash", label: "Failed" },
] as const) {
  test(`C51 a child ended by ${end} is not shown as finished`, async ({ page, context }) => {
    test.setTimeout(90_000);
    let dir = "";
    const server = await startE2eServer({
      pinPath: true,
      env: (base, env) => {
        dir = base;
        const script = join(base, "children.mjs");
        writeFileSync(script, providerScript(base));
        const bin = join(base, "af-bin", "children");
        writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
          mode: 0o755,
        });
        return {
          ...env,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
          AFDESK_TEST_PROVIDER_BIN: bin,
        };
      },
    });
    const pid = (name: string) => Number(readFileSync(join(dir, `${name}.pid`), "utf8"));
    const alive = (name: string) => {
      if (!existsSync(join(dir, `${name}.pid`))) return false;
      try {
        return process.kill(pid(name), 0);
      } catch {
        return false;
      }
    };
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
        autonomy: "auto",
      });
      const { session } = await api("POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        autonomy: "auto",
        input: { text: "go" },
      });
      await page.goto(`${server.url}/sessions/${session.id}`);
      const first = page.getByRole("button", { name: /^first-child/ });
      const second = page.getByRole("button", { name: /^second-child/ });
      await expect(page.getByText("1/4 done")).toBeVisible();
      await expect(first).toContainText("Starting");

      await context.setOffline(true);
      writeFileSync(join(dir, "gate-second"), "");
      await expect.poll(() => [alive("first-child"), alive("second-child")]).toEqual([false, true]);
      await context.setOffline(false);
      await expect(page.getByText("2/4 done")).toBeVisible({ timeout: 20_000 });
      await expect(first).toContainText("first result");
      await expect(second).toContainText("Starting");

      if (end === "stop") await page.getByRole("button", { name: "답변 멈추기" }).click();
      else process.kill(pid("provider"), "SIGKILL");
      await expect.poll(() => alive("provider")).toBe(false);
      await expect(second).toContainText(label);
      await expect(second).not.toContainText("Finished");
      await expect(first).toContainText("first result");
      await expect(page.getByText("2/4 done")).toBeVisible();
      await page.reload();
      await expect(second).toContainText(label);
    } finally {
      for (const name of ["first-child", "second-child"]) {
        if (alive(name)) process.kill(pid(name));
      }
      await server.stop();
    }
  });
}
