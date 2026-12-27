import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("diagnostics and prices dialog populate providers dynamically from the real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const complete = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(complete.ok(), await complete.text()).toBe(true);

    const contractsRes = await page.request.get(`${server.url}/api/providers/contracts`, {
      headers,
    });
    expect(contractsRes.ok(), await contractsRes.text()).toBe(true);
    const contractsBody = (await contractsRes.json()) as { knownProviderIds: string[] };
    expect(contractsBody.knownProviderIds.length).toBeGreaterThan(0);

    const snapRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapRes.ok(), await snapRes.text()).toBe(true);
    const snapBody = (await snapRes.json()) as { providers?: Array<{ id: string }> };
    const snapshotProviderIds = (snapBody.providers ?? []).map((entry) => entry.id);

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));

    await page.goto(`${server.url}/settings/providers`);
    const expandBtn = page.getByTestId("provider-diagnostics-expand");
    await expandBtn.scrollIntoViewIfNeeded();
    await expandBtn.click();
    const providerSelect = page.getByTestId("diagnostics-active-env-provider");
    await expect(providerSelect).toBeVisible();
    await expect
      .poll(() =>
        providerSelect.locator("option").evaluateAll((els) => els.map((el) => el.textContent)),
      )
      .toEqual(contractsBody.knownProviderIds);

    await page.getByTestId("add-provider-account-btn").click();
    const addDialog = page.getByTestId("add-account-dialog");
    await expect(addDialog).toBeVisible();
    const accountProviderSelect = addDialog.getByLabel("서비스");
    await expect(accountProviderSelect).toHaveValue(snapshotProviderIds[0] ?? "");
    await expect
      .poll(() =>
        accountProviderSelect
          .locator("option")
          .evaluateAll((els) => els.map((el) => el.getAttribute("value"))),
      )
      .toEqual(snapshotProviderIds);
    await addDialog.getByRole("button", { name: "취소" }).click();

    await page.goto(`${server.url}/reports`);
    await page.getByRole("button", { name: "Prices" }).click();
    const providerInput = page.getByLabel("Provider");
    await expect(providerInput).toBeVisible();
    await expect(providerInput).toHaveValue(snapshotProviderIds[0] ?? "");
    await providerInput.fill("");
    await expect(providerInput).toHaveValue("");
  } finally {
    await server.stop();
  }
});
