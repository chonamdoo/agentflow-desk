import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Locator, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { RECALL_PROVIDERS, readMarkerCalls, recallMarkerBin } from "./support/recall-marker-probe";
import { type E2eServer, startE2eServer } from "./support/server";

test.use({ trace: "off", screenshot: "off", video: "off" });

function setRecall(server: E2eServer, approvedRecall: boolean) {
  const path = join(server.home, "settings.json");
  const settings = existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {};
  writeFileSync(
    path,
    JSON.stringify({
      ...settings,
      sessions: { ...settings.sessions, conversationQuote: true, approvedRecall },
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
      test(`${provider} receives a quote once and an approved memory only until revoked, across offline and restart`, async ({
        page,
      }, testInfo) => {
        test.setTimeout(300_000);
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
            const { session, items } = await api("GET", `/sessions/${sessionId}`);
            expect(session.provider).toBe(provider);
            const kinds: string[] = items.map((row: { item: { kind: string } }) => row.item.kind);
            expect(kinds).toContain("assistant_message");
            expect(
              kinds.filter((kind) => kind === "tool_call" || kind === "approval_request"),
            ).toEqual([]);
            const calls = readMarkerCalls(log);
            expect(calls.map((call) => call.protocol)).toEqual(expected.map(() => provider));
            expect(calls.map((call) => call.args + call.input)).toEqual(expected);
          };

          setRecall(server, true);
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
          const input = root.getByRole("combobox", { name: /^(Message|메시지)$/ });
          const starts: string[] = [];
          page.on("request", (request) => {
            const path = new URL(request.url()).pathname;
            if (request.method() === "POST" && path === "/api/sessions") starts.push(path);
          });
          const draftHeld = async (text: string, startsBefore: number) => {
            await expectComposerValue(input, text);
            await expect(page).toHaveURL(new RegExp(`/projects/${project.id}/new`));
            expect(starts).toHaveLength(startsBefore);
            expect(readMarkerCalls(log)).toHaveLength(expected.length);
          };
          const button = root.getByRole("button", { name: /^(Send|전송|보내기)$/ });
          const refusedOffline = async (
            text: string,
            startsBefore: number,
            expectRefusal: () => Promise<void>,
          ) => {
            await expect(button).toBeDisabled();
            const offlineNotice = root.getByTestId("draft-policy");
            await expect(offlineNotice).toContainText(/offline|오프라인/i);
            await expect(offlineNotice).toBeVisible();
            expect(await page.evaluate(() => navigator.onLine)).toBe(false);
            const control = touch ? button : input;
            const activation = await control.evaluateHandle(
              (node, type) => {
                const seen = { trusted: false, prevented: false };
                window.addEventListener(
                  type,
                  (event) => {
                    if (!(event.target instanceof Node)) return;
                    if (event instanceof PointerEvent) {
                      const rect = node.getBoundingClientRect();
                      if (
                        event.pointerType !== "touch" ||
                        !(
                          node.contains(event.target) ||
                          (getComputedStyle(node).pointerEvents === "none" &&
                            event.target === node.parentElement &&
                            node.parentElement?.matches(".message-send"))
                        ) ||
                        event.clientX < rect.left ||
                        event.clientX > rect.right ||
                        event.clientY < rect.top ||
                        event.clientY > rect.bottom
                      )
                        return;
                    } else if (!node.contains(event.target)) return;
                    seen.trusted = event.isTrusted;
                    seen.prevented = event.defaultPrevented;
                  },
                  { once: true, capture: type === "pointerdown" },
                );
                return seen;
              },
              touch ? "pointerdown" : "keydown",
            );
            if (touch) {
              await button.scrollIntoViewIfNeeded();
              const bounds = await button.boundingBox();
              if (!bounds) throw new Error("Missing submit target");
              await page.touchscreen.tap(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
            } else {
              await input.press("Enter");
            }
            await expect.poll(() => activation.evaluate((seen) => seen.trusted)).toBe(true);
            if (!touch) expect(await activation.evaluate((seen) => seen.prevented)).toBe(true);
            await expectRefusal();
            await expect(button).toBeDisabled();
            await expect(offlineNotice).toBeVisible();
            await draftHeld(text, startsBefore);
          };
          const submit = async (startsBefore = starts.length) => {
            await expect(button).toBeEnabled();
            expect(starts).toHaveLength(startsBefore);
            expect(readMarkerCalls(log)).toHaveLength(expected.length);
            await activate(button);
            await expect(page).toHaveURL(/\/sessions\//, { timeout: 30_000 });
            const id = new URL(page.url()).pathname.split("/sessions/")[1]?.split("/")[0] ?? "";
            expect(id).toBeTruthy();
            return id;
          };
          const send = async (text: string) => {
            await input.fill(text);
            return submit();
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
          await input.fill("quoted request");
          await expect(button).toBeEnabled();
          const startsBeforeQuoteOffline = starts.length;
          await page.context().setOffline(true);
          const quoteRefusal = async () => {
            const reason = page.getByTestId("recall-quote-reason");
            await expect(reason).toHaveAttribute("data-reason", "offline");
            await expect(reason).toHaveText(
              /^(Disconnected from the server|서버와 연결이 끊겨 확인할 수 없습니다)$/,
            );
            await expect(reason).toBeVisible();
          };
          await quoteRefusal();
          await refusedOffline("quoted request", startsBeforeQuoteOffline, quoteRefusal);
          await page.context().setOffline(false);
          await expect(page.getByTestId("recall-quote-text")).toHaveText(instruction, {
            timeout: 30_000,
          });
          await expect(page.getByTestId("recall-quote-reason")).toHaveCount(0);
          await draftHeld("quoted request", startsBeforeQuoteOffline);
          const quoted = await submit(startsBeforeQuoteOffline);
          await delivered(quoted, 1, 1);
          expect(starts).toHaveLength(startsBeforeQuoteOffline + 1);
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

          const memoryStatus = async () => {
            const { items } = await api("GET", `/recall/memories?projectId=${project.id}`);
            return items.find((item: { memoryId: string }) => item.memoryId === memoryId)?.status;
          };
          await openNew();
          await expect(panel.getByTestId(`recall-memory-${memoryId}`)).toContainText(instruction);
          const openDraft = "draft opened before revocation";
          await input.fill(openDraft);

          const settings = await page.context().newPage();
          await settings.goto(`${server.url}/settings/memory`);
          const row = settings.getByTestId(`recall-settings-memory-${memoryId}`);
          const confirm = row.getByRole("button", { name: /^(Confirm revoke|철회 확인)$/ });
          const openConfirm = async () => {
            await activate(row.getByRole("button", { name: /^(Revoke|철회)$/ }));
            await expect(confirm).toBeEnabled();
          };
          const revokeResponse = () =>
            settings.waitForResponse(
              (response) =>
                response.request().method() === "POST" &&
                new URL(response.url()).pathname === `/api/recall/memories/${memoryId}/revoke`,
            );
          await openConfirm();
          setRecall(server, false);
          const refusal = revokeResponse();
          await activate(confirm);
          expect((await refusal).status()).toBe(503);
          await expect(row.getByTestId("recall-settings-failure")).toHaveAttribute(
            "data-reason",
            "disabled",
          );
          await expect(row).toHaveAttribute("data-status", "active");
          setRecall(server, true);
          expect(await memoryStatus()).toBe("active");
          await settings.reload();
          await openConfirm();

          await expect(button).toBeEnabled();
          const startsBeforeMemoryOffline = starts.length;
          await page.context().setOffline(true);
          await expect(settings.getByTestId("recall-settings-unavailable")).toHaveAttribute(
            "data-reason",
            "offline",
          );
          await expect(confirm).toBeDisabled();
          await expect(panel.getByTestId("recall-memory-unavailable")).toHaveAttribute(
            "data-reason",
            "offline",
          );
          const offlineToast = page
            .locator("[data-sonner-toast]")
            .filter({ hasText: "Couldn't start the session" })
            .filter({ hasText: /You are offline\.|오프라인 상태입니다\./ });
          await expect(offlineToast).toHaveCount(0);
          await refusedOffline(openDraft, startsBeforeMemoryOffline, async () => {
            await expect(panel.getByTestId("recall-memory-unavailable")).toBeVisible();
            await expect(offlineToast).toHaveCount(0);
          });
          await page.context().setOffline(false);
          await expect(confirm).toBeEnabled({ timeout: 30_000 });
          await expect(panel.getByTestId(`recall-memory-${memoryId}`)).toContainText(instruction, {
            timeout: 30_000,
          });
          await expect(panel.getByTestId("recall-memory-unavailable")).toHaveCount(0);
          await expect(page.getByTestId("recall-quote-banner")).toHaveCount(0);
          expect(await memoryStatus()).toBe("active");
          await draftHeld(openDraft, startsBeforeMemoryOffline);

          const revocation = revokeResponse();
          await activate(confirm);
          expect((await revocation).status()).toBe(200);
          await expect(row).toHaveAttribute("data-status", "revoked");
          expect(await memoryStatus()).toBe("revoked");
          await settings.close();

          await draftHeld(openDraft, startsBeforeMemoryOffline);
          await delivered(await submit(startsBeforeMemoryOffline), 1, 0);
          expect(starts).toHaveLength(startsBeforeMemoryOffline + 1);

          await server.restart();
          await page.goto(server.launchUrl);
          expect(await memoryStatus()).toBe("revoked");
          await openNew();
          await expect(panel).toContainText(/No memory will be added|들어갈 기억이 없습니다/);
          await delivered(await send("chat after revocation and restart"), 1, 0);
        } finally {
          await server.stop();
        }
      });
    }
  });
}
