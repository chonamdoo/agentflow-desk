import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startLoopbackProxy } from "./support/loopback-proxy";
import { startE2eServer } from "./support/server";

const REPLY = "REPLY_BEFORE_THE_UNKNOWN_ITEM";

interface Wire {
  turns: { id: string; kind?: string }[];
  items: { turnId: string; position: number; item: object }[];
}

test("a conversation with an item and turn kind this app does not know still opens", async ({
  page,
}, testInfo) => {
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "provider.mjs");
      writeFileSync(
        script,
        `const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
out({ type: "thread.started", thread_id: "unknown-kinds" });
out({ type: "item.completed", item: { id: "m1", type: "agent_message", text: "${REPLY}" } });
out({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
`,
      );
      const bin = join(base, "af-bin", "unknown-kinds-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...env, AFDESK_TEST: "1", AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  let added = 0;
  const proxy = await startLoopbackProxy({
    target: server.url,
    keepAlive: false,
    onRequest: async (ctx) => {
      if (!/^\/api\/sessions\/[^/]+\/snapshot$/.test(ctx.pathname)) return undefined;
      const upstream = await ctx.forward();
      const snapshot = upstream.json<Wire>();
      const last = snapshot.items.at(-1);
      if (!last) return upstream;
      for (const turn of snapshot.turns)
        if (turn.id === last.turnId) turn.kind = "completion_check";
      snapshot.items.push({
        ...last,
        position: last.position + 1,
        item: { id: "cc_1", kind: "completion_check", state: "reported", status: null },
      });
      added += 1;
      return {
        status: upstream.status,
        headers: upstream.headers,
        body: JSON.stringify(snapshot),
      };
    },
  });
  try {
    const api = async <T>(method: string, path: string, data?: object): Promise<T> => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return (await res.json()) as T;
    };
    await page.goto(proxy.rewriteUrl(server.launchUrl));
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "unknown kinds",
      input: { text: "hello" },
    });
    await expect
      .poll(async () => JSON.stringify(await api<object>("GET", `/sessions/${sessionId}/snapshot`)))
      .toContain(REPLY);
    await page.goto(`${proxy.url}/sessions/${sessionId}`);
    await expect(page.getByText(REPLY, { exact: true })).toBeVisible();
    await expect(page.getByText("이 앱이 아직 보여 주지 못하는 항목이에요")).toBeVisible();
    await expect(page.getByText("completion_check", { exact: true })).toBeVisible();
    await expect(page.getByText("이 앱이 모르는 종류의 작업")).toBeVisible();
    expect(added).toBeGreaterThan(0);
    await page.screenshot({ path: testInfo.outputPath("unknown-kinds.png") });
  } finally {
    await proxy.close();
    await server.stop();
  }
});
