import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
const auth = () => ({ authorization: `Bearer ${server.token}` });

test.beforeAll(async () => {
  server = await startE2eServer();
});

test.afterAll(async () => {
  await server?.stop();
});

test("disables external publish controls while keeping local draft reassignment", async ({
  page,
}, testInfo) => {
  await page.goto(server.launchUrl);
  const setupRes = await page.request.post(`${server.url}/api/setup/complete`, {
    headers: auth(),
    data: {},
  });
  expect(setupRes.status()).toBeLessThan(300);
  const reportRes = await page.request.post(`${server.url}/api/af/incidents/report`, {
    headers: auth(),
    data: {
      title: "Reassignment",
      summary: "C36 local draft",
      ownerRepo: "desk",
      reproduction: {
        condition: "desk mismatch",
        reproKey: "c36:publish",
        expectedEffect: "safe",
        baseFailedTest: "publish",
        planAuthoredOnly: true,
      },
    },
  });
  expect(reportRes.status()).toBeLessThan(300);
  const { id: draftId } = (await reportRes.json()) as { id: string };
  expect(draftId).toBeTruthy();
  const snapshotRes = await page.request.get(`${server.url}/api/snapshot`, { headers: auth() });
  expect(snapshotRes.status()).toBeLessThan(300);
  const snapshot = (await snapshotRes.json()) as {
    capabilities?: {
      schema?: number;
      items?: Record<string, { state?: string; reason?: string }>;
    };
  };
  expect(snapshot.capabilities?.schema).toBe(1);
  expect(snapshot.capabilities?.items?.["af.incident_publish"]).toMatchObject({
    state: "unavailable",
    reason: "disabled",
  });

  const blockedExternalRequests: string[] = [];
  page.on("request", (req) => {
    const url = req.url();
    if (url.includes("/api/af/incidents/publish") || url.includes("/api/af/incidents/approve")) {
      blockedExternalRequests.push(url);
    }
  });

  await page.goto(`${server.url}/incidents`);
  await page.getByTestId(`incident-item-${draftId}`).click();
  await expect(
    page.getByText("외부 발행을 지원하지 않는 서버입니다. 로컬 초안은 계속 관리할 수 있습니다."),
  ).toBeVisible();
  await expect(page.getByTestId("incident-toggle-publish-btn")).toBeDisabled();
  await expect(page.getByTestId("incident-approve-btn")).toBeDisabled();
  await expect(page.getByTestId("incident-publish-btn")).toBeDisabled();
  await expect(page.getByTestId("incident-target-repo-input")).toBeDisabled();
  await expect(page.getByTestId("incident-writer-id-input")).toBeDisabled();
  await expect(page.getByTestId("incident-publish-action-select")).toBeDisabled();
  await expect(page.getByTestId("incident-issue-number-input")).toBeDisabled();
  await expect(page.getByTestId("incident-retry-dispatch-btn")).toHaveCount(0);

  await expect(page.getByTestId("incident-owner-repo-select")).toHaveValue("desk");
  await page.getByTestId("incident-owner-repo-select").selectOption("both");
  const reassignDone = page.waitForResponse(
    (res) => res.url().includes("/api/af/incidents/reassign") && res.request().method() === "POST",
  );
  await page.getByTestId("incident-reassign-btn").click();
  expect((await reassignDone).status()).toBeLessThan(300);
  const incidentsRes = await page.request.get(`${server.url}/api/af/incidents`, {
    headers: auth(),
  });
  expect(incidentsRes.status()).toBeLessThan(300);
  const incidents = (await incidentsRes.json()) as {
    publishSupported?: boolean;
    drafts?: Array<{ draft_id?: string; owner_repo?: string }>;
  };
  expect(incidents.publishSupported).toBe(false);
  expect(incidents.drafts?.find((d) => d.draft_id === draftId)?.owner_repo).toBe("both");
  await page.reload();
  await page.getByTestId(`incident-item-${draftId}`).click();
  await expect(page.getByTestId("incident-owner-repo-select")).toHaveValue("both");
  await page.getByTestId("incident-publish-section").scrollIntoViewIfNeeded();
  await expect(
    page.getByText("외부 발행을 지원하지 않는 서버입니다. 로컬 초안은 계속 관리할 수 있습니다."),
  ).toBeVisible();
  await expect(page.getByTestId("incident-publish-btn")).toBeDisabled();
  await page.screenshot({ path: testInfo.outputPath("incident-publish-unsupported.png") });

  const ownerRepoSelect = page.getByTestId("incident-owner-repo-select");
  const reassignButton = page.getByTestId("incident-reassign-btn");
  const publishSection = page.getByTestId("incident-publish-section");

  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();
    const { nonDefectBottom, draftTabTop } = await page.evaluate(() => {
      const nonDefectEl = document.querySelector("[data-testid=incidents-non-defect-section]");
      const draftTabEl = document.querySelector("[data-testid=incident-tab-draft]");
      if (!nonDefectEl || !draftTabEl) {
        throw new Error("Missing incidents-non-defect-section or incident-tab-draft");
      }
      return {
        nonDefectBottom: nonDefectEl.getBoundingClientRect().bottom,
        draftTabTop: draftTabEl.getBoundingClientRect().top,
      };
    });
    expect(nonDefectBottom).toBeLessThanOrEqual(draftTabTop);
    await expect(ownerRepoSelect).toHaveValue("both");
    await reassignButton.click({ trial: true });
    const { panelRect, reassignButtonRect } = await page.evaluate(() => {
      const panelEl = document.querySelector("[data-testid=incident-draft-panel]");
      const buttonEl = document.querySelector("[data-testid=incident-reassign-btn]");
      if (!panelEl || !buttonEl) {
        throw new Error("Missing incident-draft-panel or incident-reassign-btn");
      }
      const panel = panelEl.getBoundingClientRect();
      const button = buttonEl.getBoundingClientRect();
      return {
        panelRect: {
          left: panel.left,
          right: panel.right,
          top: panel.top,
          bottom: panel.bottom,
        },
        reassignButtonRect: {
          left: button.left,
          right: button.right,
          top: button.top,
          bottom: button.bottom,
        },
      };
    });
    expect(reassignButtonRect.left).toBeGreaterThanOrEqual(panelRect.left);
    expect(reassignButtonRect.right).toBeLessThanOrEqual(panelRect.right);
    expect(reassignButtonRect.top).toBeGreaterThanOrEqual(panelRect.top);
    expect(reassignButtonRect.bottom).toBeLessThanOrEqual(panelRect.bottom);

    await publishSection.scrollIntoViewIfNeeded();
    await expect(publishSection.getByTestId("incident-local-only-badge")).toBeVisible();
    const cardLayout = await publishSection.evaluate((el) => {
      const sectionRect = el.getBoundingClientRect();
      const badgeRect = el
        .querySelector("[data-testid=incident-local-only-badge]")
        ?.getBoundingClientRect();
      const badgeFits =
        badgeRect !== undefined &&
        badgeRect.left >= sectionRect.left &&
        badgeRect.right <= sectionRect.right &&
        badgeRect.top >= sectionRect.top &&
        badgeRect.bottom <= sectionRect.bottom;
      return {
        fitsWidth: el.scrollWidth <= el.clientWidth,
        badgeFits,
      };
    });
    expect(cardLayout).toEqual({ fitsWidth: true, badgeFits: true });
    for (const id of [
      "incident-toggle-publish-btn",
      "incident-approve-btn",
      "incident-publish-btn",
    ]) {
      const actionButton = page.getByTestId(id);
      await expect(actionButton).toBeVisible();
      await expect(actionButton).toBeDisabled();
    }
  }

  expect(blockedExternalRequests).toEqual([]);
});

test("reports from the dialog when crypto.randomUUID is missing", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window.crypto, "randomUUID", {
      value: undefined,
      configurable: true,
    });
  });
  await page.goto(server.launchUrl);
  await page.request.post(`${server.url}/api/setup/complete`, {
    headers: auth(),
    data: {},
  });
  await page.goto(`${server.url}/incidents`);
  await page.getByTestId("incidents-page").getByRole("button").first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox").nth(0).fill("HTTP LAN incident");
  await dialog.getByRole("textbox").nth(1).fill("Reported without crypto.randomUUID");
  const sent = page.waitForResponse((r) => r.url().includes("/api/af/incidents/report"));
  await dialog.locator('button[type="submit"]').click();
  expect((await sent).status()).toBeLessThan(300);
  await expect(dialog).toHaveCount(0);
});
