import { mkdirSync, readFileSync } from "node:fs";
import { delimiter, dirname, join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { expect, type Locator, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const longName = `한글긴프로젝트${"이름이아주깁니다".repeat(7)}끝`;

for (const { width, height, hasTouch } of [
  { width: 1280, height: 800, hasTouch: false },
  { width: 390, height: 550, hasTouch: true },
  { width: 1024, height: 540, hasTouch: true },
  { width: 430, height: 640, hasTouch: false },
]) {
  test.describe(`${width}x${height} ${hasTouch ? "touch" : "keyboard"}`, () => {
    test.use({ viewport: { width, height }, hasTouch });

    test("project target, search, project history and settings", async ({ page }, info) => {
      test.setTimeout(180_000);
      const server = await startE2eServer({
        useAfStub: false,
        pinPath: true,
        env: (base, env) => ({
          PATH: [dirname(process.execPath), "/usr/bin", "/bin"].join(delimiter),
          HOME: join(base, "user-home"),
          XDG_DATA_HOME: env.XDG_DATA_HOME,
          XDG_CONFIG_HOME: env.XDG_CONFIG_HOME,
          XDG_STATE_HOME: env.XDG_STATE_HOME,
          XDG_CACHE_HOME: env.XDG_CACHE_HOME,
          AGENT_FLOW_STATE_ROOT: env.AGENT_FLOW_STATE_ROOT,
          GIT_CONFIG_NOSYSTEM: "1",
          GIT_CONFIG_GLOBAL: "/dev/null",
          GIT_TERMINAL_PROMPT: "0",
          LC_ALL: "C",
          CODEDEN_HOME: env.CODEDEN_HOME,
          CODEDEN_UPDATE_CHECK: env.CODEDEN_UPDATE_CHECK,
          AFDESK_TEST: env.AFDESK_TEST,
          AFDESK_SERVER_BIN: env.AFDESK_SERVER_BIN,
        }),
      });
      try {
        const api = async (method: string, path: string, data?: unknown) => {
          const response = await page.request.fetch(`${server.url}/api${path}`, {
            method,
            data,
            headers: { authorization: `Bearer ${server.token}` },
          });
          expect(response.ok(), `${method} ${path}: ${response.status()}`).toBe(true);
          return response;
        };
        const snapshot = async () => Snapshot.parse(await (await api("GET", "/snapshot")).json());
        const create = async (start: number, end: number) => {
          for (let i = start; i <= end; i++) {
            const path = i === 1 ? server.repo : join(server.userHome, `dw1-${i}`);
            mkdirSync(path, { recursive: true });
            await api("POST", "/projects", { path, name: i === 100 ? longName : `작업 ${i}` });
          }
        };
        const open = (path: string) => page.goto(`${server.url}${path}`);
        const activate = (control: Locator) => (hasTouch ? control.tap() : control.press("Enter"));
        const capture = async (state: string) => {
          const layout = await page.evaluate(() => ({
            width: document.documentElement.clientWidth,
            height: document.documentElement.clientHeight,
            scrollWidth: document.documentElement.scrollWidth,
            dark: document.documentElement.classList.contains("dark"),
            focus: document.activeElement?.getAttribute("data-testid"),
          }));
          await info.attach(`${state}-layout`, {
            body: JSON.stringify(layout),
            contentType: "application/json",
          });
          await info.attach(state, { body: await page.screenshot(), contentType: "image/png" });
          expect(layout.scrollWidth).toBeLessThanOrEqual(layout.width);
        };
        await page.goto(server.launchUrl);
        await api("POST", "/setup/complete", {});
        await api("PATCH", "/settings", { appearance: { language: "ko" } });
        expect((await snapshot()).runner.providers.map((provider) => provider.id)).toEqual(["codex"]);
        await create(1, 24);
        const target = page.getByTestId("home-project-target-select");
        const dialog = page.getByRole("dialog");
        const filter = dialog.getByRole("searchbox");
        const choices = dialog.getByTestId(/^project-choice-/);
        for (const theme of ["light", "dark"]) {
          await open("/settings/general");
          const label = theme === "light" ? "라이트" : "다크";
          await activate(page.getByRole("button", { name: label, exact: true }));
          await expect.poll(async () => (await snapshot()).settings.appearance.theme).toBe(theme);
          await capture(`${theme}-pref0`);
          await open("/");
          await expect(target).toBeVisible();
          await expect.poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark"))).toBe(theme === "dark");
          await capture(`${theme}-home`);
          await activate(target);
          await expect(choices).toHaveCount(24);
          await capture(`${theme}-pick`);
          await page.keyboard.press("Escape");
          await expect(target).toBeFocused();
        }
        await create(25, 100);
        await open("/");
        await activate(target);
        await expect(choices).toHaveCount(100);
        await filter.press("End");
        await expect(choices.last()).toBeFocused();
        await expect(choices.last()).toBeInViewport();
        await capture("large");
        await filter.fill("해당없는프로젝트");
        await expect(choices).toHaveCount(0);
        await capture("empty");
        await filter.fill("한글긴프로젝트".normalize("NFD"));
        await expect(choices).toHaveCount(1);
        await expect(choices).toContainText(longName);
        await capture("find");
        await filter.press("Enter");
        await expect(target).toContainText(longName);
        await expect(target).toBeFocused();
        const project = (await snapshot()).projects.find((p) => p.name === longName);
        if (!project) throw new Error("Missing selected project");
        const marker = "dw1targetedrequest";
        const composer = page.getByLabel(/^(메시지|Message)$/);
        await composer.fill(marker);
        const delivered = page.waitForResponse((response) =>
          response.url().endsWith("/api/orchestration/home/project-request"),
        );
        await composer.press("Enter");
        const response = await delivered;
        expect(response.ok()).toBe(true);
        expect((await response.json()).projectId).toBe(project.id);
        await open("/search");
        const search = page.getByRole("searchbox", { name: "대화 기록 검색" });
        await expect(search).toBeVisible();
        await capture("search");
        await search.fill(marker);
        const first = page.locator("[data-search-hit]").first();
        await expect(first).toContainText(marker);
        await search.press("ArrowDown");
        await expect(first).toBeFocused();
        await capture("found");
        await first.press("Escape");
        await expect(search).toBeFocused();
        await page.context().setOffline(true);
        try {
          await search.fill("dw1unmatchedquery");
          await expect(first).toHaveCount(0);
          await expect(page.getByText(/오프라인입니다/)).toBeVisible();
          await capture("offline");
        } finally {
          await page.context().setOffline(false);
        }
        await expect(page.getByText("일치하는 결과 없음")).toBeVisible();
        const repo = (await snapshot()).projects.find((p) => p.path === server.repo);
        if (!repo) throw new Error("Missing local repository");
        const model = "gpt-6.2-sol";
        await api("PATCH", `/projects/${repo.id}`, {
          defaultProvider: "codex",
          defaultModel: model,
        });
        await open(`/projects/${repo.id}/new`);
        await expect(page.locator('[data-preflight="model"]')).toContainText(model);
        await expect(page.getByTestId("new-session")).toBeVisible();
        let starts = 0;
        page.on("request", (request) => {
          if (request.method() === "POST" && request.url().endsWith("/api/sessions")) starts++;
        });
        await composer.fill("dw1firstturn");
        const started = page.waitForResponse((res) =>
          res.request().method() === "POST" && res.url().endsWith("/api/sessions"),
        );
        await composer.press("Enter");
        await page.keyboard.press("Enter");
        const startResponse = await started;
        expect(startResponse.request().postDataJSON()).toMatchObject({
          projectId: repo.id,
          provider: "codex",
          model,
        });
        expect(startResponse.ok(), `start session: ${startResponse.status()}`).toBe(true);
        const { sessionId, status } = await startResponse.json();
        expect(status).toBe("started");
        await expect(page).toHaveURL(`${server.url}/sessions/${sessionId}`);
        const sessions = (await snapshot()).sessions.filter(
          (session) => session.role === "agent" && session.projectId === repo.id,
        );
        expect(sessions.map((s) => s.id)).toEqual([sessionId]);
        expect(starts).toBe(1);
        await open(`/projects/${project.id}?tab=overview`);
        await expect(page.getByTestId("project-open-overview")).toBeVisible();
        await capture("overview");
        await activate(page.getByTestId("project-tab-work"));
        await expect(page.getByTestId("project-tab-work")).toHaveAttribute("aria-selected", "true");
        await capture("tasks");
        await page.goBack();
        await expect(page).toHaveURL(/tab=overview/);
        for (const id of ["archive", "github", "settings"]) {
          await activate(page.getByTestId(`project-open-${id}`));
          await expect(page).toHaveURL(id === "archive" ? /archived=true/ : new RegExp(`tab=${id}`));
          await capture(id);
          await page.goBack();
          await expect(page).toHaveURL(/tab=overview/);
        }
        await open(`/projects/${project.id}/pm`);
        await expect(composer).toBeVisible();
        await capture("pm");
        await open(`/projects/${repo.id}?tab=overview`);
        await activate(
          page.getByTestId("project-overview").getByRole("link", { name: "프로젝트 비전" }),
        );
        await expect(page).toHaveURL(`${server.url}/projects/${repo.id}/vision`);
        const editor = page.getByTestId("vision-editor").getByRole("textbox");
        const createVision = page.getByRole("button", { name: "Create vision file" });
        await expect(editor).toBeEditable();
        await expect(editor).toHaveText("");
        await expect(createVision).toBeDisabled();
        await capture("vision-empty");
        const lines = ["# 안전한 배포", "", "## Protected areas", "- `src/dw1/**`"];
        const vision = lines.join("\n");
        const preview = page.getByTestId("vision-preview");
        await page.context().setOffline(true);
        try {
          await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
          await editor.focus();
          for (const [index, line] of lines.entries()) {
            if (index > 0) await page.keyboard.press("Enter");
            if (line) await page.keyboard.insertText(line);
          }
          await expect(preview.getByTestId("protected-globs")).toHaveText("src/dw1/**");
          await capture("vision-offline-draft");
        } finally {
          await page.context().setOffline(false);
        }
        await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(true);
        await expect(createVision).toBeEnabled();
        await activate(createVision);
        const confirm = dialog.getByRole("button", { name: "Save to file" });
        await expect(confirm).toBeVisible();
        await capture("vision-review");
        const visionUrl = `${server.url}/api/projects/${repo.id}/vision`;
        const saving = page.waitForResponse(
          (res) => res.url() === visionUrl && res.request().method() === "PUT",
        );
        await activate(confirm);
        const put = await saving;
        expect(put.request().postDataJSON()).toEqual({ vision });
        expect(put.ok(), `save vision: ${put.status()}`).toBe(true);
        const saved = { projectId: repo.id, path: repo.visionPath, exists: true, vision };
        expect(await put.json()).toMatchObject({ ...saved, ok: true });
        await expect(dialog).toHaveCount(0);
        await expect(
          page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
        ).toBeVisible();
        expect(readFileSync(join(repo.path, repo.visionPath), "utf8")).toBe(vision);
        const reloading = page.waitForResponse(
          (res) => res.url() === visionUrl && res.request().method() === "GET",
        );
        await page.reload();
        const get = await reloading;
        expect(get.ok(), `reload vision: ${get.status()}`).toBe(true);
        expect(await get.json()).toMatchObject(saved);
        await expect.poll(() => editor.locator(".cm-line").allTextContents()).toEqual(lines);
        await expect(preview.getByTestId("protected-globs")).toHaveText("src/dw1/**");
        await expect(page.getByRole("button", { name: "Review & save" })).toBeDisabled();
        await capture("vision");
        const remote = "# Changed on another device";
        const local = "# Unsaved local edit";
        await page.context().setOffline(true);
        try {
          await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
          await editor.focus();
          await page.keyboard.press("ControlOrMeta+a");
          await page.keyboard.insertText(local);
          await expect(editor).toHaveText(local);
          await api("PUT", `/projects/${repo.id}/vision`, { vision: remote });
        } finally {
          await page.context().setOffline(false);
        }
        await expect(page.getByText(/The saved vision changed/)).toBeVisible();
        await expect(editor).toHaveText(local);
        await activate(page.getByRole("button", { name: "Review & save" }));
        await expect(confirm).toBeVisible();
        await activate(dialog.getByRole("button", { name: "Keep editing" }));
        await expect(editor).toHaveText(local);
        expect(readFileSync(join(repo.path, repo.visionPath), "utf8")).toBe(remote);
        await activate(page.getByRole("button", { name: "Discard draft and load saved version" }));
        await expect(editor).toHaveText(remote);
        await expect(page.getByRole("button", { name: "Review & save" })).toBeDisabled();
        await open("/settings/general");
        const settingsSearch = page.getByTestId("settings-search");
        await settingsSearch.fill("색상");
        await capture("hubFind");
        await settingsSearch.press("Enter");
        await expect(page).toHaveURL(/\/bots/);
        await page.goBack();
        await expect(settingsSearch).toBeVisible();
        for (const [section, control] of [
          ["workflow", "settings-edit-workflows-btn"],
          ["providers", "add-provider-account-btn"],
          ["notifications", "quiet-hours-edit"],
          ["images", "image-engines"],
          ["budgets", "budgets-panel"],
          ["autonomy", "autonomy-cards"],
        ] as const) {
          await open(`/settings/${section}`);
          const surface = page.getByTestId(control);
          await expect(surface).toBeVisible();
          await capture(section);
          if (section === "providers" || section === "notifications") {
            await activate(surface);
            await expect(dialog).toBeVisible();
            await capture(section === "providers" ? "account" : "quiet");
            await page.keyboard.press("Escape");
            await expect(dialog).toHaveCount(0);
          }
        }
        await open("/settings/diagnostics");
        await expect(settingsSearch).toBeVisible();
        expect((await page.locator("body").innerText()).includes(server.token)).toBe(false);
        await capture("diagnose");
      } finally {
        await server.stop();
      }
    });
  });
}
