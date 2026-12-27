import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

const EXPRESS_CHOICE_TITLE = "배포 전략 선택";
const EXPRESS_CHOICE_WARNING = "주의: 프로덕션 트래픽에 즉시 반영됩니다.";

const EXPRESS_CHOICE_REPLY = [
  "후보를 정리했습니다.",
  "```rust",
  'let fenced_example = "<a2ui>root = Card(Text(\\"코드 안\\"))</a2ui>";',
  "```",
  "<a2ui>",
  '$/selected = ""',
  "root = Card(Column([",
  `  Text("${EXPRESS_CHOICE_TITLE}", "h2"),`,
  `  Text("${EXPRESS_CHOICE_WARNING}"),`,
  "  ChoicePicker([",
  '    { id: "canary", label: "카나리 배포" },',
  '    { id: "bluegreen", label: "블루그린 배포" }',
  "  ], $/selected),",
  '  Button(Text("계속"), action=Event("choice.submit", { selected: $/selected }))',
  "]))",
  "</a2ui>",
  "선택 후 진행합니다.",
].join("\n");

const EXPRESS_FORM_REPLY = [
  "배포 정보를 입력해 주세요.",
  "<a2ui>",
  '$/env = ""',
  "root = Card(Column([",
  '  Text("배포 정보 입력"),',
  '  TextField("대상 환경", $/env),',
  '  Button(Text("보내기"), action=Event("form.submit"))',
  "]))",
  "</a2ui>",
].join("\n");

const EXPRESS_REJECTED_REPLY = [
  "거부 테스트 시작",
  "<a2ui>",
  'root = Card(Modal(Text("blocked")))',
  "</a2ui>",
  "<a2ui-json>",
  '{"kind":"choice_list","title":"bypass","content":{"options":[{"id":"a","title":"A"}]}}',
  "</a2ui-json>",
  "거부 테스트 끝",
].join("\n");

function writeExpressProviderBin(base: string): string {
  const scriptPath = join(base, "a2ui-express-provider.mjs");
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

let text;
if (input.includes("EXPRESS_REJECT_MARKER")) {
  text = ${JSON.stringify(EXPRESS_REJECTED_REPLY)};
} else if (input.includes("EXPRESS_FORM_MARKER")) {
  text = ${JSON.stringify(EXPRESS_FORM_REPLY)};
} else if (input.includes("staging-e2e")) {
  text = "ACK_EXPRESS_FORM_SUBMITTED";
} else if (input.includes("카나리 배포")) {
  text = "ACK_EXPRESS_CHOICE_SUBMITTED";
} else {
  text = ${JSON.stringify(EXPRESS_CHOICE_REPLY)};
}

if (args.includes("exec")) {
  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-express-thread" }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text } }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");
} else {
  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-express-session", result: text }) + "\\n");
}
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(base, "a2ui-express-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

function makeApi(page: Page) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async <T>(method: string, path: string, data?: unknown): Promise<T> => {
    const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
    expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as T;
  };
}

