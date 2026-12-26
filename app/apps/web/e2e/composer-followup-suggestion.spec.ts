import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const evidenceDir = process.env.AF_EVIDENCE_DIR;

const LONG_PROMPT =
  "이번 변경 사항을 바탕으로 프로젝트의 핵심 동작 변경점, 회귀 위험 구간, 그리고 다음 배포 전에 반드시 확인해야 할 사용자 검증 시나리오와 롤백 절차를 한국어로 간결하고 명확하게 정리해서 변경 기록 초안을 작성해 주세요.";

test("empty composer shows server follow-up suggestion with Tab, cycle, Insert, and Esc", async ({
  page,
}) => {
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
            { label: "변경 기록 작성", prompt: "이번 변경 사항으로 변경 기록을 써 주세요." },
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
    await expect(bar).toBeVisible();
    await expect(composer).toHaveAttribute(
      "placeholder",
      "이번 변경 사항으로 변경 기록을 써 주세요.",
    );
    await expect(page.getByTestId("composer-followup-cycle")).toHaveText("1/3");
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "followup-light-1280.png") });
    }

    await req("PATCH", "/settings", {
      appearance: { language: "ko", theme: "dark" },
      followups: { enabled: true, sendOnClick: false },
    });
    await page.reload();
    await expect(bar).toBeVisible();
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "followup-dark-1280.png") });
    }

    await page.setViewportSize({ width: 320, height: 700 });
    await expect(bar).toBeVisible();
    const overflow320 = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflow320).toBe(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "followup-dark-320.png") });
    }

    await composer.focus();
    await page.keyboard.press("Enter");
    await expect(composer).toHaveValue("");
    await expect(bar).toBeVisible();

    await page.keyboard.press("ArrowDown");
    await expect(composer).toHaveAttribute(
      "placeholder",
      "이 수정에 대한 회귀 테스트를 추가해 주세요.",
    );
    await expect(page.getByTestId("composer-followup-cycle")).toHaveText("2/3");

    await page.keyboard.press("ArrowDown");
    await expect(composer).toHaveAttribute("placeholder", LONG_PROMPT);
    await expect(page.getByTestId("composer-followup-cycle")).toHaveText("3/3");
    const longMetrics = await composer.evaluate((el) => ({
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(longMetrics.scrollHeight).toBeLessThanOrEqual(longMetrics.clientHeight + 2);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "followup-long-dark-320.png") });
    }

    await page.keyboard.press("Tab");
    await expect(composer).toHaveValue(LONG_PROMPT);
    await expect(bar).toHaveCount(0);

    await composer.fill("");
    await expect(bar).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(bar).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
