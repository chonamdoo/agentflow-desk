import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { makeTempRepo, startE2eServer } from "./support/server";

test("a late first send cannot navigate away from the next project's draft", async ({
  page,
}, testInfo) => {
  const calls = testInfo.outputPath("calls.txt");
  writeFileSync(calls, "");
  const server = await startE2eServer({
    env: (base, env) => {
      const bin = join(base, "project-probe");
      writeFileSync(
        bin,
        `#!/bin/sh
while [ "$#" -gt 0 ] && [ "$1" != exec ]; do shift; done
if [ "$#" -gt 0 ]; then
  while [ "$#" -gt 0 ] && [ "$1" != -m ]; do shift; done
  printf '%s:%s\\n' "$PWD" "$2" >> '${calls.replaceAll("'", "'\\''")}'
  printf '%s\\n' '{"type":"thread.started","thread_id":"qa-'"$2"'"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"confirmed-'"$2"'"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
fi
`,
        { mode: 0o755 },
      );
      return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  const release = Promise.withResolvers<void>();
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const dir = join(server.home, "second");
    mkdirSync(dir);
    const other = makeTempRepo(dir);
    const add = async (path: string, model: string) => {
      const { project } = await api("POST", "/projects", { source: { type: "local", path } });
      await api("PATCH", `/projects/${project.id}`, {
        defaultProvider: "codex",
        defaultModel: model,
      });
      return { id: project.id as string, model, path };
    };
    const a = await add(server.repo, "gpt-6.2-sol");
    const b = await add(other, "gpt-6.3-astra");
    await api("PATCH", "/settings", {
      providers: {
        allowlist: [a, b].map(({ model }) => ({ provider: "codex", model, account: "default" })),
      },
    });
    const draft = page.getByTestId("new-session");
    const input = draft.locator("textarea").first();
    const check = async (p: typeof a) => {
      await expect(page).toHaveURL(`${server.url}/projects/${p.id}/new`);
      await expect(draft.locator('[data-preflight="model"]')).toContainText(p.model);
      await expect(draft.getByTestId("draft-policy")).toBeHidden();
    };
    const go = async (p: typeof a) => {
      await page.locator(`a[href="/projects/${p.id}"]`).first().hover();
      await page.getByTestId(`sidebar-project-new-task-${p.id}`).click();
      await check(p);
    };
    const starts: unknown[] = [];
    const accepted = Promise.withResolvers<string>();
    const sessions = `${server.url}/api/sessions`;
    await page.route(sessions, async (route) => {
      const req = route.request();
      if (req.method() !== "POST") return route.continue();
      const body = req.postDataJSON();
      starts.push([body.projectId, body.provider, body.model, body.input.text]);
      const response = await route.fetch();
      if (starts.length === 1) {
        const result = await response.json();
        accepted.resolve(result.sessionId);
        await release.promise;
      }
      await route.fulfill({ response });
    });
    await page.goto(`${server.url}/projects/${a.id}/new`);
    await check(a);
    const text = "same project task";
    await input.fill(text);
    await input.press("Enter");
    const first = await accepted.promise;
    const get = async (id: string) => (await api("GET", `/sessions/${id}`)).session;
    expect(await get(first)).toMatchObject({
      projectId: a.id,
      role: "pm",
      provider: "codex",
      model: a.model,
    });
    await go(b);
    await input.fill(text);
    const response = page.waitForResponse(
      (r) => r.url() === sessions && r.request().method() === "POST",
    );
    release.resolve();
    await (await response).finished();
    await expect.poll(() => readFileSync(calls, "utf8")).toContain(a.model);
    await check(b);
    await expect(input).toHaveValue(text);
    await draft.screenshot({ path: testInfo.outputPath("project-b.png") });
    await input.press("Enter");
    await expect(page.getByText(`confirmed-${b.model}`, { exact: true }).first()).toBeVisible();
    const second = new URL(page.url()).pathname.split("/").at(-1);
    if (!second) throw new Error("Missing second session id");
    expect(await get(second)).toMatchObject({
      projectId: b.id,
      role: "pm",
      provider: "codex",
      model: b.model,
    });
    await go(a);
    await expect(input).toHaveValue("");
    await page.goto(`${server.url}/sessions/${first}`);
    await expect(page.getByText(`confirmed-${a.model}`, { exact: true }).first()).toBeVisible();
    expect(starts).toEqual([a, b].map((p) => [p.id, "codex", p.model, text]));
    expect(readFileSync(calls, "utf8").trim().split("\n").sort()).toEqual(
      [a, b].map((p) => `${server.home}-workspaces/leaders/${p.id}:${p.model}`).sort(),
    );
  } finally {
    release.resolve();
    await server.stop();
  }
});
