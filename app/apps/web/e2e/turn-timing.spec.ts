import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import {
  api,
  createSession,
  measureMatrix,
  openProject,
  startWorkAssistServer,
  stopWorkAssistServer,
  waitForReply,
} from "./support/work-assist";

const B6_SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/web-b6-screenshots",
);

function b6Shot(name: string) {
  mkdirSync(B6_SCREENSHOT_DIR, { recursive: true });
  return join(B6_SCREENSHOT_DIR, name);
}

test("a running turn shows its time limits and drops them when it ends", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
  mkdirSync(evidenceDir, { recursive: true });
  const server = await startWorkAssistServer();
  try {
    const projectId = await openProject(page, server);
    writeFileSync(server.holdFile, "");
    const held = await createSession(page, server, projectId, "slow turn");
    const timing = page.getByTestId("turn-timing");
    await measureMatrix(
      page,
      server,
      "turn-timing",
      async () => {
        await page.goto(`${server.url}/sessions/${held}`);
        await expect(timing).toContainText("제한 시간");
        return timing;
      },
      evidenceDir,
    );
    const served = await api(page, server, "GET", `/sessions/${held}/snapshot`);
    expect(served.turnTiming.startedAtSource).toBe("agent.turn.started");
    expect(served.turnTiming.isRunDoneTruth).toBe(false);
    rmSync(server.holdFile);
    await waitForReply(page, server, held);
    await expect(timing).toHaveCount(0);
  } finally {
    await stopWorkAssistServer(server);
  }
});

test("a server with the feature switched off is asked for turn timing only once", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startWorkAssistServer({ AFDESK_B_OFF: "1" });
  try {
    const projectId = await openProject(page, server);
    writeFileSync(server.holdFile, "");
    const held = await createSession(page, server, projectId, "slow turn");
    const reads: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes("snapshot?turns=1&countEarlier=false")) reads.push(req.url());
    });
    const served = await api(page, server, "GET", `/sessions/${held}/snapshot`);
    expect(served).not.toHaveProperty("turnTiming");
    await page.goto(`${server.url}/sessions/${held}`);
    await expect.poll(() => reads.length).toBe(1);
    await page.waitForTimeout(8_000);
    expect(reads).toHaveLength(1);
    await expect(page.getByTestId("turn-timing")).toHaveCount(0);
  } finally {
    await stopWorkAssistServer(server);
  }
});

