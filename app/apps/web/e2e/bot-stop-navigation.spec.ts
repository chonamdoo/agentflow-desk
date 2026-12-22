import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("stop lock survives navigating A -> B -> held 200 -> A and never escalates to bot-wide stop", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(STOP|NEXT)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-nav-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async (botId: string) =>
      (await call("GET", `/bots/${botId}/messages`)).messages.at(-1);

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    for (const botId of ["bot-a", "bot-b"]) {
      await call("POST", "/bots", {
        botId,
        slug: botId,
        displayName: botId,
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }

    const mutations: string[] = [];
    const stopAPaths: string[] = [];
    const stopBPaths: string[] = [];
    const globalStopMutations: string[] = [];
    const onRequest = (req: { method(): string; url(): string }) => {
      const path = new URL(req.url()).pathname;
      const method = req.method();
      if (/^(GET|HEAD)$/.test(method) || !path.startsWith("/api/bots/")) return;
      mutations.push(`${method} ${path}`);
      if (/^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/.test(path)) {
        stopAPaths.push(path);
      } else if (/^\/api\/bots\/bot-b\/conversations\/[^/]+\/stop$/.test(path)) {
        stopBPaths.push(path);
      } else if (method === "PATCH" || path.includes("estop")) {
        globalStopMutations.push(`${method} ${path}`);
      }
    };
    page.on("request", onRequest);

    const holdStopAck = Promise.withResolvers<void>();
    const stopARequestSeen = Promise.withResolvers<void>();
    let interceptedStopA = 0;
    await page.route("**/api/bots/bot-a/conversations/*/stop", async (route) => {
      interceptedStopA += 1;
      const url = new URL(route.request().url());
      const parts = url.pathname.split("/");
      const convId = decodeURIComponent(parts[5] ?? "");
      stopARequestSeen.resolve();
      await holdStopAck.promise;
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ ok: true, botId: "bot-a", conversationId: convId }),
      });
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const stopBtn = page.getByTestId("bot-run-stop-btn");
      const progressCard = page.getByTestId("bot-chat-progress");

      const sendA = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await promptInput.fill("ASK-STOP");
      await submitBtn.click();
      expect((await sendA).status()).toBe(201);

      await expect
        .poll(
          () => lastRow("bot-a").then((row) => (row?.role === "assistant" ? row.phase : null)),
          {
            timeout: 15_000,
          },
        )
        .toBe("pending");
      const pending = await lastRow("bot-a");
      const pendingId = pending.messageId;
      const convA = pending.conversationId;

      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeEnabled();

      await promptInput.fill("후속 질문");
      await expect(submitBtn).toBeVisible();
      await expect(stopBtn).toHaveCount(0);
      await promptInput.fill("");
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeEnabled();

      const ackDelivered = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          /^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/.test(new URL(res.url()).pathname),
      );
      await stopBtn.click();
      await stopARequestSeen.promise;
      await expect(stopBtn).toBeDisabled();
      expect(stopAPaths).toHaveLength(1);

      await page.locator('a[href="/bots/bot-b"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-b$/);
      await expect(stopBtn).toHaveCount(0);

      holdStopAck.resolve();
      expect((await ackDelivered).status()).toBe(200);

      await page.locator('a[href="/bots/bot-a"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-a$/);
      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeDisabled();
      expect(await lastRow("bot-a")).toMatchObject({
        messageId: pendingId,
        phase: "pending",
      });
      expect(interceptedStopA).toBe(1);
      expect(stopAPaths).toHaveLength(1);
      expect(stopBPaths).toHaveLength(0);
      expect(globalStopMutations).toHaveLength(0);

      await call("POST", `/bots/bot-a/conversations/${encodeURIComponent(convA)}/stop`);
      await expect
        .poll(() => lastRow("bot-a").then((row) => row?.phase ?? null), { timeout: 15_000 })
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      await expect(stopBtn).toHaveCount(0);
      await expect(submitBtn).toBeVisible();
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");

      const nextSend = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await promptInput.fill("ASK-NEXT");
      await submitBtn.click();
      expect((await nextSend).status()).toBe(201);
      await expect
        .poll(
          () =>
            lastRow("bot-a").then((row) =>
              row?.messageId !== pendingId && row?.role === "assistant" ? row.phase : null,
            ),
          { timeout: 20_000 },
        )
        .toBe("done");
      expect((await lastRow("bot-a")).content ?? "").toContain("ANSWER-NEXT");
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");
      expect(stopAPaths).toHaveLength(1);
      expect(stopBPaths).toHaveLength(0);
      expect(globalStopMutations).toHaveLength(0);
      expect(mutations).toEqual([
        "POST /api/bots/bot-a/messages",
        `POST /api/bots/bot-a/conversations/${encodeURIComponent(convA)}/stop`,
        "POST /api/bots/bot-a/messages",
      ]);
    } finally {
      holdStopAck.resolve();
      page.off("request", onRequest);
      await page.unroute("**/api/bots/bot-a/conversations/*/stop");
    }
  } finally {
    await server.stop();
  }
});