test.describe("A2UI Express session renderer on a real server (#1201)", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (base, e2eEnv) => ({
        ...e2eEnv,
        AFDESK_TEST: "1",
        AFDESK_TEST_PROVIDER_BIN: writeExpressProviderBin(base),
      }),
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("active Express ChoicePicker and Form separate display from explicit submit and replay read-only after reload", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    const choiceSession = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Express choice e2e",
      input: { text: "EXPRESS_CHOICE_MARKER" },
    });
    expect(choiceSession.status).toBe("started");

    let choiceMessagePosts = 0;
    const choiceMessagesPath = `/api/sessions/${choiceSession.sessionId}/messages`;
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url().includes(choiceMessagesPath)) {
        choiceMessagePosts += 1;
      }
    });

    await page.goto(`${server.url}/sessions/${choiceSession.sessionId}`);
    const choiceCard = page.getByTestId("session-inline-decision").first();
    await expect(choiceCard).toBeVisible({ timeout: 30_000 });

    await expect(choiceCard.getByText(EXPRESS_CHOICE_TITLE)).toBeVisible();
    await expect(choiceCard.getByText(EXPRESS_CHOICE_WARNING)).toBeVisible();
    const initialCardText = (await choiceCard.textContent()) ?? "";
    expect(initialCardText.indexOf(EXPRESS_CHOICE_TITLE)).toBeGreaterThanOrEqual(0);
    expect(initialCardText.indexOf(EXPRESS_CHOICE_WARNING)).toBeGreaterThan(
      initialCardText.indexOf(EXPRESS_CHOICE_TITLE),
    );
    await expect(choiceCard.getByRole("button", { name: /카나리 배포/ })).toBeVisible();
    await expect(choiceCard.getByRole("button", { name: /블루그린 배포/ })).toBeVisible();
    await expect(page.getByText("후보를 정리했습니다.")).toBeVisible();
    await expect(page.getByText("선택 후 진행합니다.")).toBeVisible();
    await expect(page.getByText("let fenced_example =")).toBeVisible();

    const bodyText = (await page.locator("main").textContent()) ?? "";
    expect(bodyText).not.toContain("ChoicePicker(");
    expect(bodyText).not.toContain("$/selected");

    const confirmBtn = choiceCard.getByRole("button", { name: "계속", exact: true });
    await expect(confirmBtn).toBeDisabled();

    await choiceCard.getByRole("button", { name: /블루그린 배포/ }).click();
    await choiceCard.getByRole("button", { name: /카나리 배포/ }).click();
    await expect(choiceCard.getByRole("button", { name: /카나리 배포/ })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(confirmBtn).toBeEnabled();
    expect(choiceMessagePosts).toBe(0);

    await confirmBtn.click();
    await expect(page.getByText("ACK_EXPRESS_CHOICE_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    expect(choiceMessagePosts).toBe(1);

    const choiceFrame = choiceCard.locator('[data-slot="genui-frame"]');
    await expect(choiceFrame).toHaveAttribute("data-readonly", "true");
    await expect(choiceCard.getByText(EXPRESS_CHOICE_TITLE)).toBeVisible();
    await expect(choiceCard.getByText(EXPRESS_CHOICE_WARNING)).toBeVisible();
    const submittedCardText = (await choiceCard.textContent()) ?? "";
    expect(submittedCardText.indexOf(EXPRESS_CHOICE_WARNING)).toBeGreaterThan(
      submittedCardText.indexOf(EXPRESS_CHOICE_TITLE),
    );
    await expect(choiceCard.getByRole("button", { name: /카나리 배포/ })).toBeDisabled();
    await expect(confirmBtn).toBeDisabled();

    await page.reload();
    await expect(page.getByText("ACK_EXPRESS_CHOICE_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    const reloadedCard = page.getByTestId("session-inline-decision").first();
    await expect(reloadedCard.locator('[data-slot="genui-frame"]')).toHaveAttribute(
      "data-readonly",
      "true",
    );
    await expect(reloadedCard.getByText(EXPRESS_CHOICE_TITLE)).toBeVisible();
    await expect(reloadedCard.getByText(EXPRESS_CHOICE_WARNING)).toBeVisible();
    const reloadedCardText = (await reloadedCard.textContent()) ?? "";
    expect(reloadedCardText.indexOf(EXPRESS_CHOICE_WARNING)).toBeGreaterThan(
      reloadedCardText.indexOf(EXPRESS_CHOICE_TITLE),
    );
    await expect(reloadedCard.getByRole("button", { name: /카나리 배포/ })).toBeDisabled();
    await expect(reloadedCard.getByRole("button", { name: "계속", exact: true })).toBeDisabled();
    expect(choiceMessagePosts).toBe(1);

    const formSession = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Express form e2e",
      input: { text: "EXPRESS_FORM_MARKER" },
    });
    expect(formSession.status).toBe("started");

    let formMessagePosts = 0;
    const formMessagesPath = `/api/sessions/${formSession.sessionId}/messages`;
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url().includes(formMessagesPath)) {
        formMessagePosts += 1;
      }
    });

    await page.goto(`${server.url}/sessions/${formSession.sessionId}`);
    const formCard = page.getByTestId("session-inline-decision").first();
    await expect(formCard).toBeVisible({ timeout: 30_000 });
    const envInput = formCard.getByRole("textbox");
    const submitBtn = formCard.getByRole("button", { name: "보내기", exact: true });
    await envInput.fill("staging-e2e");
    expect(formMessagePosts).toBe(0);

    await submitBtn.click();
    await expect(page.getByText("ACK_EXPRESS_FORM_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    expect(formMessagePosts).toBe(1);

    await page.reload();
    await expect(page.getByText("ACK_EXPRESS_FORM_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    const reloadedFormCard = page.getByTestId("session-inline-decision").first();
    await expect(reloadedFormCard.locator('[data-slot="genui-frame"]')).toHaveAttribute(
      "data-readonly",
      "true",
    );
    await expect(reloadedFormCard.getByRole("textbox")).toBeDisabled();
    await expect(
      reloadedFormCard.getByRole("button", { name: "보내기", exact: true }),
    ).toBeDisabled();
    expect(formMessagePosts).toBe(1);

    expect(pageErrors).toEqual([]);
  });

  test("revoked-permission and unauthorized states execute 0 writes and rejected Express keeps no controls", async ({
    browser,
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    const activeSession = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Express revoked permission e2e",
      input: { text: "EXPRESS_CHOICE_MARKER" },
    });
    expect(activeSession.status).toBe("started");

    await page.goto(`${server.url}/sessions/${activeSession.sessionId}`);
    const card = page.getByTestId("session-inline-decision").first();
    await expect(card).toBeVisible({ timeout: 30_000 });

    let revokedMessagePosts = 0;
    const revokedMessagesPath = `/api/sessions/${activeSession.sessionId}/messages`;
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url().includes(revokedMessagesPath)) {
        revokedMessagePosts += 1;
      }
    });

    await api("POST", `/sessions/${activeSession.sessionId}/archive`, {});
    await page.reload();
    const archivedCard = page.getByTestId("session-inline-decision").first();
    await expect(archivedCard).toBeVisible({ timeout: 30_000 });
    await expect(archivedCard.locator('[data-slot="genui-frame"]')).toHaveAttribute(
      "data-readonly",
      "true",
    );
    await expect(archivedCard.getByRole("button", { name: /카나리 배포/ })).toBeDisabled();
    await expect(archivedCard.getByRole("button", { name: "계속", exact: true })).toBeDisabled();
    expect(revokedMessagePosts).toBe(0);

    const unauthContext = await browser.newContext();
    const unauthPage = await unauthContext.newPage();
    let unauthPosts = 0;
    unauthPage.on("request", (req) => {
      if (req.method() === "POST" && req.url().includes("/api/sessions/")) {
        unauthPosts += 1;
      }
    });
    await unauthPage.goto(`${server.url}/sessions/${activeSession.sessionId}`);
    await expect(unauthPage.getByTestId("session-inline-decision")).toHaveCount(0);
    expect(unauthPosts).toBe(0);
    await unauthContext.close();

    const rejectedSession = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Express rejected e2e",
      input: { text: "EXPRESS_REJECT_MARKER" },
    });
    expect(rejectedSession.status).toBe("started");

    await page.goto(`${server.url}/sessions/${rejectedSession.sessionId}`);
    await expect(page.getByText("거부 테스트 끝")).toBeVisible({ timeout: 30_000 });
    const rejected = page.getByTestId("session-inline-decision");
    await expect(rejected.locator('[data-slot="a2ui-refused"]')).toHaveText(
      "보여 줄 수 없는 카드예요",
    );
    await expect(rejected.locator("button, input")).toHaveCount(0);

    const rejectedSnap = await api<{
      items?: { item?: { kind?: string; genuiBlocks?: unknown[] } }[];
    }>("GET", `/sessions/${rejectedSession.sessionId}`);
    const rejectedAssistant = (rejectedSnap.items ?? []).find(
      (entry) => entry.item?.kind === "assistant_message",
    );
    expect(
      (rejectedAssistant?.item?.genuiBlocks ?? []).map(
        (entry) => (entry as { block: { kind?: string } }).block.kind,
      ),
    ).toEqual(["fallback", "fallback"]);

    expect(pageErrors).toEqual([]);
  });
});
