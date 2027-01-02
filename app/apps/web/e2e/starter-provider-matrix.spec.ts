import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue, readComposerValue } from "./support/composer";
import { providerBin } from "./support/account-probe";
import { startE2eServer } from "./support/server";

for (const surface of ["wide", "touch"]) {
  test.describe(`SC6 ${surface}`, () => {
    const touch = surface === "touch";
    test.use({
      viewport: touch ? { width: 390, height: 844 } : { width: 1440, height: 900 },
      hasTouch: touch,
      isMobile: touch,
    });
    for (const provider of ["claude", "codex", "agy"]) {
      test(`${provider} CLI double only receives the explicit starter send`, async ({
        page,
      }, testInfo) => {
        const log = testInfo.outputPath("calls.txt");
        writeFileSync(log, "");
        const calls = () => readFileSync(log, "utf8").split("\n").filter(Boolean);
        const server = await startE2eServer({
          pinPath: true,
          env: (base, env) => ({
            ...env,
            AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
            AFDESK_TEST_PROVIDER_BIN: providerBin(base, provider, log, "protocol"),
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
          await page.goto(server.launchUrl);
          await api("POST", "/setup/complete", {});
          const { project } = await api("POST", "/projects", {
            source: { type: "local", path: server.repo },
          });
          await api("PATCH", `/projects/${project.id}`, {
            defaultProvider: provider,
            autonomy: "auto",
          });
          const route = `${server.url}/projects/${project.id}/new`;
          const sessions = async () =>
            (await api("GET", "/snapshot")).sessions.filter(
              (s: { projectId: string }) => s.projectId === project.id,
            );
          const posts: string[] = [];
          const starts: unknown[] = [];
          page.on("request", (req) => {
            const path = new URL(req.url()).pathname;
            if (req.method() === "POST" && /^\/api\/sessions(?:\/|$)/.test(path)) {
              posts.push(path);
              if (path === "/api/sessions") starts.push(req.postDataJSON());
            }
          });
          const unsent = async () => {
            expect(await sessions()).toEqual([]);
            expect(posts).toEqual([]);
            expect(calls()).toEqual([]);
          };
          const root = page.getByTestId("new-session");
          const input = root.locator("[data-composer-editor]").first();
          const run = page.getByTestId("starter-card-run_project");
          const send = root.getByRole("button", { name: /^(Send|전송|보내기)$/ });
          const capture = async (state: string) => {
            const dir = process.env.AF_EVIDENCE_DIR;
            if (dir)
              await page.screenshot({
                path: join(dir, `${[surface, provider, state].join("-")}.png`),
              });
          };
          const activate = async (id: string) =>
            touch ? page.getByTestId(id).tap() : page.getByTestId(id).click();
          const { allowlist } = (await api("GET", "/snapshot")).settings.providers;
          expect(allowlist).toEqual(
            expect.arrayContaining([expect.objectContaining({ provider })]),
          );
          await api("PATCH", "/settings", {
            providers: {
              allowlist: [{ provider, model: "unmatched-policy-model", account: "default" }],
            },
          });
          await page.goto(route);
          await activate("new-session-tools-toggle");
          await expect(page.getByTestId("starter-blocked-note")).toHaveAttribute(
            "data-block-kind",
            "policy_blocked",
          );
          await expect(run).toBeDisabled();
          await activate("starter-card-guide");
          await expect(page.getByTestId("new-session-guide")).toBeVisible();
          await activate("starter-guide-close");
          await input.fill("SC6_SYN_BLOCKED");
          await expect(send).toBeDisabled();
          await input.press("Enter");
          await expectComposerValue(input, "SC6_SYN_BLOCKED");
          await capture("blocked");
          await unsent();
          await input.fill("");
          await api("PATCH", "/settings", { providers: { allowlist } });
          await page.goto(route);
          await activate("new-session-tools-toggle");
          await expect(run).toBeEnabled();
          await activate("starter-card-run_project");
          await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
          const template = await readComposerValue(input);
          expect(template.length).toBeGreaterThan(20);
          const text = `${template} SC6_SYN_EDIT`;
          await input.fill(text);
          await expect(send).toBeEnabled();
          await capture("selected");
          await unsent();
          if (touch) await send.tap();
          else await send.click();
          await expect(page).toHaveURL(/\/sessions\//);
          await expect(page.getByText(/^confirmed-/, { exact: true }).first()).toBeVisible();
          const path = new URL(page.url()).pathname;
          const detail = await api("GET", path);
          expect(detail.turns).toHaveLength(1);
          expect(detail.session).toMatchObject({
            projectId: project.id,
            provider,
            autonomy: "auto",
          });
          expect(await sessions()).toMatchObject([{ id: detail.session.id, provider }]);
          expect(
            posts.filter((path) => path !== `/api/sessions/${detail.session.id}/diff`),
          ).toEqual(["/api/sessions"]);
          expect(starts).toMatchObject([
            { projectId: project.id, provider, autonomy: "auto", input: { text } },
          ]);
          for (const key of ["issue", "quoteRefs", "excludeMemoryIds"])
            expect(starts[0]).not.toHaveProperty(key);
          expect(calls()).toEqual([provider]);
          await capture("sent");
        } finally {
          await server.stop();
        }
      });
    }
  });
}