test("stop refusal/failure never escalates to bot-wide stop and allows retry", async ({ page }) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(STOP|NEXT)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-fail-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async () => (await call("GET", "/bots/bot-a/messages")).messages.at(-1);

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "bot-a",
      slug: "bot-a",
      displayName: "bot-a",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    const globalStopMutations: string[] = [];
    const onRequest = (req: { method(): string; url(): string }) => {
      const path = new URL(req.url()).pathname;
      const method = req.method();
      if (path.startsWith("/api/bots/") && (method === "PATCH" || path.includes("estop"))) {
        globalStopMutations.push(`${method} ${path}`);
      }
    };
    page.on("request", onRequest);

    let stopAttempts = 0;
    await page.route("**/api/bots/bot-a/conversations/*/stop", async (route) => {
      stopAttempts += 1;
      if (stopAttempts === 1) {
        await route.fulfill({
          status: 403,
          contentType: "application/json",
          body: JSON.stringify({ error: "readonly_forbidden", message: "forbidden" }),
        });
        return;
      }
      await route.continue();
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const stopBtn = page.getByTestId("bot-run-stop-btn");
      const progressCard = page.getByTestId("bot-chat-progress");

      await promptInput.fill("ASK-STOP");
      await submitBtn.click();
      await expect
        .poll(() => lastRow().then((row) => (row?.role === "assistant" ? row.phase : null)), {
          timeout: 15_000,
        })
        .toBe("pending");
      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeEnabled();

      await stopBtn.click();
      await expect.poll(() => stopAttempts).toBe(1);
      await expect(stopBtn).toBeEnabled({ timeout: 10_000 });
      expect(globalStopMutations).toHaveLength(0);
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");

      await stopBtn.click();
      await expect.poll(() => stopAttempts).toBe(2);
      await expect
        .poll(() => lastRow().then((row) => row?.phase ?? null), { timeout: 15_000 })
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect(globalStopMutations).toHaveLength(0);
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");
    } finally {
      page.off("request", onRequest);
      await page.unroute("**/api/bots/bot-a/conversations/*/stop");
    }
  } finally {
    await server.stop();
  }
});

test("stop pressed during slow upload records intent, sends 1 POST after 201, and really stops answer", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(FIRST|STOP)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-upload-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async () => (await call("GET", "/bots/bot-a/messages")).messages.at(-1);

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "bot-a",
      slug: "bot-a",
      displayName: "bot-a",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    await page.goto(`${server.url}/bots/bot-a`);
    const promptInput = page.getByTestId("bot-run-prompt-input");
    const submitBtn = page.getByTestId("bot-run-submit-btn");
    const stopBtn = page.getByTestId("bot-run-stop-btn");
    const progressCard = page.getByTestId("bot-chat-progress");

    await promptInput.fill("ASK-FIRST");
    await submitBtn.click();
    await expect
      .poll(() => lastRow().then((row) => (row?.role === "assistant" ? row.phase : null)), {
        timeout: 20_000,
      })
      .toBe("done");
    const firstId = (await lastRow()).messageId;

    const holdUpload = Promise.withResolvers<void>();
    const uploadSeen = Promise.withResolvers<void>();
    let stopPosts = 0;
    let globalStopMutations = 0;
    const onRequest = (req: { method(): string; url(): string }) => {
      const path = new URL(req.url()).pathname;
      const method = req.method();
      if (/^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/.test(path) && method === "POST") {
        stopPosts += 1;
      } else if (path.startsWith("/api/bots/") && (method === "PATCH" || path.includes("estop"))) {
        globalStopMutations += 1;
      }
    };
    page.on("request", onRequest);
    await page.route("**/api/bots/bot-a/messages", async (route) => {
      if (route.request().method() === "POST") {
        uploadSeen.resolve();
        await holdUpload.promise;
      }
      await route.continue();
    });

    try {
      await promptInput.fill("ASK-STOP");
      await submitBtn.click();
      await uploadSeen.promise;

      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeEnabled();
      await stopBtn.click();
      await expect(stopBtn).toBeDisabled();
      expect(stopPosts).toBe(0);

      holdUpload.resolve();
      await expect.poll(() => stopPosts, { timeout: 15_000 }).toBe(1);
      await expect
        .poll(
          () =>
            lastRow().then((row) =>
              row?.messageId !== firstId && row?.role === "assistant" ? row.phase : null,
            ),
          { timeout: 15_000 },
        )
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect(stopPosts).toBe(1);
      expect(globalStopMutations).toBe(0);
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");
    } finally {
      holdUpload.resolve();
      page.off("request", onRequest);
      await page.unroute("**/api/bots/bot-a/messages");
    }
  } finally {
    await server.stop();
  }
});

