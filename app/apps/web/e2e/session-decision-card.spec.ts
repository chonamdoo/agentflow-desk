import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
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

const CHECKLIST = {
  kind: "form",
  title: "준비한 것",
  fields: [
    { id: "place", label: "장소 예약", type: "checkbox", defaultValue: true },
    { id: "notice", label: "안내문", type: "checkbox" },
    { id: "food", label: "다과", type: "checkbox" },
    { id: "count", label: "몇 명이 오나요", placeholder: "예: 12명" },
  ],
};

const EXPRESS_CHOICE = `<a2ui>
$/selected = ""
root = Card(Column([Text("배포 전략 선택", "h2"), ChoicePicker([{ id: "canary", label: "카나리 배포" }, { id: "bluegreen", label: "블루그린 배포" }], $/selected), Button(Text("계속"), action=Event("choice.submit", { selected: $/selected }))]))
</a2ui>`;

const CONV_REF_DECISION = {
  kind: "choice_list",
  title: "예산 반영 방식",
  content: {
    options: [
      {
        id: "opt-valid",
        title: "예산 제한 적용",
        pros: [
          {
            text: "소유자 예산 발언 인용",
            evidence: [{ kind: "conversation_ref", quote: "월 5만원을 넘으면 안 돼요" }],
          },
        ],
        cons: [
          {
            text: "위조된 예산 상한 인용",
            evidence: [{ kind: "conversation_ref", quote: "월 50만원까지 써도 돼요" }],
          },
        ],
      },
      { id: "opt-keep", title: "기존 유지", subtitle: "변경 없음" },
    ],
  },
};

const ROOM_CONV_REF_PROPOSAL = {
  reason: "예산 반영 제안",
  prompt: "옵션을 고르세요",
  options: [
    {
      optionId: "opt-1",
      actionKind: "save_research_artifact",
      label: "옵션 A",
      params: { title: "예산 검토", content: "# 예산 검토" },
      pros: [
        {
          text: "소유자 예산 발언 준수",
          evidence: [{ kind: "conversation_ref", quote: "월 5만원을 넘으면 안 돼요" }],
        },
      ],
    },
    {
      optionId: "opt-2",
      actionKind: "dismiss",
      label: "옵션 B",
    },
  ],
  recommendation: {
    optionId: "opt-1",
    reason: "대화 인용 근거에 부합합니다",
    evidence: [{ kind: "conversation_ref", quote: "월 5만원을 넘으면 안 돼요" }],
  },
};

const REPLY_TEXT = `두 안 중 하나를 골라 주세요.\n\`\`\`a2ui\n${JSON.stringify(DECISION)}\n\`\`\``;
const CONV_REF_REPLY_TEXT = `예산 제약을 확인해 선택지를 정리했습니다.\n\`\`\`a2ui\n${JSON.stringify(CONV_REF_DECISION)}\n\`\`\``;
const ROOM_CONV_REF_REPLY_TEXT = "예산 제약을 반영해 옵션을 제안합니다.";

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

