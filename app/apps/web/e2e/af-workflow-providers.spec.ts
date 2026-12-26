import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("workflowDefaults saves and reads back agy through the real server and AfWorkflowDialog", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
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