test("socket drop and reconnect with same scope keeps stop lock and sends 1 POST", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(STOP)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-STOP", usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-ws-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async () => (await call("GET", "/bots/bot-a/messages")).messages.at(-1);

    let wsCount = 0;
    const latestWs: { current: { close(): Promise<void> } | null } = { current: null };
    await page.routeWebSocket(/\/ws(\?|$)/, (clientWs) => {
      wsCount += 1;
      latestWs.current = clientWs;
      const upstream = clientWs.connectToServer();
      clientWs.onMessage((msg) => upstream.send(msg));
      upstream.onMessage((msg) => clientWs.send(msg));
    });

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "bot-a",
      slug: "bot-a",
      displayName: "bot-a",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    let stopPosts = 0;
    await page.route("**/api/bots/bot-a/conversations/*/stop", async (route) => {
      stopPosts += 1;
      const url = new URL(route.request().url());
      const convId = decodeURIComponent(url.pathname.split("/")[5] ?? "");
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ ok: true, botId: "bot-a", conversationId: convId }),
      });
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      await expect.poll(() => wsCount, { timeout: 10_000 }).toBeGreaterThanOrEqual(1);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const stopBtn = page.getByTestId("bot-run-stop-btn");
      const progressCard = page.getByTestId("bot-chat-progress");

      await promptInput.fill("ASK-STOP");
      await submitBtn.click();
      await expect
        .poll(() => lastRow().then((row) => (row?.role === "assistant" ? row.phase : null)), {
          timeout: 15_000,
        })
        .toBe("pending");
      const pending = await lastRow();
      const convA = pending.conversationId;

      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeEnabled();
      await stopBtn.click();
      await expect.poll(() => stopPosts).toBe(1);
      await expect(stopBtn).toBeDisabled();

      const beforeCloseCount = wsCount;
      const activeWs = latestWs.current;
      if (!activeWs) throw new Error("expected active websocket");
      const recheckAuth = page.waitForResponse(
        (res) => new URL(res.url()).pathname === "/api/auth/status",
      );
      const recheckMessages = page.waitForResponse(
        (res) => new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await activeWs.close();
      await expect.poll(() => wsCount, { timeout: 15_000 }).toBeGreaterThan(beforeCloseCount);
      await Promise.all([recheckAuth, recheckMessages]);

      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeDisabled();
      expect(stopPosts).toBe(1);

      await call("POST", `/bots/bot-a/conversations/${encodeURIComponent(convA)}/stop`);
      await expect
        .poll(() => lastRow().then((row) => row?.phase ?? null), { timeout: 15_000 })
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect(stopPosts).toBe(1);
    } finally {
      await page.unroute("**/api/bots/bot-a/conversations/*/stop");
    }
  } finally {
    await server.stop();
  }
});

