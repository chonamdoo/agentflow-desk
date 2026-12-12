import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Settings, Snapshot } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

for (const viewport of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
]) {
  for (const provider of ["claude", "codex", "agy"]) {
    test(`model settings repair and reconnect: ${provider} ${viewport.width}`, async ({ page }) => {
      await page.setViewportSize(viewport);
      const favorite = { provider, model: "keep", effort: "high", accountId: `default:${provider}` };
      const legacy = {
        version: 1,
        theme: "dark",
        setupCompleted: true,
        providers: { allowlist: [] },
        models: {
          custom: { [provider]: ["legacy", { id: "keep" }] },
          hidden: { [provider]: [7, "hidden"] },
          favorites: [favorite, { provider, model: "" }],
        },
      };
      const server = await startE2eServer({
        env: (base, env) => {
          writeFileSync(join(base, "home", "settings.json"), JSON.stringify(legacy));
          return { ...env, AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1" };
        },
      });
      try {
        const headers = { authorization: `Bearer ${server.token}` };
        const url = `${server.url}/api/settings`;
        const getSettings = async () => {
          const response = await page.request.get(url, { headers });
          await expect(response).toBeOK();
          return Settings.parse(await response.json());
        };
        const initial = await getSettings();
        expect(initial.appearance.theme).toBe("dark");
        expect(initial.models).toEqual({
          custom: { [provider]: [{ id: "legacy" }, { id: "keep" }] },
          hidden: { [provider]: ["hidden"] },
          favorites: [favorite],
        });
        await page.goto(server.launchUrl);
        await page.goto(`${server.url}/settings/providers`);
        const section = page.getByTestId("provider-accounts-section");
        await expect(section).toBeVisible();

        const file = join(server.home, "settings.json");
        const before = readFileSync(file, "utf8");
        const custom = { [provider]: [{ id: "x" }] };
        for (const patch of [
          { schemaVersion: 2, models: { custom } },
          { models: { custom: { [provider]: ["x"] } } },
          { models: { custom, hidden: { [provider]: [7] } } },
          { models: { custom, favorites: [{ ...favorite, accountId: null }] } },
        ]) {
          const rejected = await page.request.patch(url, {
            headers,
            data: { version: 1, theme: "light", ...patch },
          });
          expect(rejected.status()).toBe(400);
          expect((await rejected.json()).error.code).toBe("invalid_settings_patch");
          expect(readFileSync(file, "utf8")).toBe(before);
          expect(await getSettings()).toEqual(initial);
        }

        const repair = { custom, hidden: { [provider]: ["other"] } };
        const response = await page.request.patch(url, {
          headers,
          data: { version: 1, schemaVersion: 1, models: repair },
        });
        expect(response.status()).toBe(200);
        const saved = Settings.parse(await response.json());
        expect(saved.models).toEqual({ ...repair, favorites: [favorite] });
        expect(saved.appearance.theme).toBe("dark");
        expect(Settings.parse(JSON.parse(readFileSync(file, "utf8")))).toEqual(saved);

        const [snapshot] = await Promise.all([
          page.waitForResponse((res) => new URL(res.url()).pathname === "/api/snapshot"),
          page.reload(),
        ]);
        expect(snapshot.status()).toBe(200);
        expect(Snapshot.parse(await snapshot.json()).settings).toEqual(saved);
        await expect(section).toBeVisible();
      } finally {
        await server.stop();
      }
    });
  }
}
