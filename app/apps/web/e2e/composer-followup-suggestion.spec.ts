import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

const evidenceDir = process.env.AF_EVIDENCE_DIR;

const FIRST_PROMPT = "이번 변경 사항으로 변경 기록을 써 주세요.";
const LONG_PROMPT =
  "이번 변경 사항을 바탕으로 프로젝트의 핵심 동작 변경점, 회귀 위험 구간, 그리고 다음 배포 전에 반드시 확인해야 할 사용자 검증 시나리오와 롤백 절차를 한국어로 간결하고 명확하게 정리해서 변경 기록 초안을 작성해 주세요.";

test("empty composer shows one tappable follow-up suggestion with Tab, arrows, Esc, and send on click", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const server = await startE2eServer();
  try {
    if (evidenceDir) mkdirSync(evidenceDir, { recursive: true });
    const headers = { authorization: `Bearer ${server.token}` };
    const req = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };

    await req("POST", "/setup/complete", {});
    await req("PATCH", "/settings", {
      appearance: { language: "ko", theme: "light" },
      followups: { enabled: true, sendOnClick: false },
    });
    const projectRes = (await req("POST", "/projects", {
      name: "Followup Demo",
      path: server.repo,
    })) as { project?: { id: string }; id?: string };
    const projectId = projectRes.project?.id ?? projectRes.id;
    expect(projectId).toBeTruthy();

    const sessionRes = (await req("POST", "/sessions", {
      projectId,
      role: "agent",
      provider: "claude",
      purpose: "Followup test",
    })) as { sessionId?: string; session?: { id: string }; id?: string };
    const sessionId = sessionRes.sessionId ?? sessionRes.session?.id ?? sessionRes.id;
    if (!sessionId) throw new Error("Missing session id");

    const snap = (await req("GET", `/sessions/${encodeURIComponent(sessionId)}`)) as {
      session: { rootThreadId: string };
    };
    const threadId = snap.session.rootThreadId;
    const now = new Date().toISOString();
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      db.prepare(
        `INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
         VALUES (?, 't-followup-1', ?, 'completed', ?, ?)`,
      ).run(sessionId, threadId, now, now);
      db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, 'm-followup-1', ?, 't-followup-1', 0, 'assistant_message', 'completed', ?, ?, ?)`,
      ).run(
        sessionId,
        threadId,
        JSON.stringify({
          id: "m-followup-1",
          kind: "assistant_message",
          status: "completed",
          text: "변경 사항을 정리했어요.",
        }),
        now,
        now,
      );
      db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, 'f-followup-1', ?, 't-followup-1', 1, 'followups', 'completed', ?, ?, ?)`,
      ).run(
        sessionId,
        threadId,
        JSON.stringify({
          id: "f-followup-1",
          kind: "followups",
          status: "completed",
          source: "agent",
          suggestions: [
            { label: "변경 기록 작성", prompt: FIRST_PROMPT },
            { label: "테스트 추가", prompt: "이 수정에 대한 회귀 테스트를 추가해 주세요." },
            { label: "상세 검증 초안", prompt: LONG_PROMPT },
          ],
        }),
        now,
        now,
      );
    } finally {
      db.close();
    }

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const composer = page.getByRole("combobox", { name: "메시지" });
    const bar = page.getByTestId("composer-followup-suggestion");
    const row = page.getByTestId("composer-followup-apply");
    const measured: object[] = [];
    const measure = async (label: string) => {
      const box = await row.evaluate((el) => {
        const field = document.querySelector<HTMLElement>(".message-box .message-body");
        const frame = el.closest(".message-box");
        if (!field || !frame) throw new Error("Missing composer");
        const canvas = document.createElement("canvas").getContext("2d");
        if (!canvas) throw new Error("Missing canvas");
        const luminance = (color: string) => {
          canvas.fillStyle = color;
          canvas.fillRect(0, 0, 1, 1);
          const [r = 0, g = 0, b = 0] = [...canvas.getImageData(0, 0, 1, 1).data].map((value) => {
            const c = value / 255;
            return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
          });
          return 0.2126 * r + 0.7152 * g + 0.0722 * b;
        };
        const style = getComputedStyle(el);
        const [light = 0, dark = 0] = [
          luminance(style.color),
          luminance(style.backgroundColor),
        ].sort((a, b) => b - a);
        const button = el.getBoundingClientRect();
        const input = field.getBoundingClientRect();
        const outer = frame.getBoundingClientRect();
        const fieldStyle = getComputedStyle(field);
        const narrow = window.innerWidth < 768;
        const expectedBoxInset = narrow ? 12 : Math.min(16, Math.max(12, outer.width * 0.024));
        const expectedBoxTopInset = narrow ? 10 : Math.min(16, Math.max(12, outer.width * 0.022));
        const expectedVisualTextGap = narrow ? 16 : 8;
        const boxTopInset = button.top - outer.top;
        const rowBoxLeftInset = button.left - outer.left;
        const rowBoxRightInset = outer.right - button.right;
        const inputBoxLeftInset = input.left - outer.left;
        const inputBoxRightInset = outer.right - input.right;
        const rowTextLeftInset = rowBoxLeftInset + Number.parseFloat(style.paddingLeft);
        const rowTextRightInset = rowBoxRightInset + Number.parseFloat(style.paddingRight);
        const inputTextLeftInset = inputBoxLeftInset + Number.parseFloat(fieldStyle.paddingLeft);
        const inputTextRightInset = inputBoxRightInset + Number.parseFloat(fieldStyle.paddingRight);
        const gapToInput = input.top - button.bottom;
        const visualTextGap = gapToInput + Number.parseFloat(fieldStyle.paddingTop);
        return {
          height: button.height,
          contrast: Math.round(((light + 0.05) / (dark + 0.05)) * 100) / 100,
          opacity: style.opacity,
          gapToInput,
          visualTextGap,
          boxTopInset,
          rowBoxLeftInset,
          rowBoxRightInset,
          inputBoxLeftInset,
          inputBoxRightInset,
          rowTextLeftInset,
          rowTextRightInset,
          inputTextLeftInset,
          inputTextRightInset,
          expectedBoxInset,
          expectedBoxTopInset,
          expectedVisualTextGap,
          rowClipped: el.scrollHeight - el.clientHeight,
          overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
      });
      measured.push({ label, ...box });
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.contrast).toBeGreaterThanOrEqual(4.5);
      expect(box.opacity).toBe("1");
      expect(box.gapToInput).toBeGreaterThanOrEqual(8);
      expect(Math.abs(box.gapToInput - 8)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.visualTextGap - box.expectedVisualTextGap)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.boxTopInset - box.expectedBoxTopInset)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowBoxLeftInset - box.expectedBoxInset)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowBoxRightInset - box.expectedBoxInset)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.inputBoxLeftInset - box.expectedBoxInset)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.inputBoxRightInset - box.expectedBoxInset)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowBoxLeftInset - box.inputBoxLeftInset)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowBoxRightInset - box.inputBoxRightInset)).toBeLessThanOrEqual(1);
      expect(box.inputTextLeftInset).toBeGreaterThanOrEqual(16);
      expect(box.inputTextRightInset).toBeGreaterThanOrEqual(16);
      expect(Math.abs(box.inputTextLeftInset - (box.expectedBoxInset + 4))).toBeLessThanOrEqual(1);
      expect(Math.abs(box.inputTextRightInset - (box.expectedBoxInset + 4))).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowTextLeftInset - (box.expectedBoxInset + 12))).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowTextRightInset - (box.expectedBoxInset + 12))).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowTextLeftInset - box.inputTextLeftInset - 8)).toBeLessThanOrEqual(1);
      expect(Math.abs(box.rowTextRightInset - box.inputTextRightInset - 8)).toBeLessThanOrEqual(1);
      expect(box.rowClipped).toBeLessThanOrEqual(0);
      expect(box.overflowX).toBe(0);
      if (evidenceDir) await page.screenshot({ path: join(evidenceDir, `followup-${label}.png`) });
    };

    await expect(row).toHaveText(FIRST_PROMPT);
    await expect(row).toHaveAccessibleName(`넣기: ${FIRST_PROMPT}`);
    await expect(composer).not.toHaveAttribute("data-placeholder", FIRST_PROMPT);
    await expect(bar.getByRole("button")).toHaveCount(1);

    for (const theme of ["light", "dark"] as const) {
      await req("PATCH", "/settings", { appearance: { language: "ko", theme } });
      await page.reload();
      await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
      for (const width of [320, 360, 390, 768, 1024, 1440]) {
        await page.setViewportSize({ width, height: 800 });
        await expect(row).toBeVisible();
        await measure(`${theme}-${width}`);
      }
      await page.setViewportSize({ width: 844, height: 390 });
      await expect(page.locator('[data-e810-shell="true"]')).toHaveAttribute(
        "data-phone-landscape",
        "true",
      );
      const gap = await row.evaluate((el) => {
        const input = el.closest(".message-box")?.querySelector(".message-body");
        if (!input) throw new Error("Missing composer");
        return el.getBoundingClientRect().top - input.getBoundingClientRect().bottom;
      });
      expect(gap).toBeGreaterThanOrEqual(8);
      expect(gap).toBeLessThanOrEqual(9);
    }

    await page.setViewportSize({ width: 320, height: 700 });
    await composer.focus();
    await page.keyboard.press("Enter");
    await expectComposerValue(composer, "");
    await expect(row).toHaveText(FIRST_PROMPT);
    await page.keyboard.press("ArrowDown");
    await expect(row).toHaveText("이 수정에 대한 회귀 테스트를 추가해 주세요.");
    await page.keyboard.press("ArrowDown");
    await expect(row).toHaveText(LONG_PROMPT);
    await expect(composer).toBeFocused();
    await measure("dark-320-long");

    await row.click();
    await expectComposerValue(composer, LONG_PROMPT);
    await expect(composer).toBeFocused();
    await expect(bar).toHaveCount(0);
    const frame = page.locator(".message-box").filter({ has: composer });
    await expect(frame).not.toHaveAttribute("data-has-suggestion", "true");
    await expect(frame).toHaveCSS("padding-top", "4px");

    await composer.fill("");
    await expect(row).toHaveText(LONG_PROMPT);
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Tab");
    await expectComposerValue(composer, "이 수정에 대한 회귀 테스트를 추가해 주세요.");

    await composer.fill("");
    await expect(bar).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(bar).toHaveCount(0);

    await req("PATCH", "/settings", { followups: { enabled: true, sendOnClick: true } });
    await page.reload();
    await expect(row).toHaveAccessibleName(`보내기: ${FIRST_PROMPT}`);
    const sent: unknown[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && request.url().includes(`/sessions/${sessionId}/`))
        sent.push(request.postDataJSON());
    });
    await composer.click();
    await page.keyboard.type("직접 쓴 글");
    await expectComposerValue(composer, "직접 쓴 글");
    await expect(bar).toHaveCount(0);
    expect(sent).toEqual([]);
    await composer.fill("");
    await row.click();
    await expect
      .poll(() => sent.filter((body) => JSON.stringify(body).includes(FIRST_PROMPT)).length)
      .toBe(1);
    await expect(page.getByTestId("transcript-scroll")).toContainText(FIRST_PROMPT);
    await expectComposerValue(composer, "");
    writeFileSync(info.outputPath("followup-layout.json"), JSON.stringify(measured, null, 2));
  } finally {
    await server.stop();
  }
});
