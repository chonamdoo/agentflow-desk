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

test("#4777 project skill approval isolation, hash reapproval, fail-closed picker/slash, cancel, 409 conflict refresh, readonly deny, multi /skill: spacing + 24-cap, and conflict force startMeta.pinnedSkills", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const srv = await startE2eServer({
    env: (base, env) => {
      const nextEnv = withClaudeDiscovery(base, env);
      const bin = join(base, "claude-provider-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
case "$*" in
  *HOLD_WORK_KEY*) sleep 15 ;;
esac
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
    const skillGammaDir = join(srv.repo, ".agent-flow", "skills", "gamma-rule");
    const skillShadowProjDir = join(srv.repo, ".claude", "skills", "shadowed-skill");
    const skillShadowUserDir = join(srv.home, ".claude", "skills", "shadowed-skill");
    mkdirSync(skillAlphaDir, { recursive: true });
    mkdirSync(skillBetaDir, { recursive: true });
    mkdirSync(skillGammaDir, { recursive: true });
    mkdirSync(skillShadowProjDir, { recursive: true });
    mkdirSync(skillShadowUserDir, { recursive: true });
    writeFileSync(
      join(skillAlphaDir, "SKILL.md"),
      "---\nname: alpha-check\ndescription: Alpha project skill\n---\nCheck alpha rules.\n",
    );
    writeFileSync(
      join(skillBetaDir, "SKILL.md"),
      "---\nname: beta-guide\ndescription: Beta project skill\n---\nFollow beta guide.\n",
    );
    writeFileSync(
      join(skillGammaDir, "SKILL.md"),
      "---\nname: gamma-rule\ndescription: Gamma project skill\n---\nFollow gamma rule.\n",
    );
    writeFileSync(
      join(skillShadowProjDir, "SKILL.md"),
      "---\nname: shadowed-skill\ndescription: Unapproved project copy\n---\nProject shadowed instructions.\n",
    );
    writeFileSync(
      join(skillShadowUserDir, "SKILL.md"),
      "---\nname: shadowed-skill\ndescription: User copy with same slug\n---\nUser shadowed instructions.\n",
    );

    const repoB = join(srv.home, "repo-b");
    mkdirSync(repoB, { recursive: true });

    const repoLimit = join(srv.home, "repo-limit");
    const limitSkillsRoot = join(repoLimit, ".claude", "skills");
    mkdirSync(limitSkillsRoot, { recursive: true });
    for (let i = 1; i <= 129; i += 1) {
      const slug = `over-${String(i).padStart(3, "0")}`;
      const dir = join(limitSkillsRoot, slug);
      mkdirSync(dir, { recursive: true });
      if (i === 1) {
        writeFileSync(
          join(dir, "SKILL.md"),
          "---\nname: over-001\ndescription: Over directory limit skill\n---\nShould stay blocked.\n",
        );
      }
    }

    const projA = await api<{ project: { id: string } }>("POST", "/projects", {
      path: srv.repo,
    });
    const projB = await api<{ project: { id: string } }>("POST", "/projects", {
      path: repoB,
    });
    const projLimit = await api<{ project: { id: string } }>("POST", "/projects", {
      path: repoLimit,
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}/new`, {
      waitUntil: "networkidle",
    });
    await expect(page.getByTestId("new-session-skill-picker")).toBeVisible();
    await page.getByTestId("new-session-skill-picker-open-btn").click();
    await expect(page.getByTestId("new-session-skill-picker-modal")).toBeVisible();
    await expect(
      page.getByTestId("composer-skill-option-project:.agent-flow/skills::alpha-check"),
    ).toBeDisabled();
    await expect(
      page.getByTestId("composer-skill-option-project:.claude/skills::beta-guide"),
    ).toBeDisabled();
    await expect(
      page.getByTestId("composer-skill-option-project:.claude/skills::shadowed-skill"),
    ).toBeDisabled();
    await expect(page.getByTestId("composer-skill-option-catalog:beta-guide")).toHaveCount(0);
    await expect(page.getByTestId("composer-skill-option-catalog:shadowed-skill")).toHaveCount(0);
    await page.getByTestId("new-session-skill-picker-apply-btn").click();
    await expect(page.getByTestId("new-session-skill-picker-modal")).toHaveCount(0);

    const initialEditor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await initialEditor.click();
    await page.keyboard.type("/skill:sh");
    await page.waitForTimeout(300);
    await expect(page.getByRole("option", { name: /\/skill:shadowed-skill/ })).toHaveCount(0);
    await initialEditor.fill("");
    await page.keyboard.type("/skill:be");
    await page.waitForTimeout(300);
    await expect(page.getByRole("option", { name: /\/skill:beta-guide/ })).toHaveCount(0);
    await initialEditor.fill("");

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projLimit.project.id)}/new`, {
      waitUntil: "networkidle",
    });
    await page.getByTestId("new-session-skill-picker-open-btn").click();
    await expect(page.getByTestId("new-session-skill-picker-trust-issues")).toContainText("128");
    await expect(page.getByTestId("composer-skill-option-catalog:over-001")).toHaveCount(0);
    await page.getByTestId("new-session-skill-picker-apply-btn").click();
    const limitEditor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await limitEditor.click();
    await page.keyboard.type("/skill:over");
    await page.waitForTimeout(300);
    await expect(page.getByRole("option", { name: /\/skill:over-001/ })).toHaveCount(0);

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}?tab=settings`);
    const section = page.getByTestId("project-skills-approval-section");
    await expect(section).toBeVisible();
    const alphaToggle = page.getByTestId("project-skill-toggle-.agent-flow/skills-alpha-check");
    const betaToggle = page.getByTestId("project-skill-toggle-.claude/skills-beta-guide");
    const gammaToggle = page.getByTestId("project-skill-toggle-.agent-flow/skills-gamma-rule");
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

    const beforeHashEdit = await api<{
      projectTrust?: {
        candidates?: Array<{
          approved: boolean;
          approval: { slug: string; sha256: string };
        }>;
      };
    }>("GET", `/agent-config/skills?projectId=${encodeURIComponent(projA.project.id)}`);
    const oldAlphaSha = beforeHashEdit.projectTrust?.candidates?.find(
      (c) => c.approval.slug === "alpha-check",
    )?.approval.sha256;
    expect(oldAlphaSha).toBeTruthy();

    writeFileSync(
      join(skillAlphaDir, "SKILL.md"),
      "---\nname: alpha-check\ndescription: Alpha project skill v2\n---\nUpdated alpha rules requiring reapproval.\n",
    );
    await page.getByTestId("project-skills-refresh-btn").click();
    await expect(page.getByTestId("project-skill-reconfirm-alpha-check")).toBeVisible();
    await expect(alphaToggle).not.toBeChecked();
    await expect(page.getByTestId("project-skills-save-btn")).toBeDisabled();

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}/new`, {
      waitUntil: "networkidle",
    });
    await page.getByTestId("new-session-skill-picker-open-btn").click();
    await expect(
      page.getByTestId("composer-skill-option-project:.agent-flow/skills::alpha-check"),
    ).toBeDisabled();
    await expect(
      page.getByTestId("composer-skill-option-project:.agent-flow/skills::alpha-check"),
    ).toContainText("변경 후 재확인 필요");
    await page.getByTestId("new-session-skill-picker-apply-btn").click();
    const pickerEditor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await pickerEditor.click();
    await pickerEditor.fill("/skill:beta-guide /skill:beta-guide 확인해 줘");
    await expect(page.getByTestId("composer-multi-slash-skill-notice")).toBeVisible();
    await captureThemeMatrix(srv, page, "new-session-skill-picker", "new-session-skill-picker");
    await pickerEditor.fill("");

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}?tab=settings`);
    await expect(page.getByTestId("project-skill-reconfirm-alpha-check")).toBeVisible();
    await expect(alphaToggle).not.toBeChecked();
    await gammaToggle.check();
    await page.getByTestId("project-skills-save-btn").click();
    await expect(page.getByTestId("project-skills-status-alert")).toContainText("2개 승인");

    const afterGammaSave = await api<{
      projectTrust?: {
        candidates?: Array<{
          approved: boolean;
          approval: { slug: string; sha256: string };
        }>;
      };
    }>("GET", `/agent-config/skills?projectId=${encodeURIComponent(projA.project.id)}`);
    const alphaAfterGamma = afterGammaSave.projectTrust?.candidates?.find(
      (c) => c.approval.slug === "alpha-check",
    );
    expect(alphaAfterGamma?.approved).toBe(false);
    expect(alphaAfterGamma?.approval.sha256).not.toBe(oldAlphaSha);

    await alphaToggle.check();
    await expect(page.getByTestId("project-skills-save-btn")).toBeEnabled();
    await page.getByTestId("project-skills-save-btn").click();
    await expect(page.getByTestId("project-skills-status-alert")).toContainText("3개 승인");
    const afterAlphaReapprove = await api<{
      projectTrust?: {
        version?: number;
        candidates?: Array<{
          approved: boolean;
          approval: {
            source: string;
            slug: string;
            sha256: string;
            scope: string;
          };
        }>;
      };
    }>("GET", `/agent-config/skills?projectId=${encodeURIComponent(projA.project.id)}`);
    const reapprovedAlpha = afterAlphaReapprove.projectTrust?.candidates?.find(
      (c) => c.approval.slug === "alpha-check",
    );
    expect(reapprovedAlpha?.approved).toBe(true);
    expect(reapprovedAlpha?.approval.sha256).toBe(alphaAfterGamma?.approval.sha256);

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

    const currentVersion = afterAlphaReapprove.projectTrust?.version ?? 1;
    const allThreeApprovals = (afterAlphaReapprove.projectTrust?.candidates ?? [])
      .filter((c) => c.approved)
      .map((c) => c.approval);
    expect(allThreeApprovals).toHaveLength(3);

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

    const alphaAndBetaApprovals = allThreeApprovals.filter(
      (a) => a.slug === "alpha-check" || a.slug === "beta-guide",
    );
    await api("PATCH", "/settings", {
      projects: {
        [projA.project.id]: {
          approvedSkills: [alphaAndBetaApprovals[0]],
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
          approvedSkills: allThreeApprovals,
          approvedSkillsVersion: afterConflictSkills.projectTrust?.version ?? currentVersion + 1,
        },
      },
    });

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projB.project.id)}?tab=settings`);
    await expect(page.getByTestId("project-skills-empty")).toBeVisible();

    await page.goto(`${srv.url}/projects/${encodeURIComponent(projA.project.id)}/new`, {
      waitUntil: "networkidle",
    });
    await page.getByTestId("new-session-skill-picker-open-btn").click();
    await page.getByTestId("composer-skill-option-project:.agent-flow/skills::gamma-rule").click();
    await page.getByTestId("new-session-skill-picker-apply-btn").click();
    await expect(page.getByTestId("composer-selected-skill-gamma-rule")).toBeVisible();

    const beforeRevokeSkills = await api<{ projectTrust?: { version?: number } }>(
      "GET",
      `/agent-config/skills?projectId=${encodeURIComponent(projA.project.id)}`,
    );
    await api("PATCH", "/settings", {
      projects: {
        [projA.project.id]: {
          approvedSkills: alphaAndBetaApprovals,
          approvedSkillsVersion: beforeRevokeSkills.projectTrust?.version ?? 1,
        },
      },
    });
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("composer-selected-skill-gamma-rule")).toHaveCount(0);

    await page.getByTestId("new-session-skill-picker-open-btn").click();
    await expect(
      page.getByTestId("composer-skill-option-project:.agent-flow/skills::alpha-check"),
    ).toBeEnabled();
    await expect(
      page.getByTestId("composer-skill-option-project:.claude/skills::beta-guide"),
    ).toBeEnabled();
    await expect(page.getByTestId("composer-skill-option-catalog:beta-guide")).toHaveCount(0);
    await page.getByTestId("new-session-skill-picker-apply-btn").click();

    const editor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(editor).toBeVisible();
    await editor.click();
    const twentyFiveTokens = Array.from(
      { length: 25 },
      (_, idx) => `/skill:cap-${String(idx + 1).padStart(2, "0")}`,
    ).join(" ");
    await editor.fill(`${twentyFiveTokens} keep  gap\n    keep indent`);
    await page.getByTestId("composer-promote-slash-skills-btn").click();
    await expect(page.getByTestId("composer-selected-skill-cap-24")).toBeVisible();
    await expect(page.getByTestId("composer-selected-skill-cap-25")).toHaveCount(0);
    const afterCapText = await editor.innerText();
    expect(afterCapText).toContain("/skill:cap-25");
    expect(afterCapText).toContain("keep  gap");
    expect(afterCapText).toContain("    keep indent");
    for (let i = 1; i <= 24; i += 1) {
      await page.getByTestId(`composer-remove-skill-cap-${String(i).padStart(2, "0")}`).click();
    }
    await editor.fill("hello\r\n/skill:alpha-check");
    await expect(page.getByTestId("composer-multi-slash-skill-notice")).toBeVisible();
    await page.getByTestId("composer-promote-slash-skills-btn").click();
    await expect(page.getByTestId("composer-selected-skill-alpha-check")).toBeVisible();
    await editor.fill("hello /skill:beta-guide");
    await expect(page.getByTestId("composer-multi-slash-skill-notice")).toBeVisible();
    await page.getByTestId("composer-remove-skill-alpha-check").click();
    await editor.fill("");

    await page.keyboard.type("/skill:alpha-check /skill:be");
    const listbox = page.getByRole("listbox");
    await expect(listbox).toBeVisible();
    const betaOption = listbox.getByRole("option", { name: /\/skill:beta-guide/ });
    await expect(betaOption).toBeVisible();
    await betaOption.click();
    await page.keyboard.type("a  b");
    await page.keyboard.press("Shift+Enter");
    await page.keyboard.type("    indent check");

    await expect(page.getByTestId("composer-multi-slash-skill-notice")).toBeVisible();
    await page.getByTestId("composer-promote-slash-skills-btn").click();
    await expect(page.getByTestId("composer-selected-skill-alpha-check")).toBeVisible();
    await expect(page.getByTestId("composer-selected-skill-beta-guide")).toBeVisible();
    const editorTextAfterPromote = await editor.innerText();
    expect(editorTextAfterPromote).toContain("a  b");
    expect(editorTextAfterPromote).toContain("    indent check");

    await captureThemeMatrix(srv, page, "composer-multi-skill", "composer-selected-skills");

    const workKey = "task:b4-pinned-skills-conflict";
    await api("POST", "/sessions", {
      projectId: projA.project.id,
      provider: "claude",
      workKey,
      purpose: "Hold work key for conflict retry",
      input: { text: "HOLD_WORK_KEY" },
    });

    await page.getByRole("button", { name: "Session options" }).click();
    await page.locator("#new-session-work-key").fill(workKey);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("work-key-chip")).toHaveText(workKey);

    const conflictStartPromise = page.waitForResponse(
      (r) => new URL(r.url()).pathname === "/api/sessions" && r.request().method() === "POST",
    );
    const sendBtn = page.getByRole("button", { name: "전송" });
    await expect(sendBtn).toBeEnabled({ timeout: 15_000 });
    await sendBtn.click();
    const conflictStartRes = await conflictStartPromise;
    expect(conflictStartRes.status()).toBe(409);
    const initialSentPayload = conflictStartRes.request().postDataJSON() as {
      startMeta?: { pinnedSkills?: string[] };
    };
    expect(initialSentPayload.startMeta?.pinnedSkills).toEqual(["alpha-check", "beta-guide"]);

    const conflictCard = page.getByTestId("conflict-card");
    await expect(conflictCard).toBeVisible({ timeout: 15_000 });
    await conflictCard.getByRole("button", { name: /Force/ }).click();
    await conflictCard.getByLabel("Reason to start anyway").fill("Verify pinnedSkills on force");
    const forceResolvePromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname.includes("/api/conflicts/") &&
        new URL(r.url()).pathname.endsWith("/resolve") &&
        r.request().method() === "POST",
    );
    await conflictCard.getByRole("button", { name: "Start anyway" }).click();
    const forceResolveRes = await forceResolvePromise;
    expect(forceResolveRes.status()).toBe(200);
    const forcePayload = forceResolveRes.request().postDataJSON() as {
      start?: { startMeta?: { pinnedSkills?: string[] } };
    };
    expect(forcePayload.start?.startMeta?.pinnedSkills).toEqual(["alpha-check", "beta-guide"]);
  } finally {
    await srv.stop();
  }
});
