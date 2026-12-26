import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("workflowDefaults saves and reads back agy through the real server and AfWorkflowDialog", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    const baseAf = join(server.afStateDir, "af-base");
    writeFileSync(baseAf, readFileSync(server.afBin));
    chmodSync(baseAf, 0o755);
    writeFileSync(
      server.afBin,
      [
        "#!/bin/sh",
        'if [ "$1" = capabilities ]; then',
        `  printf '{"schema":1,"version":"2.5.0","capabilities":{"stage_models":{"supported":true,"syntax":"stage_model_flag"}}}\\n'`,
        "  exit 0",
        "fi",
        'if [ "$1" = --version ]; then',
        "  printf 'af 2.5.0\\n'",
        "  exit 0",
        "fi",
        `exec '${baseAf.replaceAll("'", "'\\''")}' "$@"`,
        "",
      ].join("\n"),
      { mode: 0o755 },
    );
    await server.restart();

    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = await created.json();

    const initialSnapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    expect(initialSnapshot.capabilities?.items?.["af.stage_models"]?.state).toBe("available");
    const registeredIds = (initialSnapshot.providers as Array<{ id: string }>).map((p) => p.id);
    expect(registeredIds).toContain("agy");

    const patchRes = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: {
        appearance: { language: "ko" },
        af: {
          workflowDefaults: {
            "core-stage1": {
              provider: "agy",
              model: "gemini-2.5-pro",
              effort: "high",
            },
          },
        },
      },
    });
    expect(patchRes.ok(), await patchRes.text()).toBe(true);

    const roundtripSnapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    expect(roundtripSnapshot.settings.af.workflowDefaults["core-stage1"]).toEqual({
      provider: "agy",
      model: "gemini-2.5-pro",
      effort: "high",
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await page.getByTestId("af-action-edit-workflows").click();
    await expect(page.getByTestId("af-workflow-dialog")).toBeVisible();
    for (const id of registeredIds) {
      await expect(page.getByTestId(`af-wf-default-provider-${id}`)).toBeVisible();
    }
    await expect(page.getByTestId("af-workflow-item-model-core-stage1")).toContainText(
      "gemini-2.5-pro",
    );

    const evidDir = process.env.AF_EVIDENCE_DIR ?? "";
    if (evidDir) mkdirSync(evidDir, { recursive: true });
    const measurements: Record<string, { overflowX: number }> = {};
    for (const width of [320, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate((mode) => {
          document.documentElement.classList.toggle("dark", mode === "dark");
          document.documentElement.style.colorScheme = mode;
        }, theme);
        await page.waitForTimeout(150);
        const overflowX = await page.evaluate(() =>
          Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        );
        expect(overflowX).toBe(0);
        measurements[`${width}-${theme}`] = { overflowX };
        if (evidDir) {
          await page.screenshot({
            path: join(evidDir, `workflow-providers-${width}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
    }
    if (evidDir) {
      writeFileSync(
        join(evidDir, "measurements.json"),
        `${JSON.stringify(measurements, null, 2)}\n`,
      );
    }

    const clearRes = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: {
        af: {
          workflowDefaults: {
            "core-stage1": null,
          },
        },
      },
    });
    expect(clearRes.ok(), await clearRes.text()).toBe(true);

    const clearedSnapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    expect(clearedSnapshot.settings.af.workflowDefaults["core-stage1"]).toBeUndefined();
  } finally {
    await server.stop();
  }
});
