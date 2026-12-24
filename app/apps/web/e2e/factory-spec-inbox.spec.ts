import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import { proxyServer } from "./support/proxied-server";

const issue = (number: number, title: string) => {
  const at = new Date(Date.now() + 60_000).toISOString();
  return {
    number,
    title,
    body: "",
    author: { login: "owner" },
    labels: [],
    state: "OPEN",
    createdAt: at,
    updatedAt: at,
    url: `https://github.com/codeden-e2e/factory-demo/issues/${number}`,
  };
};

test("a spec approved or sent back from the inbox is saved and the card changes", async ({
  page,
}) => {
  const server = await proxyServer(
    await startFactoryServer([
      issue(11, "feat: export the tasks"),
      issue(12, "feat: import the tasks"),
      issue(13, "feat: share the tasks"),
    ]),
  );
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const project = await openFactoryProject(server, page, true);
    const api = `${server.url}/api/projects/${encodeURIComponent(project.id)}`;
    const send = async (method: "POST" | "PUT", path: string, data: object) => {
      const response = await page.request.fetch(`${api}${path}`, { method, headers, data });
      expect(response.ok(), await response.text()).toBe(true);
    };
    await send("PUT", "/vision", { content: "## Goals\n- Ship\n" });
    await send("PUT", "/autonomy", {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 5, maxConcurrentBuilds: 3, specApproval: true },
    });
    await send("POST", "/factory/tick", {});
    const snapshot = await page.request.get(`${server.url}/api/snapshot`, { headers });
    const { inbox } = (await snapshot.json()) as {
      inbox: Array<{ kind: string; title: string; itemId: string }>;
    };
    const itemId = (number: number) => {
      const found = inbox.find((entry) => entry.title.includes(`#${number} `));
      expect(found?.kind).toBe("spec_approval");
      return found?.itemId ?? "";
    };
    const spec = async (number: number) => {
      const response = await page.request.get(`${api}/factory/items/${itemId(number)}`, {
        headers,
      });
      return (await response.json()).item.specApproval;
    };
    const card = (number: number) =>
      page.getByTestId("factory-spec-approval").filter({ hasText: `#${number} ` });

    await page.goto(`${server.url}/inbox`);
    await expect(page.getByTestId("factory-spec-approval")).toHaveCount(3);
    await card(12).getByRole("button", { name: "Approve spec" }).click();
    await expect(card(12).getByTestId("spec-decision")).toHaveCount(0);
    expect(await spec(12)).toMatchObject({ state: "approved", rounds: 0 });

    await card(11).getByRole("button", { name: "Request changes" }).click();
    await card(11).getByLabel("What to change in the spec").fill("Also offer JSON");
    await card(11).getByRole("button", { name: "Send to the agent" }).click();
    const saved = "It isn't sent to the agent automatically yet.";
    await expect(page.getByText(saved).first()).toBeVisible();
    expect(await spec(11)).toMatchObject({ feedback: "Also offer JSON", rounds: 1 });

    const item11 = itemId(11);
    await send("POST", "/factory/tick", {});
    expect(await spec(11)).toMatchObject({ state: "changes_requested" });
    await page.goto(`${server.url}/projects/${project.id}/factory/${item11}`);
    await expect(page.getByTestId("spec-approval")).toContainText(saved);
    await page.getByTestId("factory-retry").click();
    await expect(page.getByTestId("factory-retry")).toHaveCount(0);
    await expect(page.getByTestId("spec-approval")).toContainText(
      "If spec approval is off by then, it starts right away.",
    );
    await send("POST", "/factory/tick", {});
    expect(await spec(11)).toMatchObject({ state: "pending", feedback: "Also offer JSON" });
    await page.goto(`${server.url}/inbox`);
    await expect(card(11).getByRole("button", { name: "Approve spec" })).toBeEnabled();

    await page.goto(`${server.url}/projects/${project.id}/factory/${item11}`);
    await page.getByRole("button", { name: "Request changes" }).click();
    const words = page.getByLabel("What to change in the spec");
    await words.fill("Also offer CSV");
    let refused = 0;
    const read = `/api/projects/${encodeURIComponent(project.id)}/factory/items/${item11}`;
    const allowRead = server.onPageRequest(read, () => {
      refused += 1;
      return { status: 503, body: "{}" };
    });
    await expect
      .poll(
        async () => {
          await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
          return refused;
        },
        { timeout: 40_000 },
      )
      .toBeGreaterThanOrEqual(3);
    await page.waitForLoadState("networkidle");
    await expect(words).toHaveValue("Also offer CSV");
    allowRead();

    await page.goto(`${server.url}/projects/${project.id}/factory/${itemId(12)}`);
    await expect(page.getByTestId("spec-approval")).toContainText("Approved by you");

    await send("POST", "/kill-switch", { on: true });
    await send("POST", `/factory/items/${itemId(13)}/spec`, { decision: "approve" });
    await page.goto(`${server.url}/inbox`);
    await expect(card(13).getByTestId("spec-outcome")).toContainText("Approved by you");
    await expect(card(13).getByRole("button", { name: "Approve spec" })).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
