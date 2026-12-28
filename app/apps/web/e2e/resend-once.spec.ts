import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { LOST_CONNECTION, type ProxiedServer, startProxiedServer } from "./support/proxied-server";

const fakeProvider = String.raw`
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
const args = process.argv.slice(2);
const out = (value) => console.log(JSON.stringify(value));
if (args.includes("--version")) {
  console.log("claude 2.1.300");
  process.exit(0);
}
if (args[0] === "auth") {
  out({ loggedIn: true, authMethod: "oauth", email: "resend@example.test" });
  process.exit(0);
}
const stdinText = args.includes("--input-format")
  ? ((
      await createInterface({
        input: process.stdin,
        crlfDelay: Infinity,
      })[Symbol.asyncIterator]().next()
    ).value ?? "")
  : (() => {
      try {
        return readFileSync(0, "utf8");
      } catch {
        return "";
      }
    })();
const combined = args.join(" ") + "\n" + stdinText;
const tag = [...combined.matchAll(/RESEND-([A-Z0-9-]+)/g)].at(-1)?.[1] ?? "OK";
const text = "reply " + tag;
out({
  type: "assistant",
  message: {
    id: "m-" + process.pid,
    role: "assistant",
    model: "claude-fable-5-2",
    content: [{ type: "text", text }],
  },
});
out({
  type: "result",
  subtype: "success",
  session_id: "probe-" + process.pid,
  result: text,
  usage: { input_tokens: 10, output_tokens: 5 },
});
process.exit(0);
`;

type SessionSnapshotReply = {
  turns: { id: string; status: string }[];
  items: {
    turnId: string;
    item: { kind: string; input?: { text?: string } };
  }[];
};

const model = { provider: "claude", model: discoveredModel };
const composer = (page: Page) => page.getByLabel("Message", { exact: true });
const submitButton = (page: Page) => page.locator("[data-composer-submit]");

let server: ProxiedServer;
let projectId = "";

async function hostApi<T>(method: string, path: string, data?: unknown): Promise<T> {
  const res = await fetch(`${server.directUrl}/api${path}`, {
    method,
    headers: {
      authorization: `Bearer ${server.token}`,
      ...(data !== undefined ? { "content-type": "application/json" } : {}),
    },
    ...(data !== undefined ? { body: JSON.stringify(data) } : {}),
  });
  expect(res.ok, `${method} ${path} (${res.status})`).toBe(true);
  return (await res.json()) as T;
}

function userTexts(snap: SessionSnapshotReply): string[] {
  return snap.items
    .filter((entry) => entry.item.kind === "user_message")
    .map((entry) => entry.item.input?.text ?? "");
}

