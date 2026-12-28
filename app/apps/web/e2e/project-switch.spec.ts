import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { type LoopbackProxy, startLoopbackProxy } from "./support/loopback-proxy";
import { makeTempRepo, startE2eServer } from "./support/server";

for (const lateAt of ["B", "A again"]) {
  test(`a late first send cannot navigate away from the draft at ${lateAt}`, async ({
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
  printf '%s\\n' '{"type":"thread.started","thread_id":"qa-'"$$"'"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"confirmed-'"$2"'"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
fi
`,
          { mode: 0o755 },
        );
        return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
      },
    });
    const release = Promise.withResolvers<void>();
    const starts: unknown[] = [];
    const accepted = Promise.withResolvers<string>();
    let proxy: LoopbackProxy | undefined;
    try {
      proxy = await startLoopbackProxy({
        target: server.url,
        onRequest: async (ctx) => {
          if (ctx.method !== "POST" || ctx.pathname !== "/api/sessions") return undefined;
          const body = await ctx.readJson<{
            projectId: string;
            provider: string;
            model: string;
            input: { text: string };
          }>();
          starts.push([body.projectId, body.provider, body.model, body.input.text]);
          const response = await ctx.forward();
          if (starts.length === 1) {
            accepted.resolve(response.json<{ sessionId: string }>().sessionId);
            await release.promise;
          }
          return undefined;
        },
      });
      const origin = proxy.url;
      const api = async (method: string, path: string, data?: unknown) => {
        const response = await page.request.fetch(`${server.url}/api${path}`, {
          method,
          data,
          headers: { authorization: `Bearer ${server.token}` },
        });
        expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
        return response.json();
      };
      await page.goto(proxy.rewriteUrl(server.launchUrl));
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
      const input = draft.locator("[data-composer-editor]").first();
      const check = async (p: typeof a) => {
        await expect(page).toHaveURL(`${origin}/projects/${p.id}/new`);
        await expect(draft.locator('[data-preflight="model"]')).toContainText(p.model);
        await expect(draft.getByTestId("draft-policy")).toBeHidden();
      };
      const go = async (p: typeof a) => {
        await page.locator(`a[href="/projects/${p.id}"]`).first().hover();
        await page.getByTestId(`sidebar-project-new-task-${p.id}`).click();
        await check(p);
      };
      const sessions = `${origin}/api/sessions`;
      await page.goto(`${origin}/projects/${a.id}/new`);
      await check(a);
      const text = "same project task";
      await input.fill(text);
      await input.press("Enter");
      const first = await accepted.promise;
      const stored = async (id: string, p: typeof a) => {
        const detail = await api("GET", `/sessions/${id}`);
        expect(detail.session).toMatchObject({
          projectId: p.id,
          role: "agent",
          provider: "codex",
          model: p.model,
        });
        expect(detail.turns).toHaveLength(1);
        const user = detail.items.filter(
          (entry: { item: { kind: string } }) => entry.item.kind === "user_message",
        );
        expect(user).toEqual([
          expect.objectContaining({
            turnId: detail.turns[0].id,
            item: expect.objectContaining({ input: expect.objectContaining({ text }) }),
          }),
        ]);
      };
      await go(b);
      await input.fill(text);
      const send = draft.getByRole("button", { name: /^(전송|Send)$/ });
      if (lateAt === "A again") {
        await go(a);
        await expectComposerValue(input, text);
        await input.fill("");
        await input.fill(text);
        await expect(send).toBeDisabled();
        await input.press("Enter");
      }
      const response = page.waitForResponse(
        (r) => r.url() === sessions && r.request().method() === "POST",
      );
      release.resolve();
      await (await response).finished();
      await expect.poll(() => readFileSync(calls, "utf8")).toContain(a.model);
      await expect(page.getByText(/^(세션을 만들었어요|Session created)$/)).toBeVisible();
      await check(lateAt === "B" ? b : a);
      await expectComposerValue(input, text);
      await expect(send).toBeEnabled();
      await draft.screenshot({ path: testInfo.outputPath("project-b.png") });
      const run = async (p: typeof a) => {
        await check(p);
        await expectComposerValue(input, text);
        await input.press("Enter");
        await expect(page).toHaveURL(/\/sessions\/[^/]+$/);
        await expect(page.getByText(`confirmed-${p.model}`, { exact: true }).first()).toBeVisible();
        const id = new URL(page.url()).pathname.split("/").at(-1);
        if (!id) throw new Error("Missing session id");
        await stored(id, p);
        return id;
      };
      const expected = [a];
      if (lateAt === "A again") {
        expect(await run(a)).not.toBe(first);
        expected.push(a);
        await go(b);
      }
      const second = await run(b);
      expected.push(b);
      await go(a);
      await expectComposerValue(input, "");
      for (const [id, p] of [
        [first, a],
        [second, b],
      ] as const) {
        await page.goto(`${origin}/sessions/${id}`);
        await expect(page.getByText(`confirmed-${p.model}`, { exact: true }).first()).toBeVisible();
        await stored(id, p);
      }
      expect(starts).toEqual(expected.map((p) => [p.id, "codex", p.model, text]));
      expect(readFileSync(calls, "utf8").trim().split("\n").sort()).toEqual(
        expected.map((p) => `${p.path}:${p.model}`).sort(),
      );
    } finally {
      release.resolve();
      await proxy?.close();
      await server.stop();
    }
  });
}
