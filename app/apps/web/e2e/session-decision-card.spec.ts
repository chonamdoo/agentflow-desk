import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function projectId(page: Page): Promise<string> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

const DECISION = {
  kind: "choice_list",
  title: "적용 방식",
  content: {
    options: [
      {
        id: "a",
        title: "안 A",
        impact: [
          {
            text: "README 첫 줄",
            evidence: [{ kind: "file_line", path: "README.md", line: 1 }],
          },
        ],
        pros: [
          {
            text: "없는 파일 근거",
            evidence: [{ kind: "file_line", path: "src/missing-e2e.rs", line: 1 }],
          },
        ],
      },
      { id: "b", title: "안 B", subtitle: "변경 없음" },
    ],
  },
};

const PROMPT = `두 안 중 하나를 골라 주세요.\n\`\`\`a2ui\n${JSON.stringify(DECISION)}\n\`\`\``;

test("a session reply carrying a decision block renders as a core-normalized card and a pick is sent as the next message", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await api(page, "PATCH", "/settings", {
    providers: { orchestrator: { provider: "fake" }, pm: { provider: "fake" } },
  });
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: await projectId(page),
    provider: "fake",
    purpose: "Decision card e2e",
    input: { text: PROMPT },
  });
  expect(started.status).toBe("started");

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${started.sessionId}`);
  const card = page.getByTestId("session-inline-decision");
  await expect(card).toBeVisible({ timeout: 30_000 });

  await expect(card.getByText("안 A")).toBeVisible();
  await expect(card.getByText("안 B")).toBeVisible();
  await expect(card.getByText("영향 범위: README 첫 줄")).toBeVisible();

  const unverified = card.locator('[data-slot="decision-unverified"]');
  await expect(unverified).toContainText("[미확인]");
  await expect(unverified).toContainText("없는 파일 근거");
  await expect(unverified).toContainText("(파일 없음)");
  await expect(card.getByText("장점: 없는 파일 근거")).toBeVisible();

  const confirm = card.getByRole("button", { name: "선택", exact: true });
  await expect(confirm).toBeDisabled();
  await card.getByRole("button", { name: /안 A/ }).click();
  await expect(confirm).toBeEnabled();
  await confirm.click();

  await expect(page.getByText("Echo: 안 A", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(card.getByRole("button", { name: /안 A/ })).toBeDisabled();
  expect(pageErrors).toEqual([]);
});
