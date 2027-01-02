import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";

import { makeTempRepo } from "./support/server";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function measureOverflowAndClipping(page: import("@playwright/test").Page) {
  return page.evaluate(() => {
    const docOverflow = Math.max(
      0,
      Math.round(document.documentElement.scrollWidth - document.documentElement.clientWidth),
    );
    const listbox = document.querySelector<HTMLElement>('[role="listbox"]');
    if (!listbox) {
      return { docOverflow, menuPresent: false, menuRightOverflow: 0, menuLeftOverflow: 0 };
    }
    const rect = listbox.getBoundingClientRect();
    return {
      docOverflow,
      menuPresent: true,
      menuRightOverflow: Math.max(0, Math.round(rect.right - window.innerWidth)),
      menuLeftOverflow: Math.max(0, Math.round(-rect.left)),
    };
  });
}

test("S-01 & C3 real server: provider-scoped /commands, prefix filtering, /compact <focus>, and 320/1280 light/dark layout", async ({
  page,
}) => {
  const baseUrl = env("CODEDEN_E2E_URL");
  const token = env("CODEDEN_E2E_TOKEN");
  const headers = {
    authorization: `Bearer ${token}`,
    "content-type": "application/json",
  };

  const evidence = process.env.AF_SLASH_EVIDENCE_DIR;
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (entry) => {
    if (entry.type() === "error") errors.push(entry.text());
  });
  const sandbox = mkdtempSync(join(tmpdir(), "af-web-slash-e2e-"));
  const repo = makeTempRepo(sandbox);
  const claudeCmdDir = join(repo, ".claude", "commands", "ops");
  const claudeSkillDir = join(repo, ".claude", "skills", "lint-check");
  const claudeAlphaSkillDir = join(repo, ".claude", "skills", "alpha-only");
  const sharedAgentsSkillDir = join(repo, ".agents", "skills", "lint-shared");
  mkdirSync(claudeCmdDir, { recursive: true });
  mkdirSync(claudeSkillDir, { recursive: true });
  mkdirSync(claudeAlphaSkillDir, { recursive: true });
  mkdirSync(sharedAgentsSkillDir, { recursive: true });
  writeFileSync(
    join(claudeCmdDir, "project-check.md"),
    "---\ndescription: Check project status\n---\nRun checks\n",
  );
  writeFileSync(
    join(claudeSkillDir, "SKILL.md"),
    "---\nname: lint-check\ndescription: Lint Claude changes\n---\nRun lint\n",
  );
  writeFileSync(
    join(claudeAlphaSkillDir, "SKILL.md"),
    "---\nname: alpha-only\ndescription: Alpha helper\n---\nAlpha body\n",
  );
  writeFileSync(
    join(sharedAgentsSkillDir, "SKILL.md"),
    "---\nname: lint-shared\ndescription: Lint shared agent changes\n---\nRun shared lint\n",
  );
  writeFileSync(
    join(repo, ".claude", "commands", "compact.md"),
    "---\ndescription: Should be blocked\n---\nReserved\n",
  );

  let projectId = "";
  let sessionId = "";
  try {
    const setupRes = await page.request.post(`${baseUrl}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const projectRes = await page.request.post(`${baseUrl}/api/projects`, {
      headers,
      data: { name: "slash-e2e", path: repo },
    });
    expect(projectRes.status()).toBeLessThan(300);
    const createdProject = (await projectRes.json()) as { project: { id: string } };
    projectId = createdProject.project.id;

    const claudeAliasRes = await page.request.get(
      `${baseUrl}/api/projects/${encodeURIComponent(projectId)}/commands?provider=claude-code`,
      { headers },
    );
    expect(claudeAliasRes.status()).toBe(200);
    const claudeAliasCmds = (await claudeAliasRes.json()) as Array<{ name: string; kind: string }>;
    expect(
      claudeAliasCmds.some((c) => c.name === "ops:project-check" && c.kind === "command"),
    ).toBe(true);
    expect(claudeAliasCmds.some((c) => c.name === "lint-check" && c.kind === "skill")).toBe(false);
    expect(claudeAliasCmds.some((c) => c.name === "compact")).toBe(false);

    const codexApiRes = await page.request.get(
      `${baseUrl}/api/projects/${encodeURIComponent(projectId)}/commands?provider=codex`,
      { headers },
    );
    expect(codexApiRes.status()).toBe(200);
    const codexApiCmds = (await codexApiRes.json()) as Array<{ name: string; kind: string }>;
    expect(codexApiCmds.some((c) => c.name === "lint-shared" && c.kind === "skill")).toBe(false);
    expect(codexApiCmds.some((c) => c.name === "ops:project-check")).toBe(false);

    const agyApiRes = await page.request.get(
      `${baseUrl}/api/projects/${encodeURIComponent(projectId)}/commands?provider=antigravity`,
      { headers },
    );
    expect(agyApiRes.status()).toBe(200);
    const agyApiCmds = (await agyApiRes.json()) as Array<{ name: string; kind: string }>;
    expect(agyApiCmds.some((c) => c.name === "lint-shared" && c.kind === "skill")).toBe(false);
    expect(agyApiCmds.some((c) => c.name === "ops:project-check")).toBe(false);

    const badProviderRes = await page.request.get(
      `${baseUrl}/api/commands?provider=not-a-real-provider`,
      { headers },
    );
    expect(badProviderRes.status()).toBe(400);

    const globalAgyRes = await page.request.get(`${baseUrl}/api/commands?provider=antigravity`, {
      headers,
    });
    expect(globalAgyRes.status()).toBe(200);

    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${baseUrl}/projects/${projectId}/new`);
    const box = page.locator('[data-composer-editor][role="combobox"]');
    const menu = page.getByRole("listbox");
    await expect(box).toBeVisible();
    const list = page.waitForResponse(
      (res) => new URL(res.url()).pathname === `/api/projects/${projectId}/commands`,
    );
    await box.fill("/");
    expect((await list).status()).toBe(200);
    await expect(menu).toBeVisible();
    const skillNames = ["lint-check", "alpha-only", "lint-shared"];
    const skillOption = (name: string) =>
      menu.getByRole("option", { name: "/skill:" + name + ", skill" });
    for (const name of skillNames) await expect(skillOption(name)).toHaveCount(0);
    if (evidence) {
      mkdirSync(evidence, { recursive: true });
      await page.screenshot({ path: join(evidence, "before-approve.png") });
    }
    const config = await page.request.get(
      baseUrl + "/api/agent-config/skills?projectId=" + projectId,
      { headers },
    );
    expect(config.status()).toBe(200);
    const { projectTrust } = await config.json();
    const approvedSkills = projectTrust.candidates
      .map((c: { approval: { slug: string } }) => c.approval)
      .filter((item: { slug: string }) => skillNames.includes(item.slug));
    expect(approvedSkills).toHaveLength(skillNames.length);
    const saved = await page.request.patch(baseUrl + "/api/settings", {
      headers,
      data: {
        projects: { [projectId]: { approvedSkills, approvedSkillsVersion: projectTrust.version } },
      },
    });
    expect(saved.status(), await saved.text()).toBe(200);
    await page.reload();
    await expect(box).toBeVisible();
    await box.fill("/");
    for (const name of skillNames) await expect(skillOption(name)).toBeVisible();
    if (evidence) {
      await page.screenshot({ path: join(evidence, "after-approve.png") });
      expect(errors).toEqual([]);
      const head = env("AF_SLASH_EVIDENCE_SHA");
      writeFileSync(
        join(evidence, "evidence.json"),
        JSON.stringify(
          { head, evidence_sha: head, before: [], after: skillNames, errors },
          null,
          2,
        ),
      );
    }
    const sessionRes = await page.request.post(`${baseUrl}/api/sessions`, {
      headers,
      data: {
        projectId,
        provider: "claude",
        role: "agent",
        purpose: "slash-compact-e2e",
        autonomy: "supervised",
        cwd: repo,
      },
    });
    expect(sessionRes.status(), await sessionRes.text()).toBe(201);
    const createdSession = (await sessionRes.json()) as { session: { id: string } };
    sessionId = createdSession.session.id;

    const requestedCommandUrls: string[] = [];
    page.on("request", (req) => {
      const url = new URL(req.url());
      if (url.pathname.endsWith("/commands")) {
        requestedCommandUrls.push(`${url.pathname}${url.search}`);
      }
    });

    await page.goto(`${baseUrl}/sessions/${encodeURIComponent(sessionId)}`);
    await expect(box).toBeVisible();
    const sessionCmdReqPromise = page.waitForRequest(
      (req) => new URL(req.url()).pathname === `/api/sessions/${sessionId}/commands`,
    );
    await box.fill("/");
    await sessionCmdReqPromise;

    await expect(menu).toBeVisible();
    await expect(menu.getByRole("option", { name: "/ops:project-check, command" })).toBeVisible();
    for (const name of skillNames) await expect(skillOption(name)).toBeVisible();
    expect(
      requestedCommandUrls.some((u) => u === `/api/sessions/${sessionId}/commands?provider=claude`),
    ).toBe(true);

    for (const vp of [
      { width: 320, height: 740 },
      { width: 1280, height: 800 },
    ]) {
      await page.setViewportSize(vp);
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate((nextTheme) => {
          document.documentElement.classList.toggle("dark", nextTheme === "dark");
        }, theme);
        await box.fill("/skill:l");
        await expect(menu.getByRole("option", { name: "/skill:lint-check, skill" })).toBeVisible();
        await expect(menu.getByRole("option", { name: "/skill:alpha-only, skill" })).toHaveCount(0);
        const measure = await measureOverflowAndClipping(page);
        expect(measure.docOverflow, `${vp.width}px ${theme} docOverflow`).toBe(0);
        expect(measure.menuPresent, `${vp.width}px ${theme} menuPresent`).toBe(true);
        expect(measure.menuRightOverflow, `${vp.width}px ${theme} menuRightOverflow`).toBe(0);
        expect(measure.menuLeftOverflow, `${vp.width}px ${theme} menuLeftOverflow`).toBe(0);
      }
    }

    await box.fill("/l");
    await expect(menu.getByRole("option", { name: "/skill:lint-check, skill" })).toBeVisible();
    await expect(menu.getByRole("option", { name: "/skill:alpha-only, skill" })).toHaveCount(0);

    await page.setViewportSize({ width: 1280, height: 800 });
    await box.fill("/compact focus on auth migration");
    const compactReqPromise = page.waitForRequest(
      (req) =>
        req.method() === "POST" &&
        new URL(req.url()).pathname === `/api/sessions/${sessionId}/compact`,
    );
    const compactResPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        new URL(res.url()).pathname === `/api/sessions/${sessionId}/compact`,
    );
    await box.press("Enter");
    const compactReq = await compactReqPromise;
    expect(compactReq.postDataJSON()).toEqual({ focus: "focus on auth migration" });
    const compactRes = await compactResPromise;
    expect(compactRes.status()).toBe(200);
    await expectComposerValue(box, "");

    const sessionCommandsUrl = `${baseUrl}/api/sessions/${encodeURIComponent(sessionId)}/commands`;
    const overrideRes = await page.request.get(`${sessionCommandsUrl}?provider=codex`, {
      headers,
    });
    expect(overrideRes.status()).toBe(200);
    const overrideNames = ((await overrideRes.json()) as Array<{ name: string }>).map(
      (c) => c.name,
    );
    expect(overrideNames).toContain("lint-shared");
    expect(overrideNames).toContain("lint-check");
    expect(overrideNames).toContain("alpha-only");
    expect(overrideNames).not.toContain("ops:project-check");

    const badOverrideRes = await page.request.get(
      `${sessionCommandsUrl}?provider=not-a-real-provider`,
      { headers },
    );
    expect(badOverrideRes.status()).toBe(400);
  } finally {
    if (sessionId) {
      await page.request
        .post(`${baseUrl}/api/sessions/${encodeURIComponent(sessionId)}/archive`, {
          headers,
          data: {},
        })
        .catch(() => {});
    }
    if (projectId) {
      await page.request
        .post(`${baseUrl}/api/projects/${encodeURIComponent(projectId)}/archive`, {
          headers,
          data: {},
        })
        .catch(() => {});
    }
    rmSync(sandbox, { recursive: true, force: true });
  }
});