test.describe
  .serial("resend once on lost response with real af-desk-server", () => {
    test.beforeAll(async () => {
      test.setTimeout(120_000);
      server = await startProxiedServer({
        pinPath: true,
        env(base, env) {
          const dir = join(base, "resend-once");
          mkdirSync(dir, { recursive: true });
          const script = join(dir, "provider.mjs");
          const cli = join(dir, "claude");
          writeFileSync(script, fakeProvider);
          const command = [process.execPath, script]
            .map((part) => `'${part.replaceAll("'", "'\\''")}'`)
            .join(" ");
          writeFileSync(cli, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
          return {
            ...withClaudeDiscovery(base, env),
            AFDESK_TEST_PROVIDER_BIN: cli,
            PATH: `${dir}:${env.PATH ?? ""}`,
          };
        },
      });
      await hostApi("PATCH", "/settings", {
        appearance: { language: "en" },
        providers: {
          allowlist: [{ ...model, account: "default" }],
          pm: model,
          orchestrator: model,
        },
      });
      await hostApi("POST", "/setup/complete", {});
      const created = await hostApi<{ project: { id: string } }>("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      projectId = created.project.id;
    });

    test.afterAll(async () => {
      await server?.stop();
    });

    test("normal session keeps one turn on resend and adds one on a new message", async ({
      page,
    }) => {
      test.setTimeout(90_000);
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      await page.goto(server.launchUrl);
      const started = await hostApi<{ status: string; sessionId: string }>("POST", "/sessions", {
        projectId,
        ...model,
        role: "agent",
        workKey: `e2e:resend-once-session-${Date.now()}`,
        purpose: "Resend once normal session",
        input: { text: "RESEND-INIT" },
      });
      expect(started.status).toBe("started");
      const sessionId = started.sessionId;
      const messagesPath = `/api/sessions/${encodeURIComponent(sessionId)}/messages`;

      await expect
        .poll(
          async () => {
            const snap = await hostApi<SessionSnapshotReply>(
              "GET",
              `/sessions/${encodeURIComponent(sessionId)}/snapshot`,
            );
            return snap.turns.map((turn) => turn.status);
          },
          { timeout: 30_000 },
        )
        .toEqual(["completed"]);

      const beforeSnap = await hostApi<SessionSnapshotReply>(
        "GET",
        `/sessions/${encodeURIComponent(sessionId)}/snapshot`,
      );
      const beforeTurns = beforeSnap.turns.length;

      await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`);
      const field = composer(page);
      await expect(field).toBeEditable();

      let droppedOnce = false;
      const postedIds: string[] = [];
      const stopHook = server.onPageRequest(messagesPath, async (ctx) => {
        if (ctx.method !== "POST") return undefined;
        const body = await ctx.readJson<{ clientMessageId?: string }>();
        if (typeof body.clientMessageId === "string") postedIds.push(body.clientMessageId);
        if (!droppedOnce) {
          droppedOnce = true;
          const upstream = await ctx.forward();
          expect(upstream.status).toBe(200);
          return LOST_CONNECTION;
        }
        return undefined;
      });

      try {
        await field.fill("RESEND-FIRST");
        await expect(submitButton(page)).toBeEnabled();
        const lost = page.waitForEvent(
          "requestfailed",
          (req) => req.method() === "POST" && new URL(req.url()).pathname === messagesPath,
        );
        await submitButton(page).click();
        await lost;

        await expect(page.getByText("Message not sent", { exact: true }).first()).toBeVisible();
        await expectComposerValue(field, "RESEND-FIRST");
        await expect(submitButton(page)).toBeEnabled();

        const retryResponsePromise = page.waitForResponse(
          (res) =>
            res.request().method() === "POST" && new URL(res.url()).pathname === messagesPath,
        );
        await submitButton(page).click();
        const retryResponse = await retryResponsePromise;
        expect(retryResponse.status()).toBe(200);
        expect(await retryResponse.json()).toMatchObject({
          ok: true,
          duplicate: true,
          clientMessageId: postedIds[0],
        });
        await expectComposerValue(field, "");

        await expect
          .poll(
            async () => {
              const snap = await hostApi<SessionSnapshotReply>(
                "GET",
                `/sessions/${encodeURIComponent(sessionId)}/snapshot`,
              );
              return {
                turns: snap.turns.length,
                allDone: snap.turns.every((turn) => turn.status === "completed"),
                firstCount: userTexts(snap).filter((text) => text === "RESEND-FIRST").length,
              };
            },
            { timeout: 30_000 },
          )
          .toEqual({ turns: beforeTurns + 1, allDone: true, firstCount: 1 });

        expect(postedIds).toHaveLength(2);
        expect(postedIds[1]).toBe(postedIds[0]);

        await field.fill("RESEND-SECOND");
        await expect(submitButton(page)).toBeEnabled();
        const secondResponsePromise = page.waitForResponse(
          (res) =>
            res.request().method() === "POST" && new URL(res.url()).pathname === messagesPath,
        );
        await submitButton(page).click();
        const secondResponse = await secondResponsePromise;
        expect(secondResponse.status()).toBe(200);
        const secondBody = (await secondResponse.json()) as { duplicate?: boolean };
        expect(secondBody.duplicate).not.toBe(true);
        await expectComposerValue(field, "");

        await expect
          .poll(
            async () => {
              const snap = await hostApi<SessionSnapshotReply>(
                "GET",
                `/sessions/${encodeURIComponent(sessionId)}/snapshot`,
              );
              return {
                turns: snap.turns.length,
                allDone: snap.turns.every((turn) => turn.status === "completed"),
                secondCount: userTexts(snap).filter((text) => text === "RESEND-SECOND").length,
              };
            },
            { timeout: 30_000 },
          )
          .toEqual({ turns: beforeTurns + 2, allDone: true, secondCount: 1 });

        expect(postedIds).toHaveLength(3);
        expect(postedIds[2]).not.toBe(postedIds[0]);
        expect(pageErrors).toEqual([]);
      } finally {
        stopHook();
      }
    });

    test("PM chat succeeds cleanly when resending after the first turn already completed", async ({
      page,
    }) => {
      test.setTimeout(90_000);
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      await page.goto(server.launchUrl);
      const ensured = await hostApi<{ session: { id: string } }>(
        "POST",
        `/orchestration/projects/${encodeURIComponent(projectId)}/pm`,
        {},
      );
      const pmSessionId = ensured.session.id;
      const pmMessagesPath = `/api/orchestration/projects/${encodeURIComponent(projectId)}/pm/messages`;

      await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/pm`);
      const field = composer(page);
      await expect(field).toBeEditable();
      await expect(page.getByTestId("role-chat-start")).toHaveCount(0);

      let droppedOnce = false;
      const postedIds: string[] = [];
      const stopHook = server.onPageRequest(pmMessagesPath, async (ctx) => {
        if (ctx.method !== "POST") return undefined;
        const body = await ctx.readJson<{ clientMessageId?: string }>();
        if (typeof body.clientMessageId === "string") postedIds.push(body.clientMessageId);
        if (!droppedOnce) {
          droppedOnce = true;
          const upstream = await ctx.forward();
          expect(upstream.status).toBe(200);
          return LOST_CONNECTION;
        }
        return undefined;
      });

      try {
        await field.fill("RESEND-PM-ONCE");
        await expect(submitButton(page)).toBeEnabled();
        const lost = page.waitForEvent(
          "requestfailed",
          (req) => req.method() === "POST" && new URL(req.url()).pathname === pmMessagesPath,
        );
        await submitButton(page).click();
        await lost;

        await expect(page.getByText("Message not sent", { exact: true }).first()).toBeVisible();
        await expectComposerValue(field, "RESEND-PM-ONCE");

        await expect
          .poll(
            async () =>
              (
                await hostApi<SessionSnapshotReply>(
                  "GET",
                  `/sessions/${encodeURIComponent(pmSessionId)}/snapshot`,
                )
              ).turns.map((turn) => turn.status),
            { timeout: 30_000 },
          )
          .toEqual(["completed"]);

        await expectComposerValue(field, "RESEND-PM-ONCE");
        await expect(submitButton(page)).toBeEnabled();

        const retryResponsePromise = page.waitForResponse(
          (res) =>
            res.request().method() === "POST" && new URL(res.url()).pathname === pmMessagesPath,
        );
        await submitButton(page).click();
        const retryResponse = await retryResponsePromise;
        expect(retryResponse.status()).toBe(200);
        expect(await retryResponse.json()).toMatchObject({
          ok: true,
          duplicate: true,
          sessionId: pmSessionId,
          status: "completed",
          clientMessageId: postedIds[0],
        });

        await expectComposerValue(field, "");
        expect(postedIds).toHaveLength(2);
        expect(postedIds[1]).toBe(postedIds[0]);

        const afterSnap = await hostApi<SessionSnapshotReply>(
          "GET",
          `/sessions/${encodeURIComponent(pmSessionId)}/snapshot`,
        );
        expect(afterSnap.turns).toHaveLength(1);
        expect(afterSnap.turns[0]?.status).toBe("completed");
        expect(userTexts(afterSnap)).toEqual(["RESEND-PM-ONCE"]);
        expect(pageErrors).toEqual([]);
      } finally {
        stopHook();
      }
    });
  });
