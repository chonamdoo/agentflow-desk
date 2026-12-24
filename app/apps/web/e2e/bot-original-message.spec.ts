import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type ProxiedServer, startProxiedServer } from "./support/proxied-server";

const QUOTE = "keep canary rollout under ten percent";
const ORIGINAL_ID = "owner-original";
const CONVERSATION_ID = "conv-original";
const PAGE_SIZE = 50;

type Seeded = {
  readonly server: ProxiedServer;
  readonly call: (method: string, path: string, data: object) => Promise<unknown>;
  readonly remove: (where: string) => void;
};

function withDatabase(home: string, body: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(join(home, "agentflow.db"), { timeout: 5_000 });
  try {
    body(db);
  } finally {
    db.close();
  }
}

async function withCitedMessage(
  page: Page,
  options: { readonly total: number; readonly originalSeq: number },
  body: (seeded: Seeded) => Promise<void>,
) {
  const server = await startProxiedServer({
    env: (base, env) => {
      const provider = join(base, "live-answer");
      const usage = { inputTokens: 1, outputTokens: 1, contextWindow: 200_000 };
      const result = {
        type: "result",
        subtype: "success",
        session_id: "native",
        result: "LIVE ANSWER",
        modelUsage: { [discoveredModel]: usage },
      };
      writeFileSync(
        provider,
        `#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '${JSON.stringify(result)}'\n`,
        {
          mode: 0o755,
        },
      );
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: provider };
    },
  });
  try {
    const call: Seeded["call"] = async (method, path, data) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    for (const botId of ["cite", "other"]) {
      await call("POST", "/bots", {
        botId,
        slug: botId,
        displayName: botId,
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }
    const start = Date.now() - options.total * 60_000;
    const write = (from: number, to: number) =>
      withDatabase(server.home, (db) => {
        db.prepare(
          "INSERT OR IGNORE INTO bot_conversations (conversation_id, bot_id, created_at, updated_at) VALUES (?, 'cite', ?, ?)",
        ).run(CONVERSATION_ID, start, start);
        const insert = db.prepare(
          "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at) VALUES (?, ?, 'cite', ?, 'user', ?, ?)",
        );
        db.exec("BEGIN");
        for (let seq = from; seq <= to; seq += 1) {
          const original = seq === options.originalSeq;
          insert.run(
            original ? ORIGINAL_ID : `filler-${seq}`,
            CONVERSATION_ID,
            seq,
            original ? `Please ${QUOTE} this week.` : `filler line ${seq}`,
            start + seq * 60_000,
          );
        }
        db.exec("COMMIT");
      });
    withDatabase(server.home, (db) => {
      db.prepare(
        "INSERT INTO bot_conversations (conversation_id, bot_id, created_at, updated_at) VALUES ('conv-other', 'other', ?, ?)",
      ).run(start, start);
      const insert = db.prepare(
        "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at) VALUES (?, 'conv-other', 'other', ?, 'user', ?, ?)",
      );
      for (let seq = 1; seq <= PAGE_SIZE + 10; seq += 1) {
        insert.run(`other-${seq}`, seq, `other line ${seq}`, start + seq * 60_000);
      }
    });
    const cardSeq = Math.min(options.total, 150);
    write(1, cardSeq);
    const stored = await call("POST", "/bots/cite/genui", {
      blockId: "decision",
      kind: "choice_list",
      title: "Rollout",
      conversationId: CONVERSATION_ID,
      content: {
        kind: "choice_list",
        title: "Rollout",
        options: [
          {
            id: "canary",
            title: "Canary",
            impact: [
              {
                text: "Small blast radius",
                evidence: [{ kind: "conversation_ref", quote: QUOTE, messageId: ORIGINAL_ID }],
              },
            ],
          },
          { id: "all", title: "Everyone" },
        ],
      },
    });
    expect(JSON.stringify(stored)).toContain(ORIGINAL_ID);
    if (options.total > cardSeq) write(cardSeq + 1, options.total);
    await body({
      server,
      call,
      remove: (where) =>
        withDatabase(server.home, (db) => db.exec(`DELETE FROM bot_chat_messages WHERE ${where}`)),
    });
  } finally {
    await server.stop();
  }
}

const quoteIn = (page: Page) => page.getByTestId("bot-genui-mount").getByText(QUOTE);

async function openCard(page: Page, server: Seeded["server"]) {
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/bots/cite`);
  const quote = quoteIn(page);
  await expect(quote).toBeVisible();
  await quote.scrollIntoViewIfNeeded();
  return quote;
}

async function switchTo(page: Page, botId: string) {
  await page.locator(`a[href="/bots/${botId}"]`).first().click();
  await expect(page).toHaveURL(new RegExp(`/bots/${botId}$`));
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveAttribute(
    "placeholder",
    new RegExp(`^${botId}`),
  );
}

async function holdOlderPages(page: Page, server: ProxiedServer) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
  const held: { readonly url: string; readonly resume: () => void }[] = [];
  const stopHolding = server.onPageRequest(/^\/api\/bots\//, async ({ url, searchParams }) => {
    if (!searchParams.has("beforeSeq")) return undefined;
    const resumed = Promise.withResolvers<void>();
    held.push({ url, resume: resumed.resolve });
    await resumed.promise;
    return undefined;
  });
  return {
    held,
    release: () => {
      stopHolding();
      for (const { resume } of held) resume();
    },
    releaseBot: (botId: string) => {
      for (const { url, resume } of held) {
        if (url.includes(`/bots/${botId}/`)) resume();
      }
    },
  };
}

function countOlderPages(page: Page) {
  const cursors: (string | null)[] = [];
  page.on("request", (request) => {
    const cursor = new URL(request.url()).searchParams.get("beforeSeq");
    if (cursor) cursors.push(cursor);
  });
  return cursors;
}

const original = (page: Page) => page.getByTestId(`bot-chat-msg-${ORIGINAL_ID}`);
const notice = (page: Page) => page.getByTestId("bot-original-message-notice");

test("a cited quote opens the owner message that is already loaded", async ({ page }) => {
  await withCitedMessage(page, { total: 40, originalSeq: 3 }, async ({ server }) => {
    const olderPages = countOlderPages(page);
    const quote = await openCard(page, server);
    await expect(original(page)).toHaveCount(1);
    await expect(original(page)).not.toBeInViewport();
    await quote.click();
    await expect(original(page)).toBeInViewport({ timeout: 5_000 });
    await expect(original(page)).toBeFocused();
    await expect(original(page)).toContainText(QUOTE);
    if (process.env.AF_EVIDENCE_DIR) {
      await page.screenshot({ path: join(process.env.AF_EVIDENCE_DIR, "original-message.png") });
    }
    await quote.click();
    await expect(original(page)).toBeFocused();
    await expect(original(page)).toBeInViewport();
    expect(olderPages).toEqual([]);
  });
});

test("after a jump the composer keeps focus, text and scroll while the page updates", async ({
  page,
}) => {
  await withCitedMessage(page, { total: 40, originalSeq: 3 }, async ({ server, call }) => {
    await page.setViewportSize({ width: page.viewportSize()?.width ?? 1440, height: 1_600 });
    const quote = await openCard(page, server);
    await quote.click();
    await expect(original(page)).toBeFocused();
    const composer = page.getByTestId("bot-run-prompt-input");
    await composer.click();
    await page.keyboard.type("typed after the jump", { delay: 30 });
    await expect(composer).toBeFocused();
    await expect(composer).toHaveValue("typed after the jump");
    await call("POST", "/bots/cite/messages", {
      content: "sent from elsewhere",
      conversationId: CONVERSATION_ID,
      clientMessageId: "elsewhere",
    });
    await expect(page.getByText("LIVE ANSWER")).toBeInViewport({ timeout: 20_000 });
    await page.keyboard.type(" and more", { delay: 30 });
    await expect(composer).toHaveValue("typed after the jump and more");
    await expect(composer).toBeFocused();
    await expect(original(page)).not.toBeInViewport();
  });
});

test("a cited quote loads older pages until the owner message appears", async ({ page }) => {
  await withCitedMessage(page, { total: 130, originalSeq: 2 }, async ({ server }) => {
    const quote = await openCard(page, server);
    await expect(original(page)).toHaveCount(0);
    await quote.click();
    await expect(original(page)).toBeInViewport({ timeout: 10_000 });
    await expect(original(page)).toBeFocused();
  });
});

test("a cited quote says so when the owner message is gone", async ({ page }) => {
  await withCitedMessage(page, { total: 60, originalSeq: 2 }, async ({ server, remove }) => {
    remove(`message_id = '${ORIGINAL_ID}'`);
    const quote = await openCard(page, server);
    await quote.click();
    await expect(notice(page)).toHaveText(/원래 메시지가 이 대화에 없습니다/, { timeout: 10_000 });
    await expect(page.locator('[data-testid^="bot-chat-msg-"]:focus')).toHaveCount(0);
  });
});

test("an empty last page means the owner message is gone, not that loading failed", async ({
  page,
}) => {
  await withCitedMessage(
    page,
    { total: PAGE_SIZE * 2, originalSeq: 2 },
    async ({ server, remove }) => {
      const olderPages = countOlderPages(page);
      const quote = await openCard(page, server);
      remove(`conversation_id = '${CONVERSATION_ID}' AND seq <= ${PAGE_SIZE}`);
      await quote.click();
      await expect(notice(page)).toHaveText(/원래 메시지가 이 대화에 없습니다/, {
        timeout: 10_000,
      });
      expect(olderPages).toHaveLength(1);
    },
  );
});

test("a cited quote stops after ten pages and continues on the next press", async ({ page }) => {
  await withCitedMessage(page, { total: 640, originalSeq: 2 }, async ({ server }) => {
    const olderPages = countOlderPages(page);
    const quote = await openCard(page, server);
    await quote.click();
    await expect(notice(page)).toHaveText(/아직 찾지 못했습니다/, { timeout: 30_000 });
    expect(olderPages).toHaveLength(10);
    await quote.click();
    await expect(original(page)).toBeInViewport({ timeout: 30_000 });
  });
});

test("a failed older page is reported and can be tried again", async ({ page }) => {
  await withCitedMessage(page, { total: 130, originalSeq: 2 }, async ({ server }) => {
    const quote = await openCard(page, server);
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Network.enable");
    await cdp.send("Network.setBlockedURLs", { urls: ["*beforeSeq=*"] });
    await quote.click();
    await expect(notice(page)).toHaveText(/이전 대화를 불러오지 못했습니다/, { timeout: 10_000 });
    await cdp.send("Network.setBlockedURLs", { urls: [] });
    await quote.click();
    await expect(original(page)).toBeInViewport({ timeout: 10_000 });
  });
});

test("a search left behind by a bot change stops and does not disturb a new one", async ({
  page,
}) => {
  await withCitedMessage(
    page,
    { total: 640, originalSeq: 140 },
    async ({ server, call, remove }) => {
      const olderPages = countOlderPages(page);
      const quote = await openCard(page, server);
      const { held, release } = await holdOlderPages(page, server);
      await quote.click();
      await expect.poll(() => held.length).toBe(1);
      await switchTo(page, "other");
      remove("message_id = 'filler-640'");
      await switchTo(page, "cite");
      await expect(page.getByTestId("bot-chat-msg-filler-639")).toBeAttached();
      const finished = page.waitForEvent("requestfinished", (request) =>
        request.url().includes("beforeSeq="),
      );
      release();
      expect((await (await finished).response())?.status()).toBe(200);
      await call("PATCH", "/bots/other", { displayName: "other settled" });
      await expect(page.getByText("other settled").first()).toBeVisible();
      expect(olderPages).toHaveLength(1);
      await expect(original(page)).toHaveCount(0);
      await expect(notice(page)).toHaveText("");

      const again = await holdOlderPages(page, server);
      await quoteIn(page).click();
      await expect.poll(() => again.held.length).toBe(1);
      await switchTo(page, "other");
      await switchTo(page, "cite");
      await quoteIn(page).click();
      await expect.poll(() => again.held.length).toBe(2);
      again.release();
      await expect(original(page)).toBeInViewport({ timeout: 20_000 });
      await expect(original(page)).toBeFocused();
      await expect(notice(page)).toHaveText("");
    },
  );
});

test("a press joins an older page that is already loading", async ({ page }) => {
  await withCitedMessage(page, { total: 130, originalSeq: 2 }, async ({ server }) => {
    const olderPages = countOlderPages(page);
    const quote = await openCard(page, server);
    const { held, release } = await holdOlderPages(page, server);
    await page.getByTestId("bot-chat-load-older-btn").click();
    await expect.poll(() => held.length).toBe(1);
    await quote.click();
    release();
    await expect(original(page)).toBeInViewport({ timeout: 10_000 });
    await expect(notice(page)).toHaveText("");
    expect(olderPages).toHaveLength(2);
    expect(new Set(olderPages).size).toBe(2);
  });
});

test("a press does not wait for an older page of another bot", async ({ page }) => {
  await withCitedMessage(page, { total: 100, originalSeq: 2 }, async ({ server }) => {
    await openCard(page, server);
    const { held, releaseBot } = await holdOlderPages(page, server);
    const loadOlder = page.getByTestId("bot-chat-load-older-btn");
    const heldFor = (botId: string) =>
      held.filter(({ url }) => url.includes(`/bots/${botId}/`)).length;
    await loadOlder.click();
    await expect.poll(() => heldFor("cite")).toBe(1);
    await switchTo(page, "other");
    await loadOlder.click();
    await expect.poll(() => heldFor("other")).toBe(1);
    await switchTo(page, "cite");
    await quoteIn(page).click();
    await expect.poll(() => heldFor("cite")).toBe(2);
    releaseBot("cite");
    await expect(original(page)).toBeInViewport({ timeout: 10_000 });
    await expect(original(page)).toBeFocused();
    await expect(notice(page)).toHaveText("");
    expect(heldFor("other")).toBe(1);
    await expect(quoteIn(page)).toBeEnabled();
  });
});
