import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

for (const width of [390, 1440]) {
  for (const mode of ["steer", "queue", "stop_and_send"]) {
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
appendFileSync(marker, first ? 'A' : 'B');
if (first) {
  const deadline = Date.now() + 30000;
  while (!existsSync(marker + '.release') && Date.now() < deadline) await setTimeout(25);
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
        await api(`${room}/messages`, {
          content: "첫 번째 요청",
          replyTarget: { mode: "bot", botId: members[0] },
        });
        await expect.poll(() => existsSync(marker)).toBe(true);
        await page.goto(`${server.url}/bots?room=check-send`);
        const input = page.getByTestId("room-composer-input");
        await page.getByTestId("room-reply-target-pill").click();
        await page.getByTestId("room-reply-option-bot-beta-bot").click();
        await input.fill("두 번째 요청");
        const replace = page.getByRole("button", { name: "답변 중단 후 보내기" });
        await expect(replace).toBeEnabled();
        await replace.scrollIntoViewIfNeeded();
        const rect = await replace.boundingBox();
        expect(rect?.x).toBeGreaterThanOrEqual(0);
        expect((rect?.x ?? 0) + (rect?.width ?? 0)).toBeLessThanOrEqual(width);
        await page.screenshot({ path: info.outputPath("choices.png") });
        const pending = page.waitForResponse(
          (r) => r.request().method() === "POST" && r.url().endsWith(`/${room}/messages`),
        );
        if (mode === "steer") await input.press("Enter");
        else if (mode === "queue")
          await page.getByRole("button", { name: "대기열에 추가" }).click();
        else await replace.click();
        const response = await pending;
        expect(response.status(), await response.text()).toBe(200);
        expect(response.request().postDataJSON().sendMode).toBe(mode);
        if (mode === "stop_and_send")
          await expect.poll(() => readFileSync(marker, "utf8")).toBe("AB");
        writeFileSync(`${marker}.release`, "ok");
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
          "두 번째 요청",
        ]);
        expect(readFileSync(marker, "utf8")).toBe("AB");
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
