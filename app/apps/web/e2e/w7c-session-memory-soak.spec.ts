import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function authenticate(page: Page) {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/setup/complete`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
}

test("w7c-1f 105-session SPA soak bounds off-screen transcript memory", async ({ page }) => {
  test.setTimeout(120_000);
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await authenticate(page);

  const projectRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/projects`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {
      source: { type: "local", path: env("CODEDEN_E2E_REPO") },
    },
  });
  let projectId = "";
  if (projectRes.ok()) {
    const projectJson = (await projectRes.json()) as { project?: { id?: string } };
    projectId = projectJson.project?.id ?? "";
  }
  if (!projectId) {
    const snapRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/snapshot`, {
      headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    });
    expect(snapRes.ok()).toBe(true);
    const snapJson = (await snapRes.json()) as {
      projects?: Array<{ id: string }>;
    };
    projectId = snapJson.projects?.[0]?.id ?? "";
  }
  expect(projectId).toBeTruthy();

  const totalSessions = 105;
  const sessionIds: string[] = [];
  for (let i = 0; i < totalSessions; i += 1) {
    const createRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/sessions`, {
      method: "POST",
      headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
      data: {
        projectId,
        role: "agent",
        autonomy: "standard",
        provider: "claude",
        cwd: env("CODEDEN_E2E_REPO"),
        purpose: `W7C soak session ${i}`,
      },
    });
    expect(createRes.status()).toBe(201);
    const created = (await createRes.json()) as { sessionId?: string; session?: { id?: string } };
    const sid = created.sessionId ?? created.session?.id ?? "";
    expect(sid).toBeTruthy();
    sessionIds.push(sid);
  }

  const firstSid = sessionIds[0] ?? "";
  expect(firstSid).toBeTruthy();

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${encodeURIComponent(firstSid)}`);
  const threadRoot = page.locator("[data-retained-transcripts]");
  await expect(threadRoot).toBeVisible({ timeout: 15_000 });

  let maxObservedRetained = 0;
  for (let i = 1; i < totalSessions; i += 1) {
    const targetSid = sessionIds[i] ?? "";
    expect(targetSid).toBeTruthy();
    await page.evaluate((sid) => {
      window.history.pushState({}, "", `/sessions/${encodeURIComponent(sid)}`);
      window.dispatchEvent(new PopStateEvent("popstate"));
    }, targetSid);
    await expect(page).toHaveURL(new RegExp(`/sessions/${targetSid}$`));
    await expect(threadRoot).toBeVisible();
    if (i % 10 === 0 || i === totalSessions - 1) {
      await expect
        .poll(async () =>
          Number((await threadRoot.getAttribute("data-retained-transcripts")) ?? "0"),
        )
        .toBeGreaterThanOrEqual(1);
      const count = Number((await threadRoot.getAttribute("data-retained-transcripts")) ?? "0");
      if (count > maxObservedRetained) maxObservedRetained = count;
      expect(count).toBeLessThanOrEqual(8);
    }
  }

  await page.evaluate((sid) => {
    window.history.pushState({}, "", `/sessions/${encodeURIComponent(sid)}`);
    window.dispatchEvent(new PopStateEvent("popstate"));
  }, firstSid);
  await expect(page).toHaveURL(new RegExp(`/sessions/${firstSid}$`));
  await expect(threadRoot).toBeVisible();
  const afterReopenCount = Number(
    (await threadRoot.getAttribute("data-retained-transcripts")) ?? "0",
  );
  expect(afterReopenCount).toBeGreaterThanOrEqual(1);
  expect(afterReopenCount).toBeLessThanOrEqual(8);
  expect(maxObservedRetained).toBeLessThanOrEqual(8);
  expect(pageErrors).toEqual([]);
});
