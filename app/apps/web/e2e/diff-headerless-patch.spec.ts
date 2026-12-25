import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const CHANGES = [
  {
    path: "README.md",
    kind: "update",
    diff: "@@ -3 +3,2 @@\n Used by the CodeDen end-to-end tests.\n+Applications close on the 20th.\n",
  },
  { path: "notes.txt", kind: "add", diff: "+Call the venue." },
  { path: "empty.txt", kind: "add" },
];

function headerlessProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const script = join(base, "provider.mjs");
  const events = [
    { type: "thread.started", thread_id: "headerless-patch" },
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
  const bin = join(base, "af-bin", "headerless-provider");
  writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, { mode: 0o755 });
  return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
}

test("a session whose recorded patches have no file headers opens and shows them", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ env: headerlessProvider });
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
      purpose: "Headerless patch",
      input: { text: "Add the closing date" },
    });
    await expect
      .poll(
        async () => JSON.stringify(await call<object>("GET", `/sessions/${sessionId}/snapshot`)),
        { timeout: 30_000 },
      )
      .toContain("Edited.");

    const recorded = await call<{ files: { path: string; patch: string }[] }>(
      "POST",
      `/sessions/${sessionId}/diff`,
      { kind: "session" },
    );
    expect(recorded.files.map((file) => file.patch.startsWith("diff --git"))).toEqual([
      false,
      false,
      false,
    ]);

    const failures: string[] = [];
    page.on("pageerror", (error) => failures.push(error.message));
    await page.goto(`${server.url}/sessions/${sessionId}`);
    await expect(page.getByText("Edited.").first()).toBeVisible();
    await page.keyboard.press("Alt+1");
    const changes = page.getByTestId("diff-panel");
    const card = (path: string) => changes.locator(`[data-file="${path}"]`);

    await expect(card("README.md").getByText("README.md").first()).toBeVisible();
    await expect(card("README.md").getByText("Applications close on the 20th.")).toBeVisible();
    await expect(card("notes.txt")).toContainText("notes.txt");
    await expect(card("notes.txt")).toContainText("+Call the venue.");
    await expect(card("empty.txt")).toContainText("표시할 바뀐 줄이 없어요");
    const restores: string[] = [];
    page.on("request", (request) => {
      if (request.url().endsWith(`/api/sessions/${sessionId}/restore`))
        restores.push(request.url());
    });
    const restore = card("notes.txt").getByRole("button", { name: "Restore notes.txt" });
    await restore.focus();
    await restore.press("Enter");
    const dialog = page.getByRole("alertdialog", { name: "파일을 되돌릴까요?" });
    await expect(dialog).toContainText("notes.txt");
    await dialog.getByRole("button", { name: "취소" }).click();
    await expect(dialog).toBeHidden();
    expect(restores).toEqual([]);

    await expect(page.getByText("Something went wrong!")).toHaveCount(0);
    expect(failures).toEqual([]);
  } finally {
    await server.stop();
  }
});
