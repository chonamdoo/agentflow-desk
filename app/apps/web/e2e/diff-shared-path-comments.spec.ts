import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const DATE = "+Applications close on the 20th.\n";
const FIRST = `@@ -3 +3,2 @@\n Used by the CodeDen end-to-end tests.\n${DATE}`;
const SECOND = `@@ -40 +40,2 @@\n Later section.\n${DATE}`;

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

test("a comment keeps its entry and line when the same file is edited again", async ({
  page,
}, info) => {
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

    await page.getByRole("button", { name: "README.md의 줄에 댓글" }).click();
    const lines = page.getByRole("listbox", { name: "README.md의 줄" });
    await lines.press("End");
    await lines.press("Enter");
    await page.getByRole("textbox", { name: /에 댓글$/ }).fill("Name the month.");
    await page
      .getByTestId("diff-comment")
      .getByRole("button", { name: "댓글", exact: true })
      .click();

    await call("POST", `/sessions/${sessionId}/messages`, {
      input: { text: "Once more SECOND-EDIT", attachments: [] },
      whenBusy: "queue",
    });
    await answered("Edited twice.");
    await page.getByRole("button", { name: "Diff 새로 고침" }).click();

    await expect(cards).toHaveCount(2);
    await expect(cards.nth(0).getByText("Name the month.")).toBeVisible();
    await expect(cards.nth(1).getByText("Name the month.")).toHaveCount(0);
    await page.setViewportSize({ width: 390, height: 844 });
    const panel = page.getByTestId("diff-panel");
    if (!(await panel.isVisible())) {
      await page.getByRole("button", { name: "오른쪽 패널 토글" }).click();
    }
    await panel.getByRole("button", { name: "모든 변경" }).click();
    await page.getByRole("menuitem", { name: "커밋 전 변경" }).click();
    const bar = panel.getByTestId("diff-review-bar");
    for (const theme of ["light", "dark"]) {
      await call("PATCH", "/settings", { appearance: { theme } });
      await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
      for (const text of ["댓글 1개", "(다른 보기에 1개)"]) {
        const label = bar.getByText(text, { exact: true });
        await expect(label).toBeInViewport({ ratio: 1 });
        expect(await label.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(
          0,
        );
      }
      expect(await bar.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
      await page.screenshot({ path: info.outputPath(`diff-bar-ko-390-${theme}.png`) });
    }
    const sent = page.waitForRequest(
      (request) => request.postData()?.includes("Name the month.") ?? false,
    );
    await page.getByRole("button", { name: "에이전트에게 보내기" }).click();
    expect((await sent).postData()).toContain("README.md, new line 4\\n");
    await expect(page.getByText("Something went wrong!")).toHaveCount(0);
    expect(failures).toEqual([]);
  } finally {
    await server.stop();
  }
});