test("#5075 real server shows non-retryable inline_media_budget_exceeded, full inline_media_omitted notice, and waiting tool progress label", async ({
  page,
}) => {
  test.setTimeout(150_000);
  let releaseFile = "";
  const pngB64 = Buffer.from([
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
  ]).toString("base64");

  const server = await startE2eServer({
    env: (base, env) => {
      const captureDir = join(base, "agy-capture");
      mkdirSync(captureDir, { recursive: true });
      releaseFile = join(base, "release-turn-3");
      const fakeCli = join(base, "fake-agy-5075");
      writeFileSync(
        fakeCli,
        `#!/usr/bin/python3
import json, os, sys, time

capture_dir = ${JSON.stringify(captureDir)}
release_file = ${JSON.stringify(releaseFile)}
state_file = os.path.join(capture_dir, "state.json")

def load_state():
    if os.path.exists(state_file):
        with open(state_file, "r", encoding="utf-8") as f:
            return json.load(f)
    return {"prompts": 0, "sessions": []}

def save_state(state):
    with open(state_file, "w", encoding="utf-8") as f:
        json.dump(state, f)

def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\\n")
    sys.stdout.flush()

session_id = None
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    mid = msg.get("id")
    method = msg.get("method")
    params = msg.get("params") or {}
    if method == "initialize":
        emit({
            "jsonrpc": "2.0",
            "id": mid,
            "result": {
                "protocolVersion": 1,
                "agentCapabilities": {
                    "loadSession": True,
                    "promptCapabilities": {"image": True},
                    "mcpCapabilities": {"http": True}
                }
            }
        })
    elif method == "session/new":
        state = load_state()
        idx = len(state["sessions"]) + 1
        session_id = f"agy-media-s{idx}"
        state["sessions"].append(session_id)
        save_state(state)
        emit({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": session_id}})
    elif method in ("session/load", "session/resume"):
        session_id = params.get("sessionId") or "agy-media-reused"
        emit({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": session_id}})
    elif method == "session/prompt":
        state = load_state()
        state["prompts"] += 1
        turn_no = state["prompts"]
        save_state(state)
        if turn_no == 1:
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "첫번째 답변"}
                    }
                }
            })
            emit({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
        elif turn_no == 2:
            emit({
                "jsonrpc": "2.0",
                "id": mid,
                "error": {
                    "code": -32000,
                    "message": "HTTP 429 RESOURCE_EXHAUSTED: Request Inline Media Budget Exceeded"
                }
            })
        else:
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "cmd-wait-5075",
                        "kind": "execute",
                        "status": "in_progress",
                        "title": "Run long verification command",
                        "rawInput": {"command": "sleep 60 --mode verify-5075"}
                    }
                }
            })
            deadline = time.monotonic() + 25.0
            while not os.path.exists(release_file) and time.monotonic() < deadline:
                time.sleep(0.05)
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "cmd-wait-5075",
                        "status": "completed",
                        "exitCode": 0
                    }
                }
            })
            emit({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "글 기록으로 이어진 답변"}
                    }
                }
            })
            emit({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
    elif method == "session/close":
        emit({"jsonrpc": "2.0", "id": mid, "result": {}})
        break
`,
        { mode: 0o755 },
      );
      const next: NodeJS.ProcessEnv = {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: fakeCli,
        AFDESK_TURN_PROGRESS_MS: "200",
      };
      delete next.AFDESK_AGY_PM_SANDBOX;
      return next;
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const reqApi = async <T>(method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers,
        data,
      });
      expect(res.status(), `${method} ${path}: ${await res.text()}`).toBeLessThan(300);
      return (await res.json()) as T;
    };

    await reqApi("POST", "/setup/complete", {});
    await reqApi("PATCH", "/settings", { appearance: { theme: "light", language: "ko" } });
    await reqApi("POST", "/provider-accounts", {
      id: "agy-5075-acct",
      providerKind: "agy",
      label: "AGY 5075",
      enabled: true,
      profileIsolation: "isolated_dir",
      profileDir: "profiles/agy-5075-acct",
    });

    const created = await reqApi<{ sessionId: string }>("POST", "/sessions", {
      provider: "agy",
      accountId: "agy-5075-acct",
      autonomy: "full",
      cwd: server.repo,
    });
    const sid = created.sessionId;

    await reqApi("POST", `/sessions/${encodeURIComponent(sid)}/messages`, {
      input: {
        text: "첫번째 글 기록",
        attachments: [
          {
            type: "image",
            name: "diagram.png",
            mediaType: "image/png",
            source: { type: "base64", data: pngB64 },
          },
        ],
      },
      clientMessageId: "e2e-5075-m1",
    });
    await expect
      .poll(
        async () =>
          (
            await reqApi<{ session: { status: string } }>(
              "GET",
              `/sessions/${encodeURIComponent(sid)}`,
            )
          ).session.status,
        { timeout: 30_000 },
      )
      .toBe("idle");

    await reqApi("POST", `/sessions/${encodeURIComponent(sid)}/messages`, {
      input: {
        text: "그림 더 보내기",
        attachments: [
          {
            type: "image",
            name: "diagram2.png",
            mediaType: "image/png",
            source: { type: "base64", data: pngB64 },
          },
        ],
      },
      clientMessageId: "e2e-5075-m2",
    });
    await expect
      .poll(
        async () =>
          (
            await reqApi<{ session: { status: string } }>(
              "GET",
              `/sessions/${encodeURIComponent(sid)}`,
            )
          ).session.status,
        { timeout: 30_000 },
      )
      .toBe("idle");

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`);

    const budgetError = page.getByTestId("inline-media-budget-error");
    await expect(budgetError).toBeVisible();
    await expect(budgetError).toHaveAttribute("data-retryable", "false");
    await expect(budgetError).toContainText("다시 시도 불가");
    await expect(budgetError.getByRole("button", { name: /다시 시도|Retry/ })).toHaveCount(0);
    await expect(page.getByText(/실패 · .*Request Inline Media Budget Exceeded/)).toHaveCount(0);
    await page.screenshot({
      path: b6Shot("5075-inline-media-budget-error-1280-light.png"),
      animations: "disabled",
    });
    await reqApi("PATCH", "/settings", { appearance: { theme: "dark", language: "ko" } });
    await page.evaluate(() => {
      document.documentElement.classList.add("dark");
      document.documentElement.style.colorScheme = "dark";
    });
    await page.screenshot({
      path: b6Shot("5075-inline-media-budget-error-1280-dark.png"),
      animations: "disabled",
    });
    await reqApi("PATCH", "/settings", { appearance: { theme: "light", language: "ko" } });
    await page.evaluate(() => {
      document.documentElement.classList.remove("dark");
      document.documentElement.style.colorScheme = "light";
    });

    await reqApi("POST", `/sessions/${encodeURIComponent(sid)}/messages`, {
      input: { text: "다음 글로 이어서" },
      clientMessageId: "e2e-5075-m3",
    });

    const notice = page.locator('[data-notice-code="inline_media_omitted"]');
    await expect(notice).toBeVisible({ timeout: 20_000 });
    await expect(notice).toContainText(
      "이전 그림 용량이 한도를 넘어, 이번 응답은 이전 그림을 빼고 글 기록만 넘겨 새 대화로 이어갑니다. 원래 그림 파일과 대화 기록은 그대로 남아 있습니다.",
    );
    await expect(notice).not.toContainText("inline_media_omitted");
    const noticeOverflow = await notice
      .locator("span")
      .first()
      .evaluate((el) => ({
        className: el.className,
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
      }));
    expect(noticeOverflow.className).not.toContain("truncate");
    expect(noticeOverflow.scrollWidth).toBeLessThanOrEqual(noticeOverflow.clientWidth + 1);

    const liveLabel = page.getByTestId("working-card-live-label");
    await expect(liveLabel).toBeVisible({ timeout: 20_000 });
    await expect(liveLabel).toContainText(/sleep 60|명령|verify-5075/, { timeout: 20_000 });

    await page.screenshot({
      path: b6Shot("5075-inline-media-and-progress-1280-light.png"),
      animations: "disabled",
    });

    await reqApi("PATCH", "/settings", { appearance: { theme: "dark", language: "ko" } });
    await page.evaluate(() => {
      document.documentElement.classList.add("dark");
      document.documentElement.style.colorScheme = "dark";
    });
    await page.screenshot({
      path: b6Shot("5075-inline-media-and-progress-1280-dark.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 320, height: 640 });
    await expect(notice).toBeVisible();
    await expect(budgetError).toBeVisible();
    const metrics = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    }));
    expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth);
    await page.screenshot({
      path: b6Shot("5075-inline-media-and-progress-320-dark.png"),
      animations: "disabled",
    });

    writeFileSync(releaseFile, "go");
    await expect
      .poll(
        async () =>
          (
            await reqApi<{ session: { status: string } }>(
              "GET",
              `/sessions/${encodeURIComponent(sid)}`,
            )
          ).session.status,
        { timeout: 30_000 },
      )
      .toBe("idle");
    await expect(page.getByText("글 기록으로 이어진 답변")).toBeVisible({ timeout: 15_000 });

    rmSync(releaseFile, { force: true });
    const botCreated = await reqApi<{ bot: { botId: string } }>("POST", "/bots", {
      name: "room-progress-5075",
      role: "assistant",
      provider: "agy",
      accountId: "agy-5075-acct",
      writeMode: "workspace_write",
    });
    const roomBotId = botCreated.bot.botId;
    const roomCreated = await reqApi<{ roomId?: string; room?: { roomId: string } }>(
      "POST",
      "/bots/rooms",
      {
        title: "Room 5075 Progress",
        memberBotIds: [roomBotId],
      },
    );
    const roomId = roomCreated.roomId ?? roomCreated.room?.roomId ?? "";
    expect(roomId).toBeTruthy();
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/bots?room=${encodeURIComponent(roomId)}`);
    await reqApi("POST", `/bots/rooms/${encodeURIComponent(roomId)}/messages`, {
      content: "방 진행 라벨 확인",
      replyTarget: { mode: "bot", botId: roomBotId },
    });
    const roomWorking = page.getByTestId("room-working-panel");
    await expect(roomWorking).toBeVisible({ timeout: 20_000 });
    const roomLiveLabel = roomWorking.getByTestId("working-card-live-label");
    await expect(roomLiveLabel).toBeVisible({ timeout: 20_000 });
    await expect(roomLiveLabel).toContainText(/sleep 60|명령|verify-5075/, { timeout: 20_000 });
    await page.screenshot({
      path: b6Shot("5075-room-progress-label-1280-dark.png"),
      animations: "disabled",
    });
    writeFileSync(releaseFile, "go");
    await expect(roomWorking).toHaveCount(0, { timeout: 20_000 });
  } finally {
    if (releaseFile) writeFileSync(releaseFile, "go");
    await server.stop();
  }
});
