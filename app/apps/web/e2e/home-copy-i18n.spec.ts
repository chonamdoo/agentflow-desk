import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

test("G-29 & G-58: Home empty-state copy and Composer i18n on real af-desk-server", async ({
  page,
}) => {
  const server: E2eServer = await startE2eServer({ useAfStub: true });
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", { appearance: { language: "en" } });

    const snap = await api<{
      projects: unknown[];
      capabilities?: { items?: Record<string, { state: string }> };
    }>(server, page, "GET", "/snapshot");
    expect(snap.projects).toHaveLength(0);
    expect(snap.capabilities?.items?.["github.sync"]?.state).toBe("available");

    await test.step("0 projects in English shows honest onboarding copy and non-project suggestions", async () => {
      await page.goto(`${server.url}/`);
      await expect(page.getByText("What should we build?")).toBeVisible();
      await expect(
        page.getByText(
          "No projects are registered yet. Add a project folder below, or start a read-only chat here to plan your next task or ask how AgentFlow works.",
        ),
      ).toBeVisible();
      await expect(
        page.getByRole("button", { name: "Help me break down a feature idea into clear tasks" }),
      ).toBeVisible();
      await expect(page.getByText(/Run a security audit across all projects/)).toHaveCount(0);
      await expect(page.getByText(/Which pull requests are waiting on me/)).toHaveCount(0);
      await expect(page.getByText(/Triage the open issues/)).toHaveCount(0);

      const enComposer = page.getByLabel("Message", { exact: true });
      await expect(enComposer).toHaveAttribute(
        "placeholder",
        "Ask Home to plan an idea or explain how AgentFlow works…",
      );
      await expect(page.getByRole("group", { name: "Message composer" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Attach files" })).toBeVisible();

      await page
        .getByRole("button", { name: "Help me break down a feature idea into clear tasks" })
        .click();
      await expect(enComposer).toHaveValue("Help me break down a feature idea into clear tasks");
      await enComposer.fill("");
    });

    await test.step("switching to Korean translates Home empty copy, Composer placeholder, aria-labels, and tooltip", async () => {
      await page.getByTestId("sidebar-language-toggle").click();
      await expect(page.getByText("무엇을 만들어 볼까요?")).toBeVisible();
      await expect(
        page.getByText(
          "아직 등록된 프로젝트가 없습니다. 아래에서 프로젝트 폴더를 추가하거나, 이곳에서 읽기 전용 대화로 작업 계획을 세우고 사용법을 물어보세요.",
        ),
      ).toBeVisible();
      await expect(
        page.getByRole("button", {
          name: "새 기능 아이디어를 단계별 작업 계획으로 정리해 주세요",
        }),
      ).toBeVisible();
      await expect(page.getByText(/보안 감사/)).toHaveCount(0);
      await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);

      const koComposer = page.getByLabel("메시지", { exact: true });
      await expect(koComposer).toHaveAttribute(
        "placeholder",
        "홈에 작업 계획을 세우거나 AgentFlow 사용법을 물어보세요…",
      );
      await expect(page.getByRole("group", { name: "메시지 입력창" })).toBeVisible();
      const attachBtn = page.getByRole("button", { name: "파일 첨부" });
      await expect(attachBtn).toBeVisible();
      await attachBtn.hover();
      await expect(page.getByText("파일을 첨부하거나 이미지를 붙여넣으세요")).toBeVisible();
      await expect(
        page.getByRole("button", {
          name: /^(받아쓰기 ·|이 브라우저에서는 음성 받아쓰기를 사용할 수 없습니다)/,
        }),
      ).toBeVisible();
    });

    await test.step("adding a project shows the read-only Home copy and the available GitHub PR suggestion", async () => {
      await api(server, page, "POST", "/projects", {
        path: server.repo,
      });

      await page.reload();
      await expect(page.getByText("무엇을 만들어 볼까요?")).toBeVisible();
      await expect(
        page.getByText("프로젝트 진행 상황, 미완료 작업, 최근 실행 결과를 물어보세요."),
      ).toBeVisible();
      await expect(
        page.getByRole("button", { name: "내 프로젝트들에서 지금 어떤 작업이 진행 중인가요?" }),
      ).toBeVisible();
      await expect(
        page.getByRole("button", {
          name: "최근 실행 기록과 QA 상태, 검증 결과를 요약해 주세요",
        }),
      ).toBeVisible();
      await expect(
        page.getByRole("button", { name: "내 확인을 기다리는 풀 리퀘스트가 어떤 것인가요?" }),
      ).toBeVisible();
      await expect(page.getByText(/보안 감사/)).toHaveCount(0);
      await expect(page.getByLabel("메시지", { exact: true })).toHaveAttribute(
        "placeholder",
        "홈에 프로젝트 진행 상황을 묻거나 다음 작업을 계획해 보세요…",
      );

      await page.getByTestId("sidebar-language-toggle").click();
      await expect(page.getByText("What should we build?")).toBeVisible();
      await expect(page.getByLabel("Message", { exact: true })).toHaveAttribute(
        "placeholder",
        "Ask Home to check project progress, review status, or plan work…",
      );
      await expect(
        page.getByRole("button", { name: "Which pull requests are waiting on me?" }),
      ).toBeVisible();
    });
  } finally {
    await server.stop();
  }
});
