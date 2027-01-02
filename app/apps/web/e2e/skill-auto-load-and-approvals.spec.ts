import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { COMPOSER_EDITOR_SELECTOR } from "./support/composer";
import { type E2eServer, startE2eServer } from "./support/server";

const FLOW = [
  "# team note",
  "id: team-flow",
  "version: 1",
  "kind: graph",
  "entry: work",
  "nodes:",
  "  work: { kind: agent_step, phase: executing, prompt_ref: prompts/work.md }",
  "  review: { kind: review, phase: verifying, scope: run }",
  "  done: { kind: done, disposition: pr }",
  "routes:",
  "  work: { exited: review }",
  "  review: { approve: done, request-changes: work }",
  "",
].join("\n");

let server: E2eServer;
let headers: Record<string, string>;

test.setTimeout(120_000);

async function call(method: string, path: string, body?: unknown) {
  const res = await fetch(`${server.url}${path}`, {
    method,
    headers,
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  expect(res.ok, `${method} ${path} ${res.status}`).toBe(true);
  return res.json();
}

async function openSettings(page: Page) {
  await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
  await page.goto(`${server.url}/settings/general`);
}

async function savedAutoLoad() {
  return (await call("GET", "/api/snapshot")).settings.skills?.autoLoad;
}

test.describe("skills auto-load and workflow approvals", () => {
  test.beforeEach(async () => {
    server = await startE2eServer({ builtin: true });
    headers = { authorization: `Bearer ${server.token}`, "content-type": "application/json" };
    await call("POST", "/api/setup/complete", {});
  });

  test.afterEach(async () => {
    await server?.stop();
  });

  test("turning automatic skills off is stored by the server and survives a restart", async ({
    page,
  }) => {
    await openSettings(page);
    const toggle = page.getByTestId("settings-skills-auto-load");
    await expect(toggle).toHaveAttribute("aria-checked", "true");
    expect(await savedAutoLoad()).toBeUndefined();

    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-checked", "false");
    await expect.poll(savedAutoLoad).toBe(false);

    await server.restart();
    headers = { ...headers, authorization: `Bearer ${server.token}` };
    expect(await savedAutoLoad()).toBe(false);
    await openSettings(page);
    await expect(toggle).toHaveAttribute("aria-checked", "false");

    await toggle.click();
    await expect.poll(savedAutoLoad).toBe(true);
  });

  test("the required approvals picked in a flow are written to its file and read back", async ({
    page,
  }) => {
    const { project } = await call("POST", "/api/projects", { path: server.repo });
    const kitDir = join(server.repo, ".git", "agent-flow", "kit");
    mkdirSync(kitDir, { recursive: true });
    writeFileSync(
      join(kitDir, "kit.json"),
      JSON.stringify({ kit: { version: "installed", capabilities: ["afdesk/5"] } }),
    );
    const dir = join(server.repo, ".agent-flow", "compositions");
    mkdirSync(dir, { recursive: true });
    const file = join(dir, "team-flow.yaml");
    writeFileSync(file, FLOW);
    expect(project.id).toBeTruthy();

    const openReview = async () => {
      await openSettings(page);
      await page.getByTestId("settings-edit-workflows-btn").click();
      await page.getByTestId("af-workflow-item-team-flow").click();
      await page
        .getByTestId("af-workflow-stage-review")
        .getByRole("button", { name: /코드 리뷰/ })
        .click();
      return page.getByTestId("af-inspector-min-approvals");
    };

    const approvals = await openReview();
    await expect(approvals).toHaveValue("2");
    expect(readFileSync(file, "utf8")).toBe(FLOW);

    await approvals.selectOption("3");
    await expect(page.getByTestId("af-inspector-min-approvals-note")).toContainText("3명");
    await page.getByTestId("af-workflow-save").click();
    await expect.poll(() => readFileSync(file, "utf8")).toContain("min_approvals: 3");
    expect(readFileSync(file, "utf8")).toContain("request-changes: work");

    await server.restart();
    headers = { ...headers, authorization: `Bearer ${server.token}` };
    await expect(await openReview()).toHaveValue("3");
  });
});

async function applyThemeForShot(serverInstance: E2eServer, page: Page, theme: "dark" | "light") {
  const res = await page.request.fetch(`${serverInstance.url}/api/settings`, {
    method: "PATCH",
    headers: { authorization: `Bearer ${serverInstance.token}` },
    data: { appearance: { theme, language: "ko" } },
  });
  expect(res.ok(), await res.text()).toBe(true);
  await page.evaluate((nextTheme) => {
    window.localStorage.setItem(
      "codeden.theme",
      JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
    );
    document.documentElement.classList.toggle("dark", nextTheme === "dark");
    document.documentElement.dataset.theme = nextTheme;
    document.documentElement.style.colorScheme = nextTheme;
  }, theme);
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
    .toBe(theme === "dark");
}

async function captureThemeMatrix(
  serverInstance: E2eServer,
  page: Page,
  prefix: string,
  scrollTestId?: string,
) {
  const shotDir = process.env.AF_B4_SCREENSHOT_DIR;
  if (!shotDir) return;
  mkdirSync(shotDir, { recursive: true });
  for (const [width, height, label] of [
    [1280, 800, "1280x800"],
    [320, 640, "320x640"],
  ] as const) {
    await page.setViewportSize({ width, height });
    for (const theme of ["light", "dark"] as const) {
      await applyThemeForShot(serverInstance, page, theme);
      if (scrollTestId) {
        const target = page.getByTestId(scrollTestId).first();
        await expect(target).toBeVisible();
        await target.evaluate((el) => el.scrollIntoView({ block: "center" }));
      }
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
        ),
      ).toBe(true);
      await page.screenshot({
        path: join(shotDir, `${prefix}-${label}-${theme}.png`),
        animations: "disabled",
      });
    }
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  await applyThemeForShot(serverInstance, page, "light");
}

test("#4777 project skill approval isolation, cancel, 409 conflict refresh, readonly deny, multi /skill: autocomplete and startMeta.pinnedSkills", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const srv = await startE2eServer({
    env: (base, env) => {
      const nextEnv = withClaudeDiscovery(base, env);
      const bin = join(base, "claude-provider-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
printf '%s\\n' '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"확인했어요."}]}}' '{"type":"result","subtype":"success","is_error":false,"result":"확인했어요."}'
`,
        { mode: 0o755 },
      );
      return {
        ...nextEnv,
        AFDESK_TEST_PROVIDER_BIN: bin,
      };
    },
  });
  const api = async <T>(method: string, path: string, body?: unknown): Promise<T> => {
    const res = await page.request.fetch(`${srv.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${srv.token}` },
      data: body,
    });
    const json = (await res.json().catch(() => null)) as T;
    expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
    return json;
  };
  try {
    await api("POST", "/setup/complete", {});
    await page.goto(srv.launchUrl, { waitUntil: "networkidle" });
    await applyThemeForShot(srv, page, "light");

    const skillAlphaDir = join(srv.repo, ".agent-flow", "skills", "alpha-check");
    const skillBetaDir = join(srv.repo, ".claude", "skills", "beta-guide");
    mkdirSync(skillAlphaDir, { recursive: true });
    mkdirSync(skillBetaDir, { recursive: true });
    writeFileSync(
      join(skillAlphaDir, "SKILL.md"),
      "---\nname: alpha-check\ndescription: Alpha project skill\n---\nCheck alpha rules.\n",
    );
    writeFileSync(
      join(skillBetaDir, "SKILL.md"),
      "---\nname: beta-guide\ndescription: Beta project skill\n---\nFollow beta guide.\n",
    );

    const repoB = join(srv.home, "repo-b");
    mkdirSync(repoB, { recursive: true });

    const projA = await api<{ project: { id: string } }>("POST", "/projects", {
      path: srv.repo,
    });
    const projB = await api<{ project: { id: string } }>("POST", "/projects", {
      path: repoB,
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}/new`, {
      waitUntil: "networkidle",
    });
    await page.getByRole("button", { name: "시작 도구" }).click();
    await expect(page.getByTestId("new-session-skill-picker")).toBeVisible();
    await expect(
      page.getByTestId("composer-skill-option-project:.agent-flow/skills::alpha-check"),
    ).toBeDisabled();
    await expect(
      page.getByTestId("composer-skill-option-project:.claude/skills::beta-guide"),
    ).toBeDisabled();
    await expect(page.getByTestId("composer-skill-option-catalog:beta-guide")).toHaveCount(0);

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}?tab=settings`);
    const section = page.getByTestId("project-skills-approval-section");
    await expect(section).toBeVisible();
    const alphaToggle = page.getByTestId("project-skill-toggle-.agent-flow/skills-alpha-check");
    const betaToggle = page.getByTestId("project-skill-toggle-.claude/skills-beta-guide");
    await expect(alphaToggle).not.toBeChecked();
    await expect(betaToggle).not.toBeChecked();

    await alphaToggle.check();
    await expect(alphaToggle).toBeChecked();
    await page.getByTestId("project-skills-cancel-btn").click();
    await expect(alphaToggle).not.toBeChecked();

    await alphaToggle.check();
    await betaToggle.check();
    await page.getByTestId("project-skills-save-btn").click();
    await expect(page.getByTestId("project-skills-status-alert")).toContainText("2개 승인");

    await captureThemeMatrix(
      srv,
      page,
      "project-skills-approval",
      "project-skills-approval-section",
    );

    const pairIssue = await api<{ code: string }>("POST", "/network/mobile-pair", {
      allowLoopback: true,
      scope: "mobile:readonly",
    });
    const pairExchangeRes = await page.request.fetch(`${srv.url}/api/auth/pair/exchange`, {
      method: "POST",
      data: { code: pairIssue.code, deviceName: "b4-readonly", scope: "mobile:readonly" },
    });
    expect(pairExchangeRes.status()).toBe(200);
    const paired = (await pairExchangeRes.json()) as { sessionToken: string; boundHost: string };

    const latestSkills = await api<{
      projectTrust?: {
        version?: number;
        candidates?: Array<{
          approval: {
            source: string;
            slug: string;
            sha256: string;
            scope: string;
          };
        }>;
      };
    }>("GET", `/agent-config/skills?projectId=${encodeURIComponent(projA.project.id)}`);
    const currentVersion = latestSkills.projectTrust?.version ?? 1;
    const allApprovals = (latestSkills.projectTrust?.candidates ?? []).map((c) => c.approval);
    expect(allApprovals).toHaveLength(2);

    const readonlyPatch = await page.request.fetch(`http://${paired.boundHost}/api/settings`, {
      method: "PATCH",
      headers: { authorization: `Bearer ${paired.sessionToken}` },
      data: {
        projects: {
          [projA.project.id]: {
            approvedSkills: [],
            approvedSkillsVersion: currentVersion,
          },
        },
      },
    });
    expect(readonlyPatch.status()).toBe(403);

    await api("PATCH", "/settings", {
      projects: {
        [projA.project.id]: {
          approvedSkills: [allApprovals[0]],
          approvedSkillsVersion: currentVersion,
        },
      },
    });

    await betaToggle.uncheck();
    const conflictResponsePromise = page.waitForResponse(
      (r) => new URL(r.url()).pathname === "/api/settings" && r.request().method() === "PATCH",
    );
    await page.getByTestId("project-skills-save-btn").click();
    const conflictResponse = await conflictResponsePromise;
    expect(conflictResponse.status()).toBe(409);
    await expect(page.getByTestId("project-skills-conflict-alert")).toBeVisible();

    const afterConflictSkills = await api<{
      projectTrust?: {
        version?: number;
      };
    }>("GET", `/agent-config/skills?projectId=${encodeURIComponent(projA.project.id)}`);
    await api("PATCH", "/settings", {
      projects: {
        [projA.project.id]: {
          approvedSkills: allApprovals,
          approvedSkillsVersion: afterConflictSkills.projectTrust?.version ?? currentVersion + 1,
        },
      },
    });

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projB.project.id)}?tab=settings`);
    await expect(page.getByTestId("project-skills-empty")).toBeVisible();

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}/new`, {
      waitUntil: "networkidle",
    });
    await page.getByRole("button", { name: "시작 도구" }).click();
    await expect(
      page.getByTestId("composer-skill-option-project:.agent-flow/skills::alpha-check"),
    ).toBeEnabled();
    await expect(
      page.getByTestId("composer-skill-option-project:.claude/skills::beta-guide"),
    ).toBeEnabled();
    await expect(page.getByTestId("composer-skill-option-catalog:beta-guide")).toHaveCount(0);

    const editor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(editor).toBeVisible();
    await editor.click();
    await page.keyboard.type("/skill:alpha-check /skill:be");
    const listbox = page.getByRole("listbox");
    await expect(listbox).toBeVisible();
    const betaOption = listbox.getByRole("option", { name: /\/skill:beta-guide/ });
    await expect(betaOption).toBeVisible();
    await betaOption.click();
    await page.keyboard.type("두 스킬로 점검해 줘");

    await expect(page.getByTestId("composer-multi-slash-skill-notice")).toBeVisible();
    await page.getByTestId("composer-promote-slash-skills-btn").click();
    await expect(page.getByTestId("composer-selected-skill-alpha-check")).toBeVisible();
    await expect(page.getByTestId("composer-selected-skill-beta-guide")).toBeVisible();

    await captureThemeMatrix(srv, page, "composer-multi-skill", "composer-selected-skills");

    const startPromise = page.waitForResponse(
      (r) => new URL(r.url()).pathname === "/api/sessions" && r.request().method() === "POST",
    );
    const sendBtn = page.getByRole("button", { name: "전송" });
    await expect(sendBtn).toBeEnabled({ timeout: 15_000 });
    await sendBtn.click();
    const startResponse = await startPromise;
    expect(startResponse.status()).toBeLessThan(300);
    const sentPayload = startResponse.request().postDataJSON() as {
      startMeta?: { pinnedSkills?: string[] };
    };
    expect(sentPayload.startMeta?.pinnedSkills).toEqual(["alpha-check", "beta-guide"]);
  } finally {
    await srv.stop();
  }
});
