import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { captureLayout } from "./support/web-layout";

const MATRIX = [
  { language: "ko" as const, theme: "dark" as const },
  { language: "ko" as const, theme: "light" as const },
  { language: "en" as const, theme: "dark" as const },
  { language: "en" as const, theme: "light" as const },
];

test("renders session details diagnostics in ko/en dark/light", async ({ browser }, testInfo) => {
  const server = await startE2eServer({ legacyFixture: true });
  try {
    writeFileSync(
      join(server.userHome, ".claude", "settings.json"),
      JSON.stringify(
        {
          hooks: {
            PreToolUse: [
              {
                matcher: "Bash",
                hooks: [{ type: "command", command: "echo check" }],
              },
            ],
            Stop: [
              {
                hooks: [{ type: "command", command: "echo done" }],
              },
            ],
          },
        },
        null,
        2,
      ),
      "utf8",
    );
    const skillDir = join(server.repo, ".claude", "skills", "sample-check");
    mkdirSync(skillDir, { recursive: true });
    writeFileSync(
      join(skillDir, "SKILL.md"),
      "---\nname: sample-check\ndescription: Sample skill\n---\n\nCheck output.\n",
      "utf8",
    );

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: { ...authHeaders, "content-type": "application/json" },
      body: JSON.stringify({}),
    });
    expect(setupRes.ok).toBeTruthy();

    const projectRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: { ...authHeaders, "content-type": "application/json" },
      body: JSON.stringify({
        source: { type: "local", path: server.repo },
        name: "demo-repo",
      }),
    });
    expect(projectRes.ok).toBeTruthy();
    const createdProject = (await projectRes.json()) as { project: { id: string } };
    const projectId = createdProject.project.id;

    const sessionRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: { ...authHeaders, "content-type": "application/json" },
      body: JSON.stringify({
        projectId,
        role: "agent",
        provider: "claude",
        purpose: "Verify session diagnostics localization",
        workKey: "request:diag-i18n",
        workspace: { mode: "repo_root" },
      }),
    });
    expect(sessionRes.ok).toBeTruthy();
    const createdSession = (await sessionRes.json()) as { sessionId: string };
    const sessionId = createdSession.sessionId;

    for (const { language, theme } of MATRIX) {
      const settingsRes = await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: { ...authHeaders, "content-type": "application/json" },
        body: JSON.stringify({ appearance: { language, theme } }),
      });
      expect(settingsRes.ok).toBeTruthy();

      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      try {
        await page.goto(server.launchUrl);
        await page.goto(`${server.url}/sessions/${sessionId}`);

        await expect.poll(() => page.evaluate(() => document.documentElement.lang)).toBe(language);
        await expect
          .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
          .toBe(theme === "dark");

        const detailsTab = page.getByRole("tab", {
          name: language === "ko" ? "세부 정보" : "Details",
        });
        await expect(detailsTab).toBeVisible();
        await detailsTab.click();

        const detailsPanel = page.getByTestId("details-panel");
        await expect(detailsPanel).toBeVisible();

        const diagnostics = detailsPanel.getByTestId("details-diagnostics");
        await diagnostics.locator("summary").click();

        const loaded = diagnostics.getByTestId("loaded-config");
        await expect(loaded).toBeVisible();

        const memory = loaded.getByTestId("loaded-memory");
        const skills = loaded.getByTestId("loaded-skills");
        const hooks = loaded.getByTestId("loaded-hooks");

        if (language === "ko") {
          await expect(diagnostics.locator("summary")).toContainText("진단");
          await expect(loaded).toContainText("불러온 설정");
          await expect(memory).toContainText("응답 말투 (쉬운 설명 · 간결체)");
          await expect(memory).toContainText("settings.json#responseStyle");
          await expect(skills).toContainText("sample-check");
          await expect(hooks).toContainText("PreToolUse · Bash");
          await expect(hooks).toContainText("Stop · 전체");
          const configHref = await loaded
            .getByRole("link", { name: "설정 보기" })
            .getAttribute("href");
          expect(configHref).toContain("tab=memory");
          expect(configHref).toContain(`project=${projectId}`);

          const skillsHref = await skills
            .getByRole("link", { name: "스킬 보기" })
            .getAttribute("href");
          expect(skillsHref).toContain("tab=skills");
          expect(skillsHref).toContain(`project=${projectId}`);

          const hooksHref = await hooks.getByRole("link", { name: "훅 보기" }).getAttribute("href");
          expect(hooksHref).toContain("tab=hooks");
          expect(hooksHref).toContain(`project=${projectId}`);

          const diagText = (await diagnostics.textContent()) ?? "";
          for (const forbidden of [
            "Diagnostics",
            "What's loaded",
            "Edit configuration",
            "Switch skills",
            "Edit hooks",
            "Started by",
            "Read this session aloud",
            "May change without notice",
          ]) {
            expect(diagText).not.toContain(forbidden);
          }
        } else {
          await expect(diagnostics.locator("summary")).toContainText("Diagnostics");
          await expect(loaded).toContainText("What's loaded");
          await expect(memory).toContainText("Response style (Plain & concise)");
          await expect(memory).toContainText("settings.json#responseStyle");
          await expect(skills).toContainText("sample-check");
          await expect(hooks).toContainText("PreToolUse · Bash");
          await expect(hooks).toContainText("Stop · all");
          const configHref = await loaded
            .getByRole("link", { name: "View configuration" })
            .getAttribute("href");
          expect(configHref).toContain("tab=memory");
          expect(configHref).toContain(`project=${projectId}`);

          const skillsHref = await skills
            .getByRole("link", { name: "View skills" })
            .getAttribute("href");
          expect(skillsHref).toContain("tab=skills");
          expect(skillsHref).toContain(`project=${projectId}`);

          const hooksHref = await hooks
            .getByRole("link", { name: "View hooks" })
            .getAttribute("href");
          expect(hooksHref).toContain("tab=hooks");
          expect(hooksHref).toContain(`project=${projectId}`);

          const diagText = (await diagnostics.textContent()) ?? "";
          for (const forbidden of ["Edit configuration", "Switch skills", "Edit hooks"]) {
            expect(diagText).not.toContain(forbidden);
          }
        }

        await diagnostics.scrollIntoViewIfNeeded();
        await captureLayout(
          detailsPanel,
          testInfo,
          `session-details-diagnostics-${language}-${theme}`,
        );
        expect(pageErrors).toEqual([]);
      } finally {
        await context.close();
      }
    }

    for (const language of ["ko", "en"] as const) {
      const settingsRes = await fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: { ...authHeaders, "content-type": "application/json" },
        body: JSON.stringify({
          appearance: { language, theme: "dark" },
          responseStyle: { preset: "friendly" },
        }),
      });
      expect(settingsRes.ok).toBeTruthy();

      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      try {
        await page.goto(server.launchUrl);
        await page.goto(`${server.url}/sessions/${sessionId}`);

        await expect.poll(() => page.evaluate(() => document.documentElement.lang)).toBe(language);

        const detailsTab = page.getByRole("tab", {
          name: language === "ko" ? "세부 정보" : "Details",
        });
        await expect(detailsTab).toBeVisible();
        await detailsTab.click();

        const diagnostics = page.getByTestId("details-panel").getByTestId("details-diagnostics");
        await diagnostics.locator("summary").click();

        const memory = diagnostics.getByTestId("loaded-config").getByTestId("loaded-memory");
        await expect(memory).toContainText(
          language === "ko"
            ? "응답 말투 (친근 · 협업형)"
            : "Response style (Friendly & collaborative)",
        );
        await expect(memory).toContainText("settings.json#responseStyle");
        expect(pageErrors).toEqual([]);
      } finally {
        await context.close();
      }
    }
  } finally {
    await server.stop();
  }
});
