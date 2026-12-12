import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

for (const width of [390, 1440]) {
  for (const mode of [
    "steer",
    "queue",
    "stop_and_send",
    "stop",
    "resume-budget",
    "resume-loop",
    "resume-race",
    "resume-archive",
    "estopped",
    "signed-out",
    "offline",
    "cloned-tab",
  ]) {
    test(`room ${mode} at ${width}px delivers each owner request once`, async ({ page }, info) => {
      let marker = "";
      const server = await startE2eServer({
        pinPath: true,
        env: (base, env) => {
          marker = join(base, "calls");
          const bin = join(base, "provider.mjs");
          writeFileSync(
            bin,
            `#!${process.execPath}
import {appendFileSync, existsSync} from 'node:fs';
import {setTimeout} from 'node:timers/promises';
const marker = ${JSON.stringify(marker)};
const first = !existsSync(marker);
if (first) appendFileSync(marker + '.pid', String(process.pid));
else if (!existsSync(marker + '.finished')) appendFileSync(marker + '.early', 'B');
appendFileSync(marker, first ? 'A' : 'B');
if (first) {
  const deadline = Date.now() + 30000;
  while (!existsSync(marker + '.release') && Date.now() < deadline) await setTimeout(25);
  appendFileSync(marker + '.finished', 'A');
}
console.log(JSON.stringify({type:'result',subtype:'success',session_id:first?'first':'second',result:first?'ALPHA_DONE':'BETA_DONE'}));
`,
            { mode: 0o755 },
          );
          return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
        },
      });
      try {
        const api = async (path: string, data?: object, method = data ? "POST" : "GET") => {
          const response = await page.request.fetch(`${server.url}/api/${path}`, {
            method,
            data,
            headers: { authorization: `Bearer ${server.token}` },
          });
          expect(response.ok(), `${path}: ${response.status()} ${await response.text()}`).toBe(
            true,
          );
          return response.json();
        };
        await api("setup/complete", {});
        await api(
          "settings",
          {
            providers: {
              allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
            },
          },
          "PATCH",
        );
        const members = ["alpha-bot", "beta-bot"];
        for (const id of members) {
          await api("bots", {
            botId: id,
            slug: id,
            displayName: id,
            role: "writer",
            agentHarness: "claude",
            model: discoveredModel,
            instructionsMd: "Answer briefly.",
          });
        }
        const room = "bots/rooms/check-send";
        await api("bots/rooms", {
          roomId: "check-send",
          name: "전송 검증",
          mode: "coordinator",
          coordinatorBotId: members[0],
          members,
        });
        await page.setViewportSize({ width, height: 900 });
        await page.goto(server.launchUrl);
        if (mode === "cloned-tab") {
          await page.goto(`${server.url}/bots?room=check-send`);
          const input = page.getByTestId("room-composer-input");
          await input.fill("첫 번째 탭");
          const popup = page.waitForEvent("popup");
          await page.evaluate(() => {
            window.open(location.href, "_blank");
          });
          const other = await popup;
          const otherInput = other.getByTestId("room-composer-input");
          await otherInput.fill("두 번째 탭");
          const routePath = `**/${room}/messages`;
          let first = "";
          await page.route(routePath, (route) => {
            first = route.request().postData() ?? "";
            return route.abort("failed");
          });
          await input.press("Enter");
          const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
          await expect(retry).toBeEnabled();
          expect(first).not.toBe("");
          await otherInput.press("Enter");
          await expect.poll(() => existsSync(marker)).toBe(true);
          writeFileSync(`${marker}.release`, "ok");
          await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
          await expect(otherInput).toHaveValue("");
          await other.close();
          await page.unroute(routePath);
          await page.reload();
          await expect(input).toHaveValue("첫 번째 탭");
          const retried = page.waitForRequest(
            (req) => req.method() === "POST" && req.url().endsWith(`/${room}/messages`),
          );
          await retry.click();
          expect((await retried).postData()).toBe(first);
          await expect.poll(() => readFileSync(marker, "utf8")).toBe("AB");
          return;
        }
        if (mode === "signed-out" || mode === "offline") {
          await page.goto(`${server.url}/bots?room=check-send`);
          const input = page.getByTestId("room-composer-input");
          await input.fill("별도 전송");
          const matches = (url: string) => url.endsWith(`/${room}/messages`);
          if (mode === "signed-out") {
            await page.context().clearCookies();
            const denied = page.waitForResponse(
              (r) => matches(r.url()) && r.request().method() === "POST",
            );
            await input.press("Enter");
            expect([401, 403]).toContain((await denied).status());
            expect((await api(room)).messages).toEqual([]);
            expect(existsSync(marker)).toBe(false);
            return;
          }
          const requests: string[] = [];
          page.on("request", (req) => {
            if (matches(req.url()) && req.method() === "POST") requests.push(req.postData() ?? "");
          });
          await page.context().setOffline(true);
          await input.press("Enter");
          const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
          await expect(retry).toBeEnabled();
          expect(existsSync(marker)).toBe(false);
          await page.context().setOffline(false);
          await page.reload();
          await retry.click();
          await expect.poll(() => existsSync(marker)).toBe(true);
          expect(requests[1]).toBe(requests[0]);
          writeFileSync(`${marker}.release`, "ok");
          await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
          await expect(input).toHaveValue("");
          await input.fill("별도 전송");
          await input.press("Enter");
          await expect.poll(() => readFileSync(marker, "utf8")).toBe("AB");
          expect(JSON.parse(requests[2] ?? "").clientMessageId).not.toEqual(
            JSON.parse(requests[0] ?? "").clientMessageId,
          );
          expect(
            (await api(room)).messages.filter(
              (m: { senderRole: string }) => m.senderRole === "user",
            ),
          ).toHaveLength(2);
          return;
        }
        if (mode.startsWith("resume") || mode === "estopped") {
          const state =
            mode === "estopped"
              ? "ESTOPPED"
              : mode === "resume-budget"
                ? "HALTED_BUDGET"
                : "HALTED_LOOP";
          const halted = await api(`${room}/halt`, { state });
          expect(halted.state).toBe(state);
          await page.goto(`${server.url}/bots?room=check-send`);
          const input = page.getByTestId("room-composer-input");
          const resume = page.getByRole("button", { name: "재개하고 보내기" });
          const path = `/${room}/messages`;
          const posts: unknown[] = [];
          page.on("request", (req) => {
            if (req.method() === "POST" && req.url().endsWith(path)) posts.push(req.postDataJSON());
          });
          await input.fill("보존할 초안");
          await input.press("Enter");
          await expect(input).toHaveValue("보존할 초안");
          expect((await api(room)).messages).toEqual([]);
          expect(existsSync(marker)).toBe(false);
          expect(posts).toEqual([]);
          if (mode === "estopped") {
            await expect(resume).toHaveCount(0);
            await expect(page.getByTestId("room-composer-submit-btn")).toBeDisabled();
            return;
          }
          await page.getByTestId("room-reply-target-pill").click();
          await page.getByTestId("room-reply-option-bot-beta-bot").click();
          await page.getByTestId("room-file-input").setInputFiles({
            name: "resume.txt",
            mimeType: "text/plain",
            buffer: Buffer.from("resume bytes"),
          });
          await expect(page.getByText("resume.txt", { exact: true })).toBeVisible();
          const race = mode === "resume-race";
          const archive = mode === "resume-archive";
          if (race || archive) {
            await page.route(`**${path}`, async (route) => {
              if (route.request().method() === "POST" && archive) {
                await api(`${room}/archive`, { turnSeq: halted.turnSeq });
              } else if (route.request().method() === "POST") {
                await api(`${room}/messages`, {
                  content: "다른 기기",
                  resume: true,
                  turnSeq: halted.turnSeq,
                  replyTarget: { mode: "bot", botId: members[0] },
                });
                await expect.poll(() => existsSync(marker)).toBe(true);
              }
              await route.continue();
            });
          }
          await resume.scrollIntoViewIfNeeded();
          const bounds = await resume.boundingBox();
          expect(bounds?.x).toBeGreaterThanOrEqual(0);
          expect((bounds?.x ?? 0) + (bounds?.width ?? 0)).toBeLessThanOrEqual(width);
          await page.screenshot({ path: info.outputPath("resume.png") });
          const pending = page.waitForResponse(
            (r) => r.request().method() === "POST" && r.url().endsWith(path),
          );
          await resume.click();
          const response = await pending;
          expect(response.status()).toBe(race || archive ? 409 : 200);
          expect(posts).toMatchObject([
            {
              content: "보존할 초안",
              resume: true,
              turnSeq: halted.turnSeq,
              replyTarget: { mode: "bot", botId: members[1] },
              attachments: [{ name: "resume.txt" }],
            },
          ]);
          if (archive) {
            await expect(resume).toHaveCount(0);
            const saved = await api(room);
            expect([saved.state, saved.messages, existsSync(marker)]).toEqual([
              "ARCHIVED",
              [],
              false,
            ]);
            await page.reload();
            await expect(page.getByTestId("bot-workspace")).toBeVisible();
            await expect(resume).toHaveCount(0);
            expect(posts).toHaveLength(1);
            return;
          }
          if (race) {
            expect((await response.json()).error.code).toBe("turn_seq_conflict");
            await expect(page.getByText("resume.txt", { exact: true })).toBeVisible();
          }
          writeFileSync(`${marker}.release`, "ok");
          await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
          await expect(page.getByTestId("room-thread-view")).toContainText("ALPHA_DONE");
          await expect(input).toHaveValue(race ? "보존할 초안" : "");
          expect((await api(room)).messages).toMatchObject([
            { content: race ? "다른 기기" : "보존할 초안\n\n[첨부: resume.txt]" },
            { senderBotId: race ? members[0] : members[1] },
          ]);
          expect(posts).toHaveLength(1);
          expect(readFileSync(marker, "utf8")).toBe("A");
          return;
        }
        await api(`${room}/messages`, {
          content: "첫 번째 요청",
          replyTarget: { mode: "bot", botId: members[0] },
        });
        await expect.poll(() => existsSync(marker)).toBe(true);
        await page.goto(`${server.url}/bots?room=check-send`);
        const initial = await api(room);
        const firstPid = readFileSync(`${marker}.pid`, "utf8");
        expect(spawnSync("ps", ["-p", firstPid, "-o", "pid="]).status).toBe(0);
        const assertCancelled = async () => {
          await expect.poll(() => spawnSync("ps", ["-p", firstPid, "-o", "pid="]).status).toBe(1);
          expect(existsSync(`${marker}.finished`)).toBe(false);
        };
        if (mode === "stop") {
          const stopping = page.waitForResponse(
            (r) => r.request().method() === "POST" && r.url().endsWith(`/${room}/stop`),
          );
          await page.getByTestId("room-composer-stop-btn").click();
          const stopped = await stopping;
          expect(stopped.status()).toBe(200);
          expect(stopped.request().postDataJSON().turnSeq).toBe(initial.turnSeq);
          await assertCancelled();
          const current = await api(room);
          expect([
            current.state,
            current.haltReason,
            current.messages,
            readFileSync(marker, "utf8"),
          ]).toEqual(["HALTED_LOOP", "manual_halt", initial.messages, "A"]);
          await expect(
            page.getByTestId("room-fsm-states").locator('[data-active="true"]'),
          ).toHaveText("직접 멈춤");
          await expect(page.getByTestId("room-composer-stop-btn")).toHaveCount(0);
          await expect(page.getByTestId("room-thread-view")).not.toContainText("ALPHA_DONE");
          const cards = page.getByTestId("room-owner-cards");
          await expect(cards).toContainText("직접 멈춤");
          await expect(cards).not.toContainText(/반복 중단|manual_halt/);
          await cards.scrollIntoViewIfNeeded();
          await page.screenshot({ path: info.outputPath("stopped.png") });
          return;
        }
        const input = page.getByTestId("room-composer-input");
        await page.getByTestId("room-reply-target-pill").click();
        await page.getByTestId("room-reply-option-bot-beta-bot").click();
        await input.fill("두 번째 요청");
        await page.getByTestId("room-file-input").setInputFiles({
          name: "second.txt",
          mimeType: "text/plain",
          buffer: Buffer.from("second bytes"),
        });
        await expect(page.getByText("second.txt", { exact: true })).toBeVisible();
        const replace = page.getByRole("button", { name: "답변 중단 후 보내기" });
        await expect(replace).toBeEnabled();
        await replace.scrollIntoViewIfNeeded();
        const rect = await replace.boundingBox();
        expect(rect?.x).toBeGreaterThanOrEqual(0);
        expect((rect?.x ?? 0) + (rect?.width ?? 0)).toBeLessThanOrEqual(width);
        await page.screenshot({ path: info.outputPath("choices.png") });
        let firstRequest: string | null = null;
        let firstId: string | undefined;
        await page.route(`**/${room}/messages`, async (route) => {
          if (route.request().method() !== "POST" || firstRequest !== null) {
            await route.continue();
            return;
          }
          firstRequest = route.request().postData();
          const delivered = await route.fetch();
          expect(delivered.status()).toBe(200);
          const original = await delivered.json();
          firstId = original.queueItem?.queueId ?? original.message?.messageId;
          await route.abort("failed");
        });
        const pending = page.waitForResponse(
          (r) => r.request().method() === "POST" && r.url().endsWith(`/${room}/messages`),
        );
        if (mode === "steer") await input.press("Enter");
        else if (mode === "queue")
          await page.getByRole("button", { name: "대기열에 추가" }).click();
        else await replace.click();
        const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
        await expect(retry).toBeEnabled();
        await expect(input).toHaveValue("두 번째 요청");
        await expect(input).toBeDisabled();
        expect(firstId).toBeTruthy();
        expect(JSON.parse(firstRequest ?? "").roomSendScope).toBe(initial.roomSendScope);
        if (width === 390) {
          await page.reload();
          await expect(retry).toBeEnabled();
          await expect(input).toHaveValue("두 번째 요청");
          await expect(page.getByText("second.txt", { exact: true })).toBeVisible();
        }
        await retry.scrollIntoViewIfNeeded();
        await page.screenshot({ path: info.outputPath("retry.png") });
        await retry.click();
        const response = await pending;
        expect(response.request().postData()).toBe(firstRequest);
        expect(response.request().postDataJSON().clientMessageId).toBeTruthy();
        expect(response.status(), await response.text()).toBe(200);
        expect(response.request().postDataJSON().sendMode).toBe(mode);
        const ack = await response.json();
        expect(ack.duplicate).toBe(true);
        expect(ack.queueItem?.queueId ?? ack.message?.messageId).toBe(firstId);
        expect(ack.queued).toBe(mode === "queue");
        expect(ack.steered).toBe(mode === "steer");
        if (mode === "stop_and_send") {
          expect(ack.activeChainId).not.toBe(initial.activeChainId);
          await expect(page.getByText("이전 답변을 중단하고 새 요청을 보냈어요.")).toBeVisible();
          await assertCancelled();
        } else {
          expect(ack.activeChainId).toBe(initial.activeChainId);
          if (mode === "queue") {
            await expect(page.getByText("대기열에 추가했어요.")).toBeVisible();
            const queued = await api(room);
            expect([queued.queuedCount, queued.messages]).toEqual([1, initial.messages]);
          }
          expect(readFileSync(marker, "utf8")).toBe("A");
          writeFileSync(`${marker}.release`, "ok");
        }
        const expected = mode === "stop_and_send" ? ["beta-bot"] : members;
        await expect
          .poll(async () => {
            const current = await api(room);
            return [
              current.state,
              current.messages
                .map((m: { senderBotId: string | null }) => m.senderBotId)
                .filter(Boolean),
            ];
          })
          .toEqual(["COMPLETED", expected]);
        const messages = (await api(room)).messages as { content: string; senderRole: string }[];
        expect(messages.filter((m) => m.senderRole === "user").map((m) => m.content)).toEqual([
          "첫 번째 요청",
          "두 번째 요청\n\n[첨부: second.txt]",
        ]);
        expect(readFileSync(marker, "utf8")).toBe("AB");
        const uploads = readdirSync(server.home, { recursive: true, withFileTypes: true }).filter(
          (entry) => entry.isFile() && entry.parentPath.includes("chat-attachments"),
        );
        expect(uploads).toHaveLength(1);
        expect(readFileSync(join(uploads[0]!.parentPath, uploads[0]!.name), "utf8")).toBe(
          "second bytes",
        );
        expect(existsSync(`${marker}.finished`)).toBe(mode !== "stop_and_send");
        if (mode === "queue") expect(existsSync(`${marker}.early`)).toBe(false);
        const view = page.getByTestId("room-thread-view");
        await expect(view).toContainText("BETA_DONE");
        if (mode === "stop_and_send") await expect(view).not.toContainText("ALPHA_DONE");
        else await expect(view).toContainText("ALPHA_DONE");
        await page.screenshot({ path: info.outputPath("completed.png") });
      } finally {
        await server.stop();
      }
    });
  }
}