function parseAfdeskMcp() {
  for (let i = 0; i < args.length - 1; i += 1) {
    if (args[i] !== "--mcp-config") continue;
    const raw = args[i + 1];
    let parsed;
    try {
      parsed = JSON.parse(raw.startsWith("{") ? raw : readFileSync(raw, "utf8"));
    } catch (err) {
      if (raw.includes("afdesk")) {
        throw new Error(\`failed to parse --mcp-config for afdesk: \${err instanceof Error ? err.message : String(err)}\`);
      }
      continue;
    }
    const srv = parsed?.mcpServers?.afdesk;
    if (srv?.url) {
      const target = new URL(srv.url);
      if (target.protocol !== "http:" || (target.hostname !== "127.0.0.1" && target.hostname !== "localhost")) {
        throw new Error(\`refusing non-loopback afdesk MCP url: \${srv.url}\`);
      }
      const headers = {};
      for (const [k, v] of Object.entries(srv.headers ?? {})) {
        headers[k] = String(v).replace(/\\$\\{([A-Za-z0-9_]+)\\}/g, (_, name) => process.env[name] ?? "");
      }
      return { url: target.toString(), headers };
    }
  }
  return null;
}

async function callMcpTool(srv, id, name, toolArgs) {
  const res = await fetch(srv.url, {
    method: "POST",
    headers: { "content-type": "application/json", ...srv.headers },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id,
      method: "tools/call",
      params: { name, arguments: toolArgs },
    }),
  });
  if (!res.ok) {
    throw new Error(\`MCP \${name} HTTP \${res.status}: \${await res.text()}\`);
  }
  const body = await res.json();
  if (body.error || body.result?.isError) {
    throw new Error(\`MCP \${name} failed: \${JSON.stringify(body)}\`);
  }
  return body;
}

let text;
if (input.includes("skeptical refuter stance")) {
  const match = input.match(/conv:verified:[^\\s"\\\\]+/);
  const convRef = match ? match[0] : "";
  const vote = {
    optionId: "opt-2",
    reason: "2차 의견으로 옵션 B를 제안합니다",
    evidenceRefs: convRef ? [convRef] : [],
  };
  const afdesk = parseAfdeskMcp();
  if (afdesk) {
    await callMcpTool(afdesk, 1, "submit_triangulation_vote", vote);
    text = "2차 의견을 제출했습니다.";
  } else {
    text = "<triangulation_vote>" + JSON.stringify(vote) + "</triangulation_vote>";
  }
} else if (input.includes("ROOM_CONV_REF_TRI_MARKER")) {
  const afdesk = parseAfdeskMcp();
  if (!afdesk) {
    throw new Error("missing --mcp-config afdesk server for room turn");
  }
  await callMcpTool(afdesk, 1, "propose_next_actions", ${JSON.stringify(ROOM_CONV_REF_PROPOSAL)});
  text = ${JSON.stringify(ROOM_CONV_REF_REPLY_TEXT)};
} else if (input.includes("장소 예약: 예")) {
  text = "ACK_CHECKED";
} else if (input.includes("배포 카드 요청")) {
  text = ${JSON.stringify(`골라 주세요.\n\n${EXPRESS_CHOICE}\n`)};
} else if (input.includes("준비 카드 요청")) {
  text = ${JSON.stringify(`알려 주세요.\n\n\`\`\`a2ui\n${JSON.stringify(CHECKLIST)}\n\`\`\`\n`)};
} else if (input.includes("안 A")) {
  text = "ACK_PICKED";
} else if (input.includes("이번 분기 예산은 월 5만원을 넘으면 안 돼요")) {
  text = ${JSON.stringify(CONV_REF_REPLY_TEXT)};
} else {
  text = ${JSON.stringify(REPLY_TEXT)};
}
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

function makeApi(page: Page) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async <T>(method: string, path: string, data?: unknown): Promise<T> => {
    const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
    expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as T;
  };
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
    const api = makeApi(page);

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

    await card.getByRole("button", { name: "직접 쓸게요" }).click();
    await expect(page.getByRole("main").getByRole("combobox")).toBeFocused();

    const confirm = card.getByRole("button", { name: "선택", exact: true });
    await expect(confirm).toBeDisabled();
    await card.getByRole("button", { name: /안 A/ }).click();
    await expect(confirm).toBeEnabled();
    await confirm.click();

    await expect(page.getByText("ACK_PICKED")).toBeVisible({ timeout: 30_000 });
    await expect(card.getByRole("button", { name: /안 A/ })).toBeDisabled();
    expect(pageErrors).toEqual([]);
  });

  test("a checklist card is ticked with check boxes and sent as yes or no", async ({
    page,
  }, info) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await api<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Checklist card e2e",
      input: { text: "준비 카드 요청" },
    });
    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    const card = page.getByTestId("session-inline-decision");
    await expect(card.getByRole("checkbox", { name: "장소 예약" })).toBeChecked();
    await expect(card.getByRole("checkbox", { name: "다과" })).not.toBeChecked();
    await card.getByText("안내문", { exact: true }).click();
    await expect(card.getByRole("checkbox", { name: "안내문" })).toBeChecked();
    await expect(card.getByRole("checkbox", { name: "안내문" })).toHaveCSS("width", "20px");
    await expect(card.getByRole("checkbox", { name: "안내문" })).toHaveCSS("height", "20px");
    await card.getByRole("textbox").fill("12명");
    await page.screenshot({ path: info.outputPath("checklist.png") });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: info.outputPath("checklist-narrow.png") });
    await card.getByRole("button", { name: "보내기", exact: true }).click();
    await expect(page.getByText("ACK_CHECKED")).toBeVisible({ timeout: 30_000 });
    const sent = JSON.stringify(await api("GET", `/sessions/${started.sessionId}`));
    expect(sent).toContain("장소 예약: 예\\n안내문: 예\\n다과: 아니요\\n몇 명이 오나요: 12명");
    await expect(card.getByRole("checkbox", { name: "다과" })).toBeDisabled();
    expect(pageErrors).toEqual([]);
  });

  test("a choice card written in Express can be answered in the chat box instead", async ({
    page,
  }) => {
    const api = makeApi(page);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await api<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Express choice card e2e",
      input: { text: "배포 카드 요청" },
    });
    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    const card = page.getByTestId("session-inline-decision");
    await expect(card.getByRole("button", { name: "카나리 배포" })).toBeVisible();
    await card.getByRole("button", { name: "직접 쓸게요" }).click();
    await expect(page.getByRole("main").getByRole("combobox")).toBeFocused();
  });

  test("session conversation_ref populates host messageId, rejects forged quotes, and renders quote chips and suffix", async ({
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
    const started = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      purpose: "Conversation ref decision card e2e",
      input: { text: "이번 분기 예산은 월 5만원을 넘으면 안 돼요" },
    });
    expect(started.status).toBe("started");

    await page.goto(`${server.url}/sessions/${started.sessionId}`);
    const card = page.getByTestId("session-inline-decision");
    await expect(card).toBeVisible({ timeout: 30_000 });

    const sessionSnap = await api<{
      items?: {
        item?: {
          id?: string;
          kind?: string;
          genuiBlocks?: {
            block?: {
              content?: {
                options?: {
                  pros?: {
                    evidence?: { kind?: string; messageId?: string; quote?: string }[];
                  }[];
                }[];
                unverified?: { text?: string; origin?: string; code?: string }[];
              };
            };
          }[];
        };
      }[];
    }>("GET", `/sessions/${started.sessionId}`);
    const items = (sessionSnap.items ?? []).map((entry) => entry.item);
    const userItem = items.find((item) => item?.kind === "user_message");
    expect(userItem?.id).toBeTruthy();
    const assistantItem = items.find((item) => item?.kind === "assistant_message");
    const blockContent = assistantItem?.genuiBlocks?.[0]?.block?.content;
    const validEvidence = blockContent?.options?.[0]?.pros?.[0]?.evidence?.[0];
    expect(validEvidence?.kind).toBe("conversation_ref");
    expect(validEvidence?.quote).toBe("월 5만원을 넘으면 안 돼요");
    expect(validEvidence?.messageId).toBe(userItem?.id);
    expect(
      blockContent?.unverified?.some(
        (entry) => entry.code === "quote_not_found" && entry.origin === "host",
      ),
    ).toBe(true);

    await expect(card.getByText("대화", { exact: true })).toBeVisible();
    await expect(card.getByText("“월 5만원을 넘으면 안 돼요”")).toBeVisible();
    await expect(card).toContainText("에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인");

    const unverified = card.locator('[data-slot="decision-unverified"]');
    await expect(unverified).toContainText("[미확인]");
    await expect(unverified).toContainText("위조된 예산 상한 인용");
    await expect(unverified).toContainText("(대화에 없음)");
    const cardText = (await card.textContent()) ?? "";
    expect(cardText).not.toContain(userItem?.id ?? "");
    expect(cardText).not.toContain("월 50만원까지 써도 돼요");
    expect(pageErrors).toEqual([]);
  });

  test("room decision card triangulation renders conv: vote refs as 대화 인용 without exposing raw conv: strings", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});

    const accountRes = await api<{ account: { id: string } }>("POST", "/provider-accounts", {
      id: "acc-convref-tri-claude",
      providerKind: "claude",
      label: "Claude ConvRef Tri E2E",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: "profiles/acc-convref-tri-claude",
      enabled: true,
    });
    const accountId = accountRes.account.id;

    const botRes = await api<{ bot: { botId: string } }>("POST", "/bots", {
      displayName: "ConvRef Tri Bot",
      slug: "convref-tri-bot",
      role: "architect",
      agentHarness: "claude",
      accountId,
    });
    const botId = botRes.bot.botId;
    expect(botId).toBeTruthy();

    const roomRes = await api<{ roomId: string }>("POST", "/bots/rooms", {
      name: "대화 인용 교차 확인 룸",
      mode: "coordinator",
      coordinatorBotId: botId,
      memberBotIds: [botId],
    });
    const roomId = roomRes.roomId;
    expect(roomId).toBeTruthy();

    await api("POST", `/bots/rooms/${encodeURIComponent(roomId)}/messages`, {
      content: "ROOM_CONV_REF_TRI_MARKER 이번 분기 예산은 월 5만원을 넘으면 안 돼요",
    });

    let cardId = "";
    await expect
      .poll(
        async () => {
          const roomSnap = await api<{
            ownerCards?: { cardId: string }[];
          }>("GET", `/bots/rooms/${encodeURIComponent(roomId)}`);
          const card = roomSnap.ownerCards?.[0];
          if (!card?.cardId) return "";
          cardId = card.cardId;
          return cardId;
        },
        { timeout: 30_000 },
      )
      .not.toBe("");

    const triRes = await api<{
      triangulation?: {
        outcome?: string;
        votes?: { source?: string; evidenceRefs?: string[] }[];
      };
    }>(
      "POST",
      `/bots/rooms/${encodeURIComponent(roomId)}/cards/${encodeURIComponent(cardId)}/triangulate`,
      {},
    );
    expect(triRes.triangulation?.outcome).toBe("split");
    expect(triRes.triangulation?.votes?.length).toBe(2);
    const rawConvIds: string[] = [];
    for (const vote of triRes.triangulation?.votes ?? []) {
      const convRefs = (vote.evidenceRefs ?? []).filter((ref) => ref.startsWith("conv:verified:"));
      expect(convRefs.length).toBeGreaterThan(0);
      for (const ref of convRefs) {
        const msgId = ref.slice("conv:verified:".length);
        expect(msgId).toBeTruthy();
        rawConvIds.push(msgId);
      }
    }

    await page.goto(`${server.url}/bots?room=${encodeURIComponent(roomId)}`);
    const cardEv = page.getByTestId(`room-owner-card-evidence-${cardId}`);
    await expect(cardEv).toBeVisible({ timeout: 30_000 });
    await expect(cardEv).toContainText("에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인");

    const tri = cardEv.locator('[data-slot="decision-triangulation"]');
    await expect(tri).toBeVisible();
    await expect(tri).toContainText("갈림");
    await expect(tri.getByText("대화 인용", { exact: true })).toHaveCount(2);
    const triText = (await tri.textContent()) ?? "";
    expect(triText).not.toContain("conv:");
    const cardText = (await cardEv.textContent()) ?? "";
    expect(cardText).not.toContain("conv:");
    for (const msgId of rawConvIds) {
      expect(triText).not.toContain(msgId);
      expect(cardText).not.toContain(msgId);
    }
    expect(pageErrors).toEqual([]);
  });
});
