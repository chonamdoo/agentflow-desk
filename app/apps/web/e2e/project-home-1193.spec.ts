import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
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

test("#1193 Phase A: D-option neutral Home, 24-project picker, overwrite/undo, SPA draft isolation, and group room pills on real af-desk-server", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const projectsRoot = mkdtempSync(join(tmpdir(), "afdesk-1193-e2e-"));
  const writeRequests: { method: string; url: string }[] = [];

  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", { appearance: { language: "ko" } });

    const specs: { slug: string; name: string }[] = [
      { slug: "proj-01-essay", name: "동네 산책 에세이" },
      { slug: "proj-02-reading", name: "봄밤 낭독회" },
      { slug: "proj-03-newsletter", name: "동네 소식지" },
    ];
    for (let i = 4; i <= 24; i += 1) {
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
      agentHarness: "codex",
    });
    await api(server, page, "POST", "/bots", {
      botId: "bot-qa-check",
      slug: "bot-qa-check",
      displayName: "품질 점검",
      role: "coding",
      agentHarness: "codex",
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

    await test.step("neutral Home shows 3 cards and produces 0 writes", async () => {
      await page.goto(`${server.url}/`);
      await expect(page.getByTestId("home-d-guide")).toBeVisible();
      await expect(page.getByText("무엇을 도와드릴까요?")).toBeVisible();
      await expect(page.getByTestId("home-starter-writing")).toBeVisible();
      await expect(page.getByTestId("home-starter-todo")).toBeVisible();
      await expect(page.getByTestId("home-starter-resume-project")).toBeVisible();
      await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);
      await expect(page.getByText(/QA 상태/)).toHaveCount(0);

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

      await page.getByTestId("home-starter-resume-project").click();
      const picker = page.getByTestId("home-project-picker-dialog");
      await expect(picker).toBeVisible();
      await expect(picker.getByTestId("home-project-picker-count")).toContainText("24개");
      const last = picker.locator('[data-testid^="home-project-picker-item-"]').last();
      await last.scrollIntoViewIfNeeded();
      await expect(last).toBeInViewport({ ratio: 1 });
      expect((await last.boundingBox())?.height).toBeGreaterThanOrEqual(44);

      await picker.getByTestId("home-project-picker-search").fill("동네 산책");
      await expect(picker.getByTestId("home-project-picker-count")).toContainText("1개");
      await picker.getByTestId(`home-project-picker-item-${projA?.id}`).click();
      await expect(picker).toBeHidden();

      await expect(page.getByTestId("pm-d-guide")).toBeVisible();
      await expect(page.getByTestId("pm-project-context-pill")).toContainText("동네 산책 에세이");
      const header = page.locator('[data-slot="page-header"]');
      const start = header.getByRole("link", { name: "새 작업 시작" });
      for (const width of [360, 390, 768, 1024, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        await expect(start).toBeInViewport({ ratio: 1 });
        await expect(header.getByTestId("af-header-recovery-timer")).toBeInViewport({ ratio: 1 });
        await start.click({ trial: true });
      }
      await page.setViewportSize({ width: 1440, height: 900 });
      await expect(page.getByTestId("pm-starter-writing")).toBeVisible();
      await expect(page.getByTestId("pm-starter-todo")).toBeVisible();
      await expect(page.getByTestId("pm-starter-status")).toBeVisible();
      await expect(page.getByTestId("pm-starter-issues")).toHaveCount(0);
      await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);

      const pmComposer = page.getByLabel("메시지", { exact: true });
      await pmComposer.fill("에세이 전용 초안");

      const linkB = page.locator(`aside a[href="/projects/${projB?.id}"]`).first();
      await expect(linkB).toBeVisible();
      await linkB.click();
      await expect(page.getByTestId("pm-project-context-pill")).toContainText("봄밤 낭독회");
      await expect(page.getByLabel("메시지", { exact: true })).toHaveValue("");

      const linkA = page.locator(`aside a[href="/projects/${projA?.id}"]`).first();
      await linkA.click();
      await expect(page.getByTestId("pm-project-context-pill")).toContainText("동네 산책 에세이");
      await expect(page.getByLabel("메시지", { exact: true })).toHaveValue("에세이 전용 초안");
      expect(writeRequests).toHaveLength(0);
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
      expect(writeRequests).toHaveLength(0);
    });

    const afterSnap = await api<{ sessions: unknown[] }>(server, page, "GET", "/snapshot");
    expect(afterSnap.sessions.length).toBe(initialSessionCount);
    expect(writeRequests).toHaveLength(0);
  } finally {
    rmSync(projectsRoot, { recursive: true, force: true });
    await server.stop();
  }
});
