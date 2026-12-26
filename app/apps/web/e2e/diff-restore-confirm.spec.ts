import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const patch = (path: string, from: string, hunk: string) =>
  `diff --git a/${path} b/${path}\n--- ${from}\n+++ b/${path}\n${hunk}`;

const CHANGES = [
  {
    path: "README.md",
    kind: "update",
    diff: patch(
      "README.md",
      "a/README.md",
      "@@ -3 +3,2 @@\n Used by the CodeDen end-to-end tests.\n+Applications close.\n",
    ),
  },
  {
    path: "notes.txt",
    kind: "add",
    diff: patch("notes.txt", "/dev/null", "@@ -0,0 +1 @@\n+Call the venue.\n"),
  },
];

function recordingProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const script = join(base, "provider.mjs");
  const events = [
    { type: "thread.started", thread_id: "restore-confirm" },
    {
      type: "item.completed",
      item: { id: "f1", type: "file_change", status: "completed", changes: CHANGES },
    },
    { type: "item.completed", item: { id: "m1", type: "agent_message", text: "Edited." } },
    { type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } },
  ];
  writeFileSync(
    script,
    `for (const event of ${JSON.stringify(events)}) console.log(JSON.stringify(event));\n`,
  );
  const bin = join(base, "af-bin", "recording-provider");
  writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, { mode: 0o755 });
  return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
}

test("Restore file asks first, keeps the file on No and restores only that file on Yes", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ env: recordingProvider });
  try {
    const call = async <T>(method: "GET" | "POST" | "PATCH", path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()} ${await response.text()}`).toBe(
        true,
      );
      return (await response.json()) as T;
    };
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await call<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await call<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      role: "agent",
      purpose: "Restore confirm",
      input: { text: "Add the closing date" },
    });
    const session = async () => {
      const { sessions } = await call<{ sessions: { id: string; cwd: string; status: string }[] }>(
        "GET",
        "/snapshot",
      );
      return sessions.find((s) => s.id === sessionId);
    };
    await expect
      .poll(
        async () => JSON.stringify(await call<object>("GET", `/sessions/${sessionId}/snapshot`)),
        { timeout: 30_000 },
      )
      .toContain("Edited.");
    await expect.poll(async () => (await session())?.status, { timeout: 30_000 }).toBe("idle");
    const cwd = (await session())?.cwd ?? "";
    expect(cwd).not.toBe("");

    const readme = join(cwd, "README.md");
    const notes = join(cwd, "notes.txt");
    const original = readFileSync(readme, "utf8");
    appendFileSync(readme, "Applications close.\n");
    writeFileSync(notes, "Call the venue.\n");
    const changed = readFileSync(readme, "utf8");

    const restores: unknown[] = [];
    page.on("request", (request) => {
      if (request.url().endsWith(`/api/sessions/${sessionId}/restore`)) {
        restores.push(request.postDataJSON());
      }
    });

    await page.goto(`${server.url}/sessions/${sessionId}`);
    await page.keyboard.press("Alt+1");
    const changes = page.getByTestId("diff-panel");
    const restore = changes.getByRole("button", { name: "README.md 되돌리기" });
    await expect(restore).toBeAttached();

    const dialog = page.getByRole("alertdialog", { name: "파일을 되돌릴까요?" });
    await restore.focus();
    await restore.press("Enter");
    await expect(dialog).toContainText("README.md");
    await dialog.getByRole("button", { name: "취소" }).click();
    await expect(dialog).toBeHidden();
    await expect(restore).toBeFocused();
    expect(restores).toEqual([]);
    expect(readFileSync(readme, "utf8")).toBe(changed);

    await restore.press("Enter");
    await dialog.getByRole("button", { name: "되돌리기" }).click();
    await expect.poll(() => readFileSync(readme, "utf8")).toBe(original);
    expect(restores).toEqual([{ index: 0, paths: ["README.md"] }]);
    expect(existsSync(notes)).toBe(true);
    await expect(changes.getByRole("button", { name: "Commit 안 된 변경" })).toBeVisible();
    await expect(changes.getByText("notes.txt").first()).toBeVisible();
    await expect(changes.getByText("README.md")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