test("stop intent during duplicate retry 200 is cleared so next message stays stoppable with 0 premature stop POSTs", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(FIRST|STOP)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-dup-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async () => (await call("GET", "/bots/bot-a/messages")).messages.at(-1);

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "bot-a",
      slug: "bot-a",
      displayName: "bot-a",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    await page.goto(`${server.url}/bots/bot-a`);
    const promptInput = page.getByTestId("bot-run-prompt-input");
    const submitBtn = page.getByTestId("bot-run-submit-btn");
    const stopBtn = page.getByTestId("bot-run-stop-btn");
    const progressCard = page.getByTestId("bot-chat-progress");

    await promptInput.fill("ASK-FIRST seed");
    await submitBtn.click();
    await expect
      .poll(() => lastRow().then((row) => (row?.role === "assistant" ? row.phase : null)), {
        timeout: 20_000,
      })
      .toBe("done");

    let msgPostCount = 0;
    const stopPosts: string[] = [];
    const seenClientIds: string[] = [];
    const holdRetry = Promise.withResolvers<void>();
    const retrySeen = Promise.withResolvers<void>();
    let retryStatus = 0;

    const onRequest = (req: { method(): string; url(): string }) => {
      const path = new URL(req.url()).pathname;
      if (
        /^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/.test(path) &&
        req.method() === "POST"
      ) {
        stopPosts.push(path);
      }
    };
    page.on("request", onRequest);

    let routeClosed = false;
    await page.route("**/api/bots/bot-a/messages", async (route) => {
      if (route.request().method() !== "POST") {
        await route.continue();
        return;
      }
      msgPostCount += 1;
      const body = JSON.parse(route.request().postData() ?? "{}");
      seenClientIds.push(String(body.clientMessageId ?? ""));
      if (msgPostCount === 1) {
        const forwarded = await route.fetch();
        expect(forwarded.status()).toBe(201);
        await route.abort("failed");
        return;
      }
      if (msgPostCount === 2) {
        retrySeen.resolve();
        await holdRetry.promise;
        if (routeClosed) return;
        const forwarded = await route.fetch();
        retryStatus = forwarded.status();
        if (!routeClosed) {
          await route.fulfill({ response: forwarded });
        }
        return;
      }
      await route.continue();
    });

    try {
      const attachInput = page.getByTestId("bot-attach-input");
      await attachInput.setInputFiles({
        name: "retry.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("hello retry"),
      });
      await promptInput.fill("ASK-FIRST attached");
      await expect(submitBtn).toBeEnabled();
      await submitBtn.click();
      await expect.poll(() => msgPostCount, { timeout: 10_000 }).toBe(1);
      await expect(promptInput).toHaveValue("ASK-FIRST attached");

      await expect
        .poll(
          () =>
            lastRow().then(
              (row) => (row?.content ?? "").includes("ANSWER-FIRST") && row?.phase === "done",
            ),
          {
            timeout: 20_000,
          },
        )
        .toBe(true);
      const finishedM1Id = (await lastRow()).messageId;

      await expect
        .poll(
          async () =>
            (await page.locator(`[data-testid="bot-chat-msg-${finishedM1Id}"]`).count()) > 0,
          { timeout: 15_000 },
        )
        .toBe(true);

      await submitBtn.click();
      await retrySeen.promise;
      expect(seenClientIds[1]).toBe(seenClientIds[0]);

      await expect(stopBtn).toBeVisible({ timeout: 5_000 });
      await expect(stopBtn).toBeEnabled();
      await stopBtn.click();
      await expect(stopBtn).toBeDisabled();
      expect(stopPosts).toHaveLength(0);

      holdRetry.resolve();
      await expect.poll(() => retryStatus, { timeout: 15_000 }).toBe(200);
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect(stopPosts).toHaveLength(0);

      await promptInput.fill("ASK-STOP after-dup");
      await submitBtn.click();
      await expect
        .poll(
          () =>
            lastRow().then((row) =>
              row?.messageId !== finishedM1Id && row?.role === "assistant" ? row.phase : null,
            ),
          { timeout: 15_000 },
        )
        .toBe("pending");
      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeEnabled();
      expect(stopPosts).toHaveLength(0);

      await stopBtn.click();
      await expect.poll(() => stopPosts.length, { timeout: 10_000 }).toBe(1);
      await expect
        .poll(
          () =>
            lastRow().then((row) =>
              row?.messageId !== finishedM1Id && row?.role === "assistant" ? row.phase : null,
            ),
          { timeout: 15_000 },
        )
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");
    } finally {
      routeClosed = true;
      holdRetry.resolve();
      page.off("request", onRequest);
      await page.unroute("**/api/bots/bot-a/messages");
    }
  } finally {
    await server.stop();
  }
});
