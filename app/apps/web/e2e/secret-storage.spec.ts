import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

type SecretsPayload = {
  backend: string;
  keys: { key: string; set: boolean }[];
  providerKeys?: { key: string; set: boolean }[];
};

function expectedLocation(backend: string): {
  help: string | null;
  toast: string | null;
  placeholder: string;
} {
  switch (backend) {
    case "keyring":
      return {
        help: "OS 키체인에 저장됩니다.",
        toast: "OS 키체인에 저장되었습니다.",
        placeholder: "•••••••• 저장됨",
      };
    case "file":
      return {
        help: "이 서버의 데이터 폴더에 저장됩니다.",
        toast: "이 서버의 데이터 폴더에 저장됩니다.",
        placeholder: "•••••••• 저장됨",
      };
    case "memory":
      return {
        help: "사용 가능한 OS 키체인이 없어 서버가 재시작될 때까지만 유지됩니다.",
        toast: "사용 가능한 OS 키체인이 없어 서버가 재시작될 때까지만 유지됩니다.",
        placeholder: "•••••••• 저장됨",
      };
    default:
      return {
        help: null,
        toast: null,
        placeholder: "•••••••• 저장됨",
      };
  }
}

test("saves, reloads, and removes secrets with backend-matched storage copy", async ({ page }) => {
  const fakeKey = "sk-fake-e2e-not-a-real-key";
  const providerSlug = "zz-newcomer";
  const providerKey = `provider.${providerSlug}.apiKey`;
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };

  const readSecrets = async (): Promise<SecretsPayload> => {
    const res = await page.request.get(`${server.url}/api/secrets`, { headers });
    expect(res.ok(), `GET /api/secrets: ${res.status()}`).toBe(true);
    const raw = await res.text();
    expect(raw).not.toContain(fakeKey);
    return JSON.parse(raw) as SecretsPayload;
  };

  try {
    const setupRes = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setupRes.ok(), await setupRes.text()).toBe(true);

    const langRes = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    expect(langRes.ok(), await langRes.text()).toBe(true);

    const initialSecrets = await readSecrets();
    const expected = expectedLocation(initialSecrets.backend);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/images`);
    await expect(page.locator("html")).toHaveAttribute("lang", "ko");

    const geminiInput = page.getByLabel("Gemini key", { exact: true });
    const geminiRow = page.locator(".set-option").filter({ has: geminiInput });
    const geminiHelp = geminiRow.locator(".set-help");
    const openaiInput = page.getByLabel("OpenAI key", { exact: true });
    const openaiHelp = page
      .locator(".set-option")
      .filter({ has: openaiInput })
      .locator(".set-help");
    await expect(geminiInput).toBeVisible();
    await expect(openaiInput).toBeVisible();
    if (expected.help) {
      await expect(geminiHelp).toContainText(expected.help);
      await expect(openaiHelp).toContainText(expected.help);
    } else {
      await expect(geminiHelp).not.toContainText("OS 키체인");
      await expect(geminiHelp).not.toContainText("데이터 폴더");
      await expect(openaiHelp).not.toContainText("OS 키체인");
      await expect(openaiHelp).not.toContainText("데이터 폴더");
    }

    const putGeminiPromise = page.waitForResponse(
      (res) => res.request().method() === "PUT" && res.url().endsWith("/api/secrets/gemini.apiKey"),
    );
    await geminiInput.fill(fakeKey);
    await geminiRow.getByRole("button", { name: "저장" }).click();
    const putGeminiRes = await putGeminiPromise;
    expect(putGeminiRes.ok(), `PUT gemini.apiKey: ${putGeminiRes.status()}`).toBe(true);
    expect(await putGeminiRes.text()).not.toContain(fakeKey);

    const savedToast = page.locator("[data-sonner-toast]").filter({ hasText: "Gemini key 저장됨" });
    await expect(savedToast.last()).toBeVisible();
    if (expected.toast) {
      await expect(savedToast.last()).toContainText(expected.toast);
    } else {
      await expect(savedToast.last()).not.toContainText("OS 키체인");
      await expect(savedToast.last()).not.toContainText("데이터 폴더");
    }
    await expect(geminiInput).toHaveAttribute("placeholder", expected.placeholder);
    await expect(page.getByRole("button", { name: "Gemini key 삭제" })).toBeVisible();
    expect((await page.locator("body").textContent()) ?? "").not.toContain(fakeKey);

    const afterSave = await readSecrets();
    expect(afterSave.keys.find((entry) => entry.key === "gemini.apiKey")?.set).toBe(true);

    await page.reload();
    await expect(page.locator("html")).toHaveAttribute("lang", "ko");
    const reloadedInput = page.getByLabel("Gemini key", { exact: true });
    await expect(reloadedInput).toHaveAttribute("placeholder", expected.placeholder);
    await expect(page.getByRole("button", { name: "Gemini key 삭제" })).toBeVisible();
    expect((await page.locator("body").textContent()) ?? "").not.toContain(fakeKey);

    const deleteGeminiPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "DELETE" && res.url().endsWith("/api/secrets/gemini.apiKey"),
    );
    await page.getByRole("button", { name: "Gemini key 삭제" }).click();
    const deleteGeminiRes = await deleteGeminiPromise;
    expect(deleteGeminiRes.ok(), `DELETE gemini.apiKey: ${deleteGeminiRes.status()}`).toBe(true);
    expect(await deleteGeminiRes.text()).not.toContain(fakeKey);

    await expect(
      page.locator("[data-sonner-toast]").filter({ hasText: "Gemini key 삭제됨" }).last(),
    ).toBeVisible();
    await expect(reloadedInput).toHaveAttribute("placeholder", "키 붙여넣기");
    await expect(page.getByRole("button", { name: "Gemini key 삭제" })).toHaveCount(0);

    const afterDelete = await readSecrets();
    expect(afterDelete.keys.some((entry) => entry.key === "gemini.apiKey" && entry.set)).toBe(
      false,
    );

    await page.goto(`${server.url}/settings/providers`);
    const section = page.getByTestId("provider-secret-keys-section");
    await expect(section).toBeVisible();
    const sectionDesc = section.locator("p").first();
    const addHelp = section.locator(".set-help").last();
    if (expected.help) {
      await expect(sectionDesc).toContainText(expected.help);
      await expect(addHelp).toContainText(expected.help);
    } else {
      await expect(sectionDesc).not.toContainText("OS 키체인");
      await expect(sectionDesc).not.toContainText("데이터 폴더");
      await expect(addHelp).not.toContainText("OS 키체인");
      await expect(addHelp).not.toContainText("데이터 폴더");
    }

    const putProviderPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "PUT" && res.url().endsWith(`/api/secrets/${providerKey}`),
    );
    await section.getByTestId("provider-secret-slug-input").fill(providerSlug);
    await section.getByTestId("provider-secret-value-input").fill(fakeKey);
    await section.getByTestId("provider-secret-save-btn").click();
    const putProviderRes = await putProviderPromise;
    expect(putProviderRes.ok(), `PUT ${providerKey}: ${putProviderRes.status()}`).toBe(true);
    expect(await putProviderRes.text()).not.toContain(fakeKey);

    const providerRow = section.getByTestId(`provider-secret-row-${providerKey}`);
    await expect(providerRow).toBeVisible();
    await expect(providerRow).toContainText("저장됨");
    await expect(providerRow.getByLabel(providerKey, { exact: true })).toHaveAttribute(
      "placeholder",
      expected.placeholder,
    );
    const providerToast = page
      .locator("[data-sonner-toast]")
      .filter({ hasText: `${providerKey} 저장됨` });
    await expect(providerToast.last()).toBeVisible();
    if (expected.toast) {
      await expect(providerToast.last()).toContainText(expected.toast);
    } else {
      await expect(providerToast.last()).not.toContainText("OS 키체인");
      await expect(providerToast.last()).not.toContainText("데이터 폴더");
    }
    expect((await page.locator("body").textContent()) ?? "").not.toContain(fakeKey);

    const afterProviderSave = await readSecrets();
    expect(afterProviderSave.providerKeys?.find((entry) => entry.key === providerKey)?.set).toBe(
      true,
    );
  } finally {
    await server.stop();
  }
});
