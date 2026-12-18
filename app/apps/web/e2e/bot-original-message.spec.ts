import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const QUOTE = "keep canary rollout under ten percent";
const ORIGINAL_ID = "owner-original";
const CONVERSATION_ID = "conv-original";

type Seeded = {
  readonly server: Awaited<ReturnType<typeof startE2eServer>>;
  readonly removeOriginal: () => void;
};

async function withCitedMessage(
  page: Page,
  options: { readonly total: number; readonly originalSeq: number },
  body: (seeded: Seeded) => Promise<void>,
) {
  const server = await startE2eServer();
  try {
    const call = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, {
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    await call("/setup/complete", {});
    await call("/bots", { botId: "cite", slug: "cite", displayName: "cite", role: "assistant" });
    const dbPath = join(server.home, "agentflow.db");
    const db = new DatabaseSync(dbPath);
    const start = Date.now() - options.total * 60_000;
    db.prepare(
      "INSERT INTO bot_conversations (conversation_id, bot_id, created_at, updated_at) VALUES (?, 'cite', ?, ?)",
    ).run(CONVERSATION_ID, start, start);
    const insert = db.prepare(
      "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at) VALUES (?, ?, 'cite', ?, 'user', ?, ?)",
    );
    const write = (from: number, to: number) => {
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
    };
    const cardSeq = Math.min(options.total, 150);
    write(1, cardSeq);
    const stored = await call("/bots/cite/genui", {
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
    write(cardSeq + 1, options.total);
    db.close();
    await body({
      server,
      removeOriginal: () => {
        const writer = new DatabaseSync(dbPath);
        writer.prepare("DELETE FROM bot_chat_messages WHERE message_id = ?").run(ORIGINAL_ID);
        writer.close();
      },
    });
  } finally {
    await server.stop();
  }
}

async function openCard(page: Page, server: Seeded["server"]) {
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/bots/cite`);
  const quote = page.getByTestId("bot-genui-mount").getByText(QUOTE);
  await expect(quote).toBeVisible();
  await quote.scrollIntoViewIfNeeded();
  return quote;
}

const original = (page: Page) => page.getByTestId(`bot-chat-msg-${ORIGINAL_ID}`);
const notice = (page: Page) => page.getByTestId("bot-original-message-notice");

test("a cited quote opens the owner message that is already loaded", async ({ page }) => {
  await withCitedMessage(page, { total: 40, originalSeq: 3 }, async ({ server }) => {
    const quote = await openCard(page, server);
    await expect(original(page)).not.toBeInViewport();
    await quote.click();
    await expect(original(page)).toBeInViewport({ timeout: 5_000 });
    await expect(original(page)).toBeFocused();
    await expect(original(page)).toContainText(QUOTE);
    if (process.env.AF_EVIDENCE_DIR) {
      await page.screenshot({ path: join(process.env.AF_EVIDENCE_DIR, "original-message.png") });
    }
    await page.waitForTimeout(1_000);
    await expect(original(page)).toBeInViewport();
    await quote.click();
    await expect(original(page)).toBeInViewport();
  });
});

test("a cited quote loads older pages until the owner message appears", async ({ page }) => {
  await withCitedMessage(page, { total: 130, originalSeq: 2 }, async ({ server }) => {
    const quote = await openCard(page, server);
    await expect(original(page)).toHaveCount(0);
    await quote.click();
    await expect(original(page)).toBeInViewport({ timeout: 10_000 });
    await expect(original(page)).toBeFocused();
    await page.waitForTimeout(1_000);
    await expect(original(page)).toBeInViewport();
  });
});

test("a cited quote says so when the owner message is gone", async ({ page }) => {
  await withCitedMessage(
    page,
    { total: 60, originalSeq: 2 },
    async ({ server, removeOriginal }) => {
      removeOriginal();
      const quote = await openCard(page, server);
      await quote.click();
      await expect(notice(page)).toHaveText(/원래 메시지가 이 대화에 없습니다/, {
        timeout: 10_000,
      });
      await expect(page.locator('[data-testid^="bot-chat-msg-"]:focus')).toHaveCount(0);
    },
  );
});

test("a cited quote stops after a bounded search and continues on the next press", async ({
  page,
}) => {
  await withCitedMessage(page, { total: 640, originalSeq: 2 }, async ({ server }) => {
    const quote = await openCard(page, server);
    await quote.click();
    await expect(notice(page)).toHaveText(/아직 찾지 못했습니다/, { timeout: 30_000 });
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
