import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const KEPT = " Used by the CodeDen end-to-end tests.\n";
const DATE = "+Applications close on the 20th.\n";
const FIRST = `@@ -3 +3,2 @@\n${KEPT}${DATE}`;
const header = (path: string) => `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n`;
const SECOND = `${header("README.md")}@@ -3 +3,3 @@\n${KEPT}+Bring two forms of ID.\n${DATE}${header("notes.txt")}@@ -1 +1 @@\n-old\n+Call the venue.\n`;

function turn(n: number, diff: string, text: string) {
  return [
    { type: "thread.started", thread_id: "shared-path" },
    {
      type: "item.completed",
      item: {
        id: `f${n}`,
        type: "file_change",
        status: "completed",
        changes: [{ path: "README.md", kind: "update", diff }],
      },
    },
    { type: "item.completed", item: { id: `m${n}`, type: "agent_message", text } },
    { type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } },
  ];
}

function sharedPathProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const script = join(base, "provider.mjs");
  writeFileSync(
    script,
    `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const events = input.includes("SECOND-EDIT")
  ? ${JSON.stringify(turn(2, SECOND, "Edited twice."))}
  : ${JSON.stringify(turn(1, FIRST, "Edited once."))};
for (const event of events) console.log(JSON.stringify(event));
`,
  );
  const bin = join(base, "af-bin", "shared-path-provider");
  writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, { mode: 0o755 });
  return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
}

test("a comment stays in reach when the same file comes back as a patch that can't be drawn", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ env: sharedPathProvider });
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
      purpose: "Shared path",
      input: { text: "Add the closing date" },
    });
    const answered = (text: string) =>
      expect
        .poll(
          async () => JSON.stringify(await call<object>("GET", `/sessions/${sessionId}/snapshot`)),
          { timeout: 30_000 },
        )
        .toContain(text);
    await answered("Edited once.");

    const failures: string[] = [];
    page.on("pageerror", (error) => failures.push(error.message));
    await page.goto(`${server.url}/sessions/${sessionId}`);
    await expect(page.getByText("Edited once.").first()).toBeVisible();
    await page.keyboard.press("Alt+1");
    const cards = page.getByTestId("diff-panel").locator('[data-file="README.md"]');
    const draft = page.getByRole("textbox", { name: /^Comment on/ });

    await page.getByRole("button", { name: "Comment on lines of README.md" }).click();
    const lines = page.getByRole("listbox", { name: "Lines of README.md" });
    await lines.press("End");
    await lines.press("Enter");
    await draft.fill("Name the month.");

    await call("POST", `/sessions/${sessionId}/messages`, {
      input: { text: "Also ask for ID SECOND-EDIT", attachments: [] },
      whenBusy: "queue",
    });
    await answered("Edited twice.");
    await page.getByRole("button", { name: "Refresh diff" }).click();

    await expect(cards).toHaveCount(2);
    await expect(draft).toHaveCount(1);
    await expect(cards.nth(1).getByRole("textbox", { name: /^Comment on/ })).toHaveValue(
      "Name the month.",
    );
    await cards.nth(1).getByRole("button", { name: "Comment", exact: true }).click();
    await expect(cards.nth(1).getByText("Name the month.")).toBeVisible();
    await expect(page.getByRole("button", { name: "Send to agent" })).toBeEnabled();

    const scope = async (from: string, to: string | RegExp) => {
      await page.getByRole("button", { name: from, exact: true }).click();
      await page.getByRole("menuitem", { name: to }).click();
    };
    await scope("All changes", /^1턴/);
    await expect(cards).toHaveCount(1);
    await scope("1턴", "All changes in this session");
    await expect(cards).toHaveCount(2);
    await scope("All changes", /^1턴/);
    await expect(cards).toHaveCount(1);
    await expect(page.getByText("Something went wrong!")).toHaveCount(0);
    expect(failures).toEqual([]);
  } finally {
    await server.stop();
  }
});
