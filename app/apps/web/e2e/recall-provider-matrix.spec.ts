import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Locator, test } from "@playwright/test";
import { RECALL_PROVIDERS, readMarkerCalls, recallMarkerBin } from "./support/recall-marker-probe";
import { type E2eServer, startE2eServer } from "./support/server";

test.use({ trace: "off", screenshot: "off", video: "off" });

function enableRecall(server: E2eServer) {
  const path = join(server.home, "settings.json");
  const settings = existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {};
  writeFileSync(
    path,
    JSON.stringify({
      ...settings,
      sessions: { ...settings.sessions, conversationQuote: true, approvedRecall: true },
    }),
  );
}

for (const surface of ["wide", "touch"] as const) {
  test.describe(`recall delivery ${surface}`, () => {
    const touch = surface === "touch";
    test.use({
      viewport: touch ? { width: 390, height: 844 } : { width: 1440, height: 900 },
      hasTouch: touch,
      isMobile: touch,
    });

    for (const provider of RECALL_PROVIDERS) {
      test(`${provider} receives a quote once and an approved memory only until revoked`, async ({
        page,
      }, testInfo) => {
        test.setTimeout(240_000);
        const marker = `SC6RECALL${surface}${provider}`.toUpperCase();
        const instruction = `${marker} keep release notes short`;
        const log = testInfo.outputPath("marker-counts.jsonl");
        writeFileSync(log, "");
        const server = await startE2eServer({
          pinPath: true,
          env: (base, env) => ({
            ...env,
            AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
            AFDESK_TEST_PROVIDER_BIN: recallMarkerBin(base, log, marker),
          }),
        });
        try {
          const api = async (method: string, path: string, data?: unknown) => {
            const response = await page.request.fetch(`${server.url}/api${path}`, {
              method,
              headers: { authorization: `Bearer ${server.token}` },
              data,
            });
            expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
            return response.json();
          };
          const activate = (target: Locator) => (touch ? target.tap() : target.click());
          const expected: number[] = [];
          const delivered = async (sessionId: string, turns: number, count: number) => {
            expected.push(count);
            await expect
              .poll(
                async () => {
                  const detail = await api("GET", `/sessions/${sessionId}`);
                  return detail.turns.map((turn: { status: string }) => turn.status);
                },
                { timeout: 30_000 },
              )
              .toEqual(Array.from({ length: turns }, () => "completed"));
            const { session } = await api("GET", `/sessions/${sessionId}`);
            expect(session.provider).toBe(provider);
            const calls = readMarkerCalls(log);
            expect(calls.map((call) => call.protocol)).toEqual(expected.map(() => provider));
            expect(calls.map((call) => call.args + call.input)).toEqual(expected);
          };

          enableRecall(server);
          await server.restart();
          await page.goto(server.launchUrl);
          await api("POST", "/setup/complete", {});
          const { project } = await api("POST", "/projects", {
            source: { type: "local", path: server.repo },
          });
          await api("PATCH", `/projects/${project.id}`, {
            defaultProvider: provider,
            autonomy: "auto",
          });

          const root = page.getByTestId("new-session");
          const panel = page.getByTestId("recall-memory-panel");
          const openNew = () => page.goto(`${server.url}/projects/${project.id}/new`);
          const send = async (text: string) => {
            await root.getByRole("combobox", { name: /^(Message|메시지)$/ }).fill(text);
            const button = root.getByRole("button", { name: /^(Send|전송|보내기)$/ });
            await expect(button).toBeEnabled();
            await activate(button);
            await expect(page).toHaveURL(/\/sessions\//, { timeout: 30_000 });
            const id = new URL(page.url()).pathname.split("/sessions/")[1]?.split("/")[0] ?? "";
            expect(id).toBeTruthy();
            return id;
          };
          const openSource = async () => {
            await page.goto(`${server.url}/search?q=${marker}&speaker=owner`);
            const hits = page.locator('[data-testid^="recall-owner-hit-"]');
            await expect(hits).toHaveCount(1);
            await activate(hits.getByRole("button", { name: /^(Check original|원문 확인)$/ }));
            await expect(page.getByTestId("recall-source-text")).toHaveText(instruction);
          };

          const source = await api("POST", "/sessions", {
            projectId: project.id,
            role: "agent",
            provider,
            autonomy: "auto",
            input: { text: instruction },
          });
          await delivered(source.session.id, 1, 1);

          await openSource();
          const quote = page.getByRole("button", { name: /^(Quote this time only|이번만 인용)$/ });
          await activate(quote);
          await expect(page.getByTestId("recall-quote-text")).toHaveText(instruction);
          const quoted = await send("quoted request");
          await delivered(quoted, 1, 1);
          await api("POST", `/sessions/${quoted}/messages`, {
            input: { text: "same chat without a quote", attachments: [] },
          });
          await delivered(quoted, 2, 0);

          await openNew();
          await expect(panel).toContainText(/No memory will be added|들어갈 기억이 없습니다/);
          await expect(page.getByTestId("recall-quote-banner")).toHaveCount(0);
          await delivered(await send("next chat without a quote"), 1, 0);

          await openSource();
          await activate(
            page.getByRole("button", { name: /^(Use in next chats too|다음 대화에서도 사용)$/ }),
          );
          const dialog = page.getByTestId("recall-remember-confirm");
          await expect(dialog.getByTestId("recall-remember-exact")).toHaveText(instruction);
          const approval = page.waitForResponse(
            (response) =>
              response.request().method() === "POST" &&
              new URL(response.url()).pathname === "/api/recall/memories",
          );
          await activate(dialog.getByRole("button", { name: /^(Approve|승인)$/ }));
          const approved = await approval;
          expect(approved.status()).toBe(201);
          const memoryId: string = (await approved.json()).memory.memoryId;
          expect(memoryId).toBeTruthy();

          await server.restart();
          await page.goto(server.launchUrl);
          await openNew();
          await expect(panel.getByTestId(`recall-memory-${memoryId}`)).toContainText(instruction);
          const firstRemembered = await send("chat after approval and restart");
          await delivered(firstRemembered, 1, 1);

          await openNew();
          await expect(panel.getByTestId(`recall-memory-${memoryId}`)).toContainText(instruction);
          const secondRemembered = await send("second new chat before revocation");
          expect(secondRemembered).not.toBe(firstRemembered);
          await delivered(secondRemembered, 1, 1);

          await page.goto(`${server.url}/settings/memory`);
          const row = page.getByTestId(`recall-settings-memory-${memoryId}`);
          await activate(row.getByRole("button", { name: /^(Revoke|철회)$/ }));
          const revocation = page.waitForResponse(
            (response) =>
              response.request().method() === "POST" &&
              new URL(response.url()).pathname === `/api/recall/memories/${memoryId}/revoke`,
          );
          await activate(row.getByRole("button", { name: /^(Confirm revoke|철회 확인)$/ }));
          expect((await revocation).status()).toBe(200);
          await openNew();
          await expect(panel).toContainText(/No memory will be added|들어갈 기억이 없습니다/);
          await delivered(await send("chat after revocation"), 1, 0);
        } finally {
          await server.stop();
        }
      });
    }
  });
}
