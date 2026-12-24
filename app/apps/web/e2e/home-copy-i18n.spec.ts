import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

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
      await page.goto(`${server.url}/home`);
      await expect(page.getByText("How can I help?")).toBeVisible();
      await expect(page.getByText("A place to work with your AI teammates.")).toBeVisible();
      await expect(page.getByRole("button", { name: "Polish writing" })).toBeVisible();
      await expect(page.getByText(/Run a security audit across all projects/)).toHaveCount(0);
      await expect(page.getByText(/Which pull requests are waiting on me/)).toHaveCount(0);
      await expect(page.getByText(/Triage the open issues/)).toHaveCount(0);

      const enComposer = page.getByLabel("Message", { exact: true });
      await expect(enComposer).toHaveAttribute(
        "placeholder",
        "Ask Home to plan an idea or explain how AgentFlow works…",
      );
      await expect(page.getByRole("group", { name: "Message composer" })).toBeVisible();
      const attachBtn = page.getByRole("button", { name: "Attach files" });
      await expect(attachBtn).toBeVisible();
      await expect(attachBtn).toHaveText("");
      await attachBtn.focus();
      await expect(page.getByRole("tooltip", { name: "Add", exact: true })).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(page.getByRole("tooltip", { name: "Add", exact: true })).toHaveCount(0);

      await page.getByRole("button", { name: "Organize next steps" }).click();
      await expect(enComposer).toHaveValue(
        "Organize my next steps in priority order and note anything I should check first.",
      );
      await enComposer.fill("");
    });

    await test.step("switching to Korean translates Home empty copy, Composer placeholder, aria-labels, and tooltip", async () => {
      await (await openSidebarActions(page)).getByTestId("sidebar-language-toggle").click();
      await expect(page.getByText("무엇을 도와드릴까요?")).toBeVisible();
      await expect(page.getByText("AI 동료들과 함께 일하는 공간")).toBeVisible();
      await expect(page.getByRole("button", { name: "할 일 정리하기" })).toBeVisible();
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
      await expect(attachBtn).toHaveText("");
      await attachBtn.hover();
      await expect(page.getByRole("tooltip", { name: "추가", exact: true })).toBeVisible();
      await page.mouse.move(640, 350, { steps: 12 });
      await expect(page.getByRole("tooltip", { name: "추가", exact: true })).toHaveCount(0);
      await expect(
        page.getByRole("button", {
          name: /^(받아쓰기 ·|이 브라우저에서는 음성 받아쓰기를 사용할 수 없습니다)/,
        }),
      ).toBeVisible();
    });

    await test.step("adding a project keeps Home neutral and offers the project picker", async () => {
      await api(server, page, "POST", "/projects", {
        path: server.repo,
      });

      await page.reload();
      await expect(page.getByText("무엇을 도와드릴까요?")).toBeVisible();
      await expect(page.getByText("AI 동료들과 함께 일하는 공간")).toBeVisible();
      await expect(page.getByRole("button", { name: "글 다듬기" })).toBeVisible();
      await expect(page.getByRole("button", { name: "할 일 정리하기" })).toBeVisible();
      await expect(page.getByRole("button", { name: "프로젝트 이어가기" })).toBeVisible();
      await expect(page.getByText(/보안 감사/)).toHaveCount(0);
      await expect(page.getByLabel("메시지", { exact: true })).toHaveAttribute(
        "placeholder",
        "홈에 프로젝트 진행 상황을 묻거나 다음 작업을 계획해 보세요…",
      );

      await (await openSidebarActions(page)).getByTestId("sidebar-language-toggle").click();
      await expect(page.getByText("How can I help?")).toBeVisible();
      await expect(page.getByLabel("Message", { exact: true })).toHaveAttribute(
        "placeholder",
        "Ask Home to check project progress, review status, or plan work…",
      );
      await expect(page.getByRole("button", { name: "Continue a project" })).toBeVisible();
    });
  } finally {
    await server.stop();
  }
});
