import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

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

const REPLY_TEXT = `두 안 중 하나를 골라 주세요.\n\`\`\`a2ui\n${JSON.stringify(DECISION)}\n\`\`\``;

function writeDecisionProviderBin(base: string): string {
  const scriptPath = join(base, "decision-card-provider.mjs");
  const script = `
import { readFileSync } from "node:fs";

const args = process.argv.slice(2);
const stdinText = (() => {
  try {
    return readFileSync(0, "utf8");
  } catch {
    return "";
  }
})();
const input = args.join(" ") + "\\n" + stdinText;
const text = input.includes("안 A") ? "ACK_PICKED" : ${JSON.stringify(REPLY_TEXT)};
if (args.includes("exec")) {
  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-dc-thread" }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text } }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");
} else {
  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-dc-session", result: text }) + "\\n");
}
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(base, "decision-card-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

test.describe("session decision card on a real server", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (base, e2eEnv) => ({
        ...e2eEnv,
        AFDESK_TEST: "1",
        AFDESK_TEST_PROVIDER_BIN: writeDecisionProviderBin(base),
      }),
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("a session reply carrying a decision block renders as a core-normalized card and a pick is sent as the next message", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async <T>(method: string, path: string, data?: unknown): Promise<T> => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return (await res.json()) as T;
    };

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Decision card e2e",
      input: { text: "결정 카드 요청" },
    });
    expect(started.status).toBe("started");

    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    const card = page.getByTestId("session-inline-decision");
    await expect(card).toBeVisible({ timeout: 30_000 });

    await expect(card.getByText("안 A", { exact: true }).first()).toBeVisible();
    await expect(card.getByText("안 B", { exact: true }).first()).toBeVisible();
    await expect(card.getByText("영향 범위: README 첫 줄")).toBeVisible();
    await expect(card.getByText("README.md:1")).toBeVisible();
    await expect(card).toContainText("에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인");

    const unverified = card.locator('[data-slot="decision-unverified"]');
    await expect(unverified).toContainText("[미확인]");
    await expect(unverified).toContainText("없는 파일 근거");
    await expect(unverified).toContainText("(파일 없음)");

    const confirm = card.getByRole("button", { name: "선택", exact: true });
    await expect(confirm).toBeDisabled();
    await card.getByRole("button", { name: /안 A/ }).click();
    await expect(confirm).toBeEnabled();
    await confirm.click();

    await expect(page.getByText("ACK_PICKED")).toBeVisible({ timeout: 30_000 });
    await expect(card.getByRole("button", { name: /안 A/ })).toBeDisabled();
    expect(pageErrors).toEqual([]);
  });
});
