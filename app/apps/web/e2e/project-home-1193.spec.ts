import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

async function api<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

test.use({ hasTouch: true });

for (const theme of ["dark", "light"] as const) {
  test(`#1215 ${theme}: project context, drafts, recipients and server receipts`, async ({
    page,
  }, info) => {
    test.setTimeout(60_000);
    await page.addInitScript((preference) => {
      localStorage.setItem("codeden.theme", JSON.stringify({ state: { preference }, version: 0 }));
    }, theme);
    const server = await startE2eServer({ pinPath: true, env: withClaudeDiscovery });
    const projectsRoot = mkdtempSync(join(tmpdir(), "afdesk-1193-e2e-"));
    const writeRequests: { method: string; url: string }[] = [];

    try {
      await page.goto(server.launchUrl);
      await api(server, page, "POST", "/setup/complete", {});
      await api(server, page, "PATCH", "/settings", {
        appearance: { language: "ko" },
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
          pm: { provider: "claude", model: discoveredModel },
          orchestrator: { provider: "claude", model: discoveredModel },
        },
      });

      const specs: { slug: string; name: string }[] = [
        { slug: "proj-01-booking", name: "예약 안내문 교정" },
        { slug: "proj-02-recordings", name: "녹취 기록" },
        { slug: "proj-03-maps", name: "안내 지도" },
      ];
      const longName = `자료집 교정 ${"LongProjectName".repeat(4)}`;
      specs.push({ slug: "proj-04-long", name: longName });
      for (let i = 5; i <= 24; i += 1) {
        const nn = String(i).padStart(2, "0");
        specs.push({ slug: `proj-${nn}-extra`, name: `샘플 프로젝트 ${nn}` });
      }

      const createdProjects: { id: string; name: string }[] = [];
      for (const spec of specs) {
        const dir = join(projectsRoot, spec.slug);
        mkdirSync(dir, { recursive: true });
        writeFileSync(join(dir, "README.md"), `# ${spec.name}\n`, "utf8");
        const res = await api<{ id?: string; project?: { id: string } }>(
          server,
          page,
          "POST",
          "/projects",
          {
            name: spec.name,
            defaultProvider: "claude",
            source: { type: "local", path: dir },
          },
        );
        const id = res.id ?? res.project?.id;
        expect(id).toBeTruthy();
        createdProjects.push({ id: id as string, name: spec.name });
      }

      await api(server, page, "POST", "/bots", {
        botId: "bot-release-lead",
        slug: "bot-release-lead",
        displayName: "릴리즈 리더",
        role: "coordinator",
        agentHarness: "claude",
        model: discoveredModel,
      });
      await api(server, page, "POST", "/bots", {
        botId: "bot-qa-check",
        slug: "bot-qa-check",
        displayName: "품질 점검",
        role: "coding",
        agentHarness: "claude",
        model: discoveredModel,
      });
      await api(server, page, "POST", "/bots/rooms", {
        roomId: "room-release-check",
        name: "릴리즈 점검",
        mode: "coordinator",
        coordinatorBotId: "bot-release-lead",
        members: ["bot-release-lead", "bot-qa-check"],
        autoRun: false,
      });

      const beforeSnap = await api<{ sessions: unknown[] }>(server, page, "GET", "/snapshot");
      const initialSessionCount = beforeSnap.sessions.length;

      page.on("request", (req) => {
        const method = req.method();
        const url = req.url();
        if (!url.startsWith(server.url)) return;
        if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
          if (!url.includes("/api/policy/evaluate")) {
            writeRequests.push({ method, url });
          }
        }
      });

      const capture = (name: string) =>
        page.screenshot({
          path: info.outputPath(`${theme}-${name}.png`),
          animations: "disabled",
        });

      await test.step("neutral Home shows 3 cards and produces 0 writes", async () => {
        await page.setViewportSize({ width: 1280, height: 800 });
        await page.goto(`${server.url}/`);
        await expect(page.getByTestId("home-d-guide")).toBeVisible();
        await expect
          .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
          .toBe(theme === "dark");
        await expect(page.getByText("무엇을 도와드릴까요?")).toBeVisible();
        await expect(page.getByTestId("home-starter-writing")).toBeVisible();
        await expect(page.getByTestId("home-starter-todo")).toBeVisible();
        await expect(page.getByTestId("home-starter-resume-project")).toBeVisible();
        await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);
        await expect(page.getByText(/QA 상태/)).toHaveCount(0);
        await capture("home-1280");

        await page.getByTestId("home-starter-todo").click();
        const composer = page.getByLabel("메시지", { exact: true });
        await expect(composer).toHaveValue(
          "다음에 할 일을 우선순위와 순서대로 정리해 줘. 먼저 확인할 점도 함께 적어 줘.",
        );
        expect(writeRequests).toHaveLength(0);
      });

      await test.step("starter-overwrite-dialog supports keep, append with whitespace+newline+attachment, undo, and replace+undo", async () => {
        const composer = page.getByLabel("메시지", { exact: true });
        const originalDraft = "  첫 줄 메모\n둘째 줄 메모  ";
        await composer.fill(originalDraft);
        await composer.evaluate((el, b64) => {
          const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
          const file = new File([bytes], "note.png", { type: "image/png" });
          const dt = new DataTransfer();
          dt.items.add(file);
          el.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, clipboardData: dt }));
        }, PNG_B64);
        await expect(page.getByRole("button", { name: "Remove note.png" })).toBeVisible();

        await page.getByTestId("home-starter-writing").click();
        const dialog = page.getByTestId("starter-overwrite-dialog");
        await expect(dialog).toBeVisible();
        await expect(dialog.getByTestId("starter-overwrite-attachments")).toContainText("1개");
        await capture("overwrite-1280");
        await dialog.getByTestId("starter-overwrite-keep").click();
        await expect(dialog).toBeHidden();
        await expect(composer).toHaveValue(originalDraft);

        await page.getByTestId("home-starter-todo").click();
        await expect(dialog).toBeVisible();
        await dialog.getByTestId("starter-overwrite-append").click();
        await expect(composer).toHaveValue(
          `${originalDraft}\n다음에 할 일을 우선순위와 순서대로 정리해 줘. 먼저 확인할 점도 함께 적어 줘.`,
        );
        await expect(page.getByRole("button", { name: "Remove note.png" })).toBeVisible();

        await page.getByTestId("starter-undo-replace").click();
        await expect(composer).toHaveValue(originalDraft);
        await expect(page.getByRole("button", { name: "Remove note.png" })).toBeVisible();

        await page.getByTestId("home-starter-writing").click();
        await expect(dialog).toBeVisible();
        await dialog.getByTestId("starter-overwrite-replace").click();
        await expect(composer).toHaveValue(
          "아래 메모를 읽고 핵심이 잘 드러나게 자연스럽게 다듬어 줘. 보내기 전에 내가 확인할 수 있게 초안으로만 보여 줘.",
        );
        await page.getByTestId("starter-undo-replace").click();
        await expect(composer).toHaveValue(originalDraft);
        expect(writeRequests).toHaveLength(0);
      });

      await test.step("24-project picker searches and opens non-GitHub project with neutral starters and SPA draft isolation", async () => {
        const projA = createdProjects[0];
        const projB = createdProjects[1];
        expect(projA).toBeTruthy();
        expect(projB).toBeTruthy();

        await page.setViewportSize({ width: 390, height: 844 });
        await page.getByTestId("home-starter-resume-project").tap();
        const picker = page.getByTestId("home-project-picker-dialog");
        await expect(picker).toBeVisible();
        await expect(picker.getByTestId("home-project-picker-count")).toContainText("24개");
        const last = picker.locator('[data-testid^="home-project-picker-item-"]').last();
        await last.scrollIntoViewIfNeeded();
        await expect(last).toBeInViewport({ ratio: 1 });
        expect((await last.boundingBox())?.height).toBeGreaterThanOrEqual(44);

        const search = picker.getByTestId("home-project-picker-search");
        await search.fill("예약 안내문");
        await expect(picker.getByTestId("home-project-picker-count")).toContainText("1개");
        await search.press("Tab");
        const choice = picker.getByTestId(`home-project-picker-item-${projA?.id}`);
        await expect(choice).toBeFocused();
        await capture("picker-390");
        await choice.press("Enter");
        await expect(picker).toBeHidden();

        await expect(page.getByTestId("pm-d-guide")).toBeVisible();
        await expect(page.getByTestId("pm-project-context-pill")).toContainText("예약 안내문 교정");
        await page.setViewportSize({ width: 1440, height: 900 });
        await expect(page.getByTestId("pm-starter-writing")).toBeVisible();
        await expect(page.getByTestId("pm-starter-todo")).toBeVisible();
        await expect(page.getByTestId("pm-starter-status")).toBeVisible();
        await expect(page.getByTestId("pm-starter-issues")).toHaveCount(0);
        await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);

        const pmComposer = page.getByLabel("메시지", { exact: true });
        await pmComposer.fill("예약 전용 초안");

        const linkB = page.locator(`aside a[href="/projects/${projB?.id}"]`).first();
        await expect(linkB).toBeVisible();
        const actions = page.getByTestId(`sidebar-project-new-task-${projB?.id}`);
        const projectBox = await linkB.boundingBox();
        const actionsBox = await actions.boundingBox();
        expect(projectBox && projectBox.x + projectBox.width).toBeLessThanOrEqual(
          actionsBox?.x ?? 0,
        );
        await capture("project-switch");
        await linkB.click();
        await expect(page.getByTestId("pm-project-context-pill")).toContainText("녹취 기록");
        await expect(page.getByLabel("메시지", { exact: true })).toHaveValue("");

        const linkA = page.locator(`aside a[href="/projects/${projA?.id}"]`).first();
        await linkA.click();
        await expect(page.getByTestId("pm-project-context-pill")).toContainText("예약 안내문 교정");
        await expect(page.getByLabel("메시지", { exact: true })).toHaveValue("예약 전용 초안");
        expect(writeRequests).toHaveLength(0);
      });

      await test.step("a long project title and every example scroll above the input", async () => {
        const project = createdProjects[3];
        if (!project) throw new Error("Expected a long project name");
        const guide = page.getByTestId("pm-d-guide");
        const title = guide.getByRole("heading", { name: longName });
        const input = page.getByLabel("메시지", { exact: true });
        for (const width of [1280, 390, 360]) {
          await page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
          await page.goto(`${server.url}/projects/${project.id}`);
          await expect(title).toBeInViewport({ ratio: 1 });
          await capture(`project-${width}`);
          for (const item of [
            title,
            guide.getByTestId("pm-starter-writing"),
            guide.getByTestId("pm-starter-todo"),
            guide.getByTestId("pm-starter-status"),
          ]) {
            await item.scrollIntoViewIfNeeded();
            await expect(item).toBeInViewport({ ratio: 1 });
            const rect = await item.boundingBox();
            const box = await input.boundingBox();
            expect(rect && rect.y + rect.height).toBeLessThanOrEqual(box?.y ?? 0);
          }
          await capture(`examples-${width}`);
        }
        await guide.getByTestId("pm-starter-status").tap();
        await expect(input).toBeFocused();
        await expect(input).toBeInViewport({ ratio: 1 });
        await expect(input).not.toHaveValue("");
        await page.setViewportSize({ width: 1440, height: 900 });
      });

      await test.step("group room renders audience and reply target pills without writes", async () => {
        await page.goto(`${server.url}/bots?room=room-release-check`);
        const audiencePill = page.getByTestId("room-audience-pill");
        const replyTargetPill = page.getByTestId("room-reply-target-pill");
        await expect(audiencePill).toBeVisible();
        await expect(replyTargetPill).toBeVisible();
        await expect(audiencePill).toContainText("공개:");
        await expect(audiencePill).toContainText("릴리즈 리더");
        await expect(audiencePill).toContainText("품질 점검");
        await expect(replyTargetPill).toContainText("답장:");
        await capture("room");
        expect(writeRequests).toHaveLength(0);
      });

      const afterSnap = await api<{ sessions: unknown[] }>(server, page, "GET", "/snapshot");
      expect(afterSnap.sessions.length).toBe(initialSessionCount);
      expect(writeRequests).toHaveLength(0);

      const project = createdProjects[2];
      if (!project) throw new Error("Expected the third project");
      const send = async (path: string, submit: () => Promise<void>) => {
        const [res] = await Promise.all([
          page.waitForResponse(
            (r) => r.request().method() === "POST" && r.url().endsWith(`/api${path}`),
          ),
          submit(),
        ]);
        expect(res.ok(), `${path}: ${res.status()} ${await res.text()}`).toBe(true);
        await info.attach("delivery", {
          contentType: "application/json",
          body: JSON.stringify({
            path,
            status: res.status(),
            request: res.request().postDataJSON(),
            response: await res.json(),
          }),
        });
        return res;
      };

      await test.step("only the explicitly selected group member is asked to reply", async () => {
        const target = { mode: "bot", botId: "bot-qa-check" };
        await page.getByTestId("room-reply-target-pill").tap();
        await page.getByTestId(`room-reply-option-bot-${target.botId}`).tap();
        const input = page.getByTestId("room-composer-input");
        const content = "공동 검토 범위를 알려 줘.";
        await input.fill(content);
        expect(writeRequests).toEqual([]);
        const room = "/bots/rooms/room-release-check";
        const res = await send(`${room}/messages`, () => input.press("Enter"));
        expect(res.request().postDataJSON()).toMatchObject({ content, replyTarget: target });
        const result = await api<{ messages: { senderRole: string; content: string }[] }>(
          server,
          page,
          "GET",
          room,
        );
        expect(
          result.messages.filter((m) => m.senderRole === "user").map((m) => m.content),
        ).toEqual([content]);
      });

      await test.step("private request is stored in the chosen bot's own conversation", async () => {
        const bot = "/bots/bot-release-lead";
        await page.goto(`${server.url}${bot}`);
        const form = page.getByTestId("bot-run-form");
        await expect(form).toContainText("받는 봇: 릴리즈 리더");
        await capture("private-bot");
        const content = "배포 일정을 정리해 줘.";
        await page.getByTestId("bot-run-prompt-input").fill(content);
        const path = `${bot}/messages`;
        await send(path, () => page.getByTestId("bot-run-submit-btn").tap());
        const history = await api<{ messages: { content: string }[] }>(server, page, "GET", path);
        expect(history.messages.filter((m) => m.content === content)).toHaveLength(1);
      });

      await test.step("new conversation shows the same permission in the menu and trigger", async () => {
        await page.goto(`${server.url}/projects/${project.id}/new`);
        const name = page.getByTestId("new-session-project-name");
        await expect(name).toContainText(project.name);
        const permissions = page.getByRole("button", { name: "권한", exact: true });
        await permissions.tap();
        await page
          .getByTestId("permissions-menu")
          .getByText("승인 후 실행", { exact: true })
          .click();
        await expect(permissions).toHaveText("승인 후 실행");
        await name.press("Enter");
        await expect(page).toHaveURL(`${server.url}/projects/${project.id}`);
      });

      await test.step("home routes to the selected PM, with durable proof and working links", async () => {
        await page.goto(`${server.url}/`);
        const picker = page.getByTestId("home-project-target-select");
        await picker.selectOption(project.id);
        const message = page.getByLabel("메시지", { exact: true });
        const content = "표지판 위치를 확인해 줘.";
        const remove = page.getByRole("button", { name: "Remove note.png" });
        await expect(remove).toBeVisible();
        await message.fill(content);
        const writesBefore = writeRequests.length;
        await message.press("Enter");
        const blocked = "PM 직접 요청에는 첨부 파일을 함께 보낼 수 없어요";
        await expect(page.getByTestId("home-project-request-error")).toContainText(blocked);
        await expect(page.getByText(blocked)).toHaveCount(1);
        await expect(message).toHaveValue(content);
        await expect(picker).toHaveValue(project.id);
        await expect(remove).toBeVisible();
        expect(writeRequests).toHaveLength(writesBefore);
        await capture("pm-attachment-blocked");
        await remove.tap();
        await expect(remove).toBeHidden();
        await expect(message).toHaveValue(content);
        const res = await send("/orchestration/home/project-request", () => message.press("Enter"));
        expect(writeRequests).toHaveLength(writesBefore + 1);
        expect(res.request().postDataJSON()).toMatchObject({
          content,
          targetProjectId: project.id,
        });
        const receipt = await res.json();
        expect(receipt).toMatchObject({ kind: "delivered", projectId: project.id });
        const detail = await api<{ items: { item: { kind: string; input: { text: string } } }[] }>(
          server,
          page,
          "GET",
          `/sessions/${receipt.sessionId}/snapshot`,
        );
        expect(
          detail.items
            .filter(({ item }) => item.kind === "user_message")
            .map(({ item }) => item.input.text),
        ).toEqual([content]);
        await expect(page.getByTestId("home-project-delivered-project")).toHaveAttribute(
          "href",
          `/projects/${project.id}/pm`,
        );
        await expect(page.getByText(blocked)).toHaveCount(0);
        await capture("pm-delivery");
        await page.getByTestId("home-project-evidence-link").press("Enter");
        await expect(page).toHaveURL(`${server.url}/sessions/${receipt.sessionId}`);
        await expect(page.getByText(content, { exact: true }).first()).toBeVisible();
      });
    } finally {
      rmSync(projectsRoot, { recursive: true, force: true });
      await server.stop();
    }
  });
}
