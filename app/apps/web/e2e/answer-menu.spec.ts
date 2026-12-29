import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue, readComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

const SCRIPTED_CLI = `#!/bin/sh
case "$1" in
  --version) echo '2.1.353 (Claude Code)'; exit 0 ;;
  auth) echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","email":"owner@example.invalid","orgId":"org-e2e"}'; exit 0 ;;
esac
case " $* " in
  *" -p "*)
    printf '%s\\n---\\n' "$*" >> "\${0%/*}/calls"
    while IFS= read -r line || [ -n "$line" ]; do printf '%s\\n' "$line" >> "\${0%/*}/calls"; done
    echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"정원에서 신청한 사람 수를 빼요."}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"정원에서 신청한 사람 수를 빼요."}' ;;
esac
`;

test("an answer can be quoted or asked about on the side while the chat stays as it was", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  page.setDefaultTimeout(15_000);
  let bin = "";
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      bin = join(base, "scripted-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), SCRIPTED_CLI, { mode: 0o755 });
      writeFileSync(join(base, "af-state", "cost.json"), JSON.stringify({ usd: 0 }));
      return {
        ...env,
        AFDESK_ISOLATED_BIN_DIR: bin,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
      };
    },
  });
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { session } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "남은 자리",
      workKey: "task:seats",
    });
    const turnCount = async (id: string) => (await api("GET", `/sessions/${id}`)).turns.length;
    const sideChats = async () =>
      (await api("GET", "/snapshot")).sessions.filter(
        (s: { forkedFrom?: { kind?: string } }) => s.forkedFrom?.kind === "side_chat",
      );

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${session.id}`);
    const main = page.getByRole("main");
    const box = main.getByRole("combobox", { name: "메시지" });
    await main.getByRole("button", { name: "입력 도구" }).click();
    const early = page.getByRole("menuitem", { name: /잠깐 물어보기/ });
    await expect(early).toBeDisabled();
    await expect(early).toContainText("첫 답변을 받은 뒤에");
    await page.keyboard.press("Escape");

    await box.fill("남은 자리는 어떻게 계산해?");
    await main.getByRole("button", { name: "전송", exact: true }).click();
    const reply = main.getByText("정원에서 신청한 사람 수를 빼요.", { exact: true });
    await expect(reply).toBeVisible();
    await expect(main.locator('[data-part="msg"][data-sender="user"]').first()).toBeVisible();
    await expect(main.locator('[data-part="msg"][data-sender="assistant"]').first()).toBeVisible();
    await expect(main.locator('[data-part="input"]').first()).toBeVisible();
    await expect.poll(async () => turnCount(session.id)).toBe(1);

    await reply.hover();
    await main.getByRole("button", { name: "답변 더 보기" }).click();
    await page.screenshot({ path: info.outputPath("answer-menu.png") });
    await page.getByRole("menuitem", { name: "이 답변으로 이어 묻기" }).click();
    await expectComposerValue(box, "> 정원에서 신청한 사람 수를 빼요.\n\n");
    await expect(box).toBeFocused();
    expect(await turnCount(session.id)).toBe(1);

    await reply.hover();
    await main.getByRole("button", { name: "답변 더 보기" }).click();
    await page.getByRole("menuitem", { name: "하던 일은 두고 잠깐 물어보기" }).click();
    const side = page.getByTestId("side-chat-panel");
    await expect(side).toBeVisible();
    const [asked] = await sideChats();
    expect(asked.forkedFrom.sessionId).toBe(session.id);
    expect(asked.forkedFrom.turnId).toBeTruthy();
    expect(asked.autonomy).toBe("read_only");
    const beforeAside = readFileSync(join(bin, "calls"), "utf8").length;
    await side.getByRole("combobox", { name: "메시지" }).fill("마감일이 없으면?");
    await side.getByRole("button", { name: "전송", exact: true }).click();
    await expect(side.getByText("정원에서 신청한 사람 수를 빼요.", { exact: true })).toBeVisible();
    await page.screenshot({ path: info.outputPath("side-chat.png") });
    const readAsideCall = () => readFileSync(join(bin, "calls"), "utf8").slice(beforeAside);
    await expect.poll(readAsideCall).toContain("마감일이 없으면?");
    const asideCall = readAsideCall();
    expect(asideCall).toContain("남은 자리는 어떻게 계산해?");
    expect(await turnCount(session.id)).toBe(1);
    await expectComposerValue(box, "> 정원에서 신청한 사람 수를 빼요.\n\n");
    await expect(side.getByRole("button", { name: "입력 도구" })).toHaveCount(0);

    const pmTexts = async () => {
      const pm = (await api("GET", "/snapshot")).sessions.find(
        (s: { role: string }) => s.role === "pm",
      );
      return pm ? JSON.stringify(await api("GET", `/sessions/${pm.id}`)) : "";
    };
    const draft = await readComposerValue(box);
    await page.setViewportSize({ width: 390, height: 844 });
    const sheet = page.getByRole("dialog");
    await sheet.getByRole("button", { name: "본 대화에 넣기" }).click();
    await expect(sheet).toHaveCount(0);
    await expectComposerValue(box, `${draft.trimEnd()}\n\n정원에서 신청한 사람 수를 빼요.`);
    await expect(box).toBeFocused();
    await box.fill(draft);
    await page.keyboard.press("Control+Backslash");
    await expect(sheet.getByTestId("side-chat-panel")).toBeVisible();
    await page.setViewportSize({ width: 1280, height: 800 });
    await side.getByRole("button", { name: "본 대화에 넣기" }).click();
    await expectComposerValue(box, `${draft.trimEnd()}\n\n정원에서 신청한 사람 수를 빼요.`);
    await expect(box).toBeFocused();
    expect(await turnCount(session.id)).toBe(1);
    await box.fill(draft);
    await side.getByRole("button", { name: "PM에게 전하기" }).click();
    await expect(
      side.getByRole("button", { name: "PM에게 알려 줬어요 · 대화 열기" }),
    ).toBeVisible();
    await expect.poll(pmTexts).toContain("잠깐 물어보고 받은 답변이에요");
    await page.screenshot({ path: info.outputPath("told-pm.png") });
    await reply.hover();
    await main.getByRole("button", { name: "답변 더 보기" }).click();
    await page.getByRole("menuitem", { name: "새 작업으로 맡기기" }).click();
    await expect(page.getByText("PM에게 새 작업으로 부탁했어요")).toBeVisible();
    await expect.poll(pmTexts).toContain("아래 답변을 바탕으로 새 작업을 맡아 주세요");
    expect(await pmTexts()).toContain(session.id);
    expect(await turnCount(session.id)).toBe(1);

    await main.getByRole("button", { name: "입력 도구" }).click();
    await page.getByRole("menuitem", { name: /잠깐 물어보기/ }).click();
    await expect.poll(async () => (await sideChats()).length).toBe(2);
    await expect(side.getByText("정원에서 신청한 사람 수를 빼요.", { exact: true })).toHaveCount(0);

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByRole("dialog").getByTestId("side-chat-panel")).toBeVisible();
    await page.screenshot({ path: info.outputPath("side-narrow.png"), animations: "disabled" });
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    await expect(page.getByText("새 작업을 맡아 주세요", { exact: false }).first()).toBeVisible();
    await page.screenshot({ path: info.outputPath("pm-chat.png") });

    const pmChat = page.getByRole("main");
    await expect(pmChat.getByText("정원에서 신청한 사람 수를 빼요.").last()).toBeVisible();
    const openAnswerMenu = async () => {
      await pmChat.getByText("정원에서 신청한 사람 수를 빼요.").last().hover();
      await pmChat.getByRole("button", { name: "답변 더 보기" }).last().click();
    };
    const askAside = page.getByRole("menuitem", { name: "하던 일은 두고 잠깐 물어보기" });
    await openAnswerMenu();
    await askAside.click();
    await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).click();
    await expect(side).toHaveCount(0);
    await expect(page.getByText("잠깐 물어보기를 닫았어요")).toHaveCount(0);
    await openAnswerMenu();
    await askAside.click();
    await side.getByRole("combobox", { name: "메시지" }).fill("지금 뭐가 남았어?");
    await side.getByRole("button", { name: "전송", exact: true }).click();
    const sideAnswer = side.getByText("정원에서 신청한 사람 수를 빼요.", { exact: true });
    await expect(sideAnswer).toBeVisible();
    const count = (await sideChats()).length;
    await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).click();
    await expect(side).toHaveCount(0);
    await expect(page.getByText("물어본 내용은 이 대화의 기록에 남아요.")).toBeVisible();
    await page.screenshot({ path: info.outputPath("side-closed.png") });
    await page.getByRole("button", { name: "다시 열기", exact: true }).click();
    await expect(sideAnswer).toBeVisible();
    await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).click();
    await page.reload();
    await openAnswerMenu();
    const past = page.getByRole("group").getByRole("menuitem");
    await expect(
      page.locator('[data-slot="dropdown-menu-label"]').filter({ hasText: /^물어본 대화$/ }),
    ).toBeVisible();
    await page.screenshot({ path: info.outputPath("side-reopen-menu.png") });
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toHaveCount(0);
    await openAnswerMenu();
    await past.first().focus();
    await page.keyboard.press("Enter");
    await expect(sideAnswer).toBeVisible();
    await expect(page).toHaveURL(/\/pm$/);
    expect((await sideChats()).length).toBe(count);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    const titles: string[] = (await sideChats()).map((s: { title: string }) => s.title);
    expect(titles).toHaveLength(count);
    for (const title of titles) {
      await expect(page.getByRole("main").getByText(title).first()).toBeVisible();
    }
    await page.getByTestId("sidebar-tools-btn").click();
    await page.getByRole("button", { name: "최근 대화", exact: true }).first().click();
    await expect(
      page
        .getByRole("dialog")
        .getByText(titles[0] as string)
        .first(),
    ).toBeVisible();
    await page.keyboard.press("Escape");
    if ((await page.getByTestId("sidebar-tools-btn").getAttribute("aria-expanded")) === "true") {
      await page.keyboard.press("Escape");
    }
    await page.getByRole("main").getByRole("button", { name: /^검색/ }).click();
    await expect(page.getByRole("option", { name: titles[0] }).first()).toBeVisible();
    await page.keyboard.press("Escape");

    const pm = (await api("GET", "/snapshot")).sessions.find(
      (s: { role: string }) => s.role === "pm",
    );
    for (let extra = 0; extra < 12; extra += 1)
      await api("POST", `/sessions/${pm.id}/side-chat`, {
        question: `${extra}번째로 묻는 말인데 남은 자리를 계산할 때 취소한 신청도 다시 빼야 하는지 궁금해`,
      });
    await page.setViewportSize({ width: 390, height: 667 });
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    await openAnswerMenu();
    const menu = page.getByRole("menu");
    const clearOfEdges = async () => {
      await expect
        .poll(async () => {
          const rect = await menu.boundingBox();
          return (
            !!rect &&
            rect.x >= 12 &&
            rect.x + rect.width <= 390 - 12 &&
            rect.y >= 12 &&
            rect.y + rect.height <= 667 - 12
          );
        })
        .toBe(true);
    };
    await clearOfEdges();
    await page.getByRole("menuitem", { name: "모두 보기" }).click();
    const listed = menu
      .locator('[data-slot="dropdown-menu-group"]')
      .filter({ hasText: "물어본 대화" })
      .last()
      .getByRole("menuitem");
    await expect.poll(() => listed.count()).toBeGreaterThan(12);
    await clearOfEdges();
    for (const name of ["이 답변으로 이어 묻기", "대화 번호"]) {
      const item = page.getByRole("menuitem", { name });
      await item.scrollIntoViewIfNeeded();
      await expect(item).toBeInViewport({ ratio: 1 });
    }
    await page.screenshot({ path: info.outputPath("side-many-low.png"), animations: "disabled" });

    await page.keyboard.press("Escape");
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/projects/${project.id}`);
    await openAnswerMenu();
    await past.first().click();
    await expect(side).toBeVisible();
    await expect(page).toHaveURL(`${server.url}/projects/${project.id}`);

    const { sessionId: quiet } = await api("POST", `/sessions/${pm.id}/side-chat`, {});
    await api("PATCH", `/sessions/${quiet}`, { title: "이름만 바꾼 대화" });
    await page.goto(`${server.url}/projects/${project.id}/pm`);
    await openAnswerMenu();
    await page.getByRole("menuitem", { name: "모두 보기" }).click();
    await expect.poll(() => listed.count()).toBeGreaterThan(12);
    await expect(page.getByRole("menuitem", { name: /이름만 바꾼 대화/ })).toHaveCount(0);

    const closedNote = page.getByText("물어본 내용은 이 대화의 기록에 남아요.");
    await past.first().click();
    await expect(side).toBeVisible();
    await page.getByRole("button", { name: "오른쪽 패널 토글" }).click();
    await expect(side).toHaveCount(0);
    await expect(closedNote).toBeVisible();
    await page.getByRole("button", { name: "다시 열기", exact: true }).click();
    await expect(side).toBeVisible();
    await expect(closedNote).toHaveCount(0);
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByRole("dialog").getByTestId("side-chat-panel")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(side).toHaveCount(0);
    await expect(closedNote).toBeVisible();
    await page.screenshot({ path: info.outputPath("side-closed-narrow.png") });
    await openAnswerMenu();
    await past.first().click();
    await expect(page.getByRole("dialog").getByTestId("side-chat-panel")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(side).toHaveCount(0);
    await expect(page.getByRole("main").getByRole("combobox", { name: "메시지" })).toBeFocused();

    await page.setViewportSize({ width: 1280, height: 800 });
    const answered = page.getByText("정원에서 신청한 사람 수를 빼요.", { exact: true });
    const panelTabs = page.locator("aside").filter({ has: side }).getByRole("tab");
    const openScreen = async (path: string) => {
      await page.goto(`${server.url}${path}`);
      await expect(answered.first()).toBeVisible();
      await expect(side).toHaveCount(0);
      return turnCount(pm.id);
    };
    const stayedBeside = async (path: string, turns: number) => {
      await expect(side).toBeVisible();
      await expect(page).toHaveURL(`${server.url}${path}`);
      await expect(panelTabs).toHaveCount(1);
      expect(await turnCount(pm.id)).toBe(turns);
    };
    const askAsideFrom = async (path: string) => {
      const turns = await openScreen(path);
      await answered.last().hover();
      await page.getByRole("button", { name: "답변 더 보기" }).last().click();
      await askAside.click();
      await stayedBeside(path, turns);
      await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).click();
      await expect(side).toHaveCount(0);

      const ask = page.getByRole("combobox", { name: "메시지" });
      await ask.fill("/btw 남은 일은?");
      await ask.press("Enter");
      await stayedBeside(path, turns);
      await expect(side.getByText("남은 일은?").first()).toBeVisible();
      await page.screenshot({ path: info.outputPath(`beside-${path.split("/").length}.png`) });
      await page.getByRole("button", { name: /^(패널 닫기|오른쪽 패널 토글)$/ }).click();
      await expect(side).toHaveCount(0);
      await expect(closedNote).toHaveCount(1);
      await page.getByRole("button", { name: "다시 열기", exact: true }).click();
      await stayedBeside(path, turns);
    };
    await askAsideFrom(`/projects/${project.id}`);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await expect(
      page
        .getByRole("main")
        .getByText(titles[0] as string)
        .first(),
    ).toBeVisible();
    await expect(side).toHaveCount(0);
    await api("PATCH", "/settings", { factory: { enabled: true } });
    await api("PUT", `/projects/${project.id}/vision`, {
      vision: "# Vision\n- Keep seats right\n",
    });
    await api("PUT", `/projects/${project.id}/autonomy`, {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 25 },
    });
    await expect
      .poll(async () => {
        await api("POST", `/projects/${project.id}/factory/tick`, {});
        return (await api("GET", `/projects/${project.id}/factory`)).worker;
      })
      .toMatchObject({ attached: true });
    const factoryView = `/projects/${project.id}/factory/view`;
    await askAsideFrom(factoryView);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await page.getByTestId("open-factory-view").first().click();
    await expect(page).toHaveURL(`${server.url}${factoryView}`);
    await expect(answered.first()).toBeVisible();
    const movedTurns = await turnCount(pm.id);
    const movedAsk = page.getByRole("combobox", { name: "메시지" });
    await movedAsk.fill("/btw 옮겨 와서도 남은 일은?");
    await movedAsk.press("Enter");
    await stayedBeside(factoryView, movedTurns);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.url}${factoryView}`);
    await page.getByTestId("factory-view-chat-open").click();
    const narrowAsk = page.getByRole("combobox", { name: "메시지" });
    await narrowAsk.fill("/btw 좁은 화면에서도 남은 일은?");
    await narrowAsk.press("Enter");
    await expect(page.getByRole("dialog").getByTestId("side-chat-panel")).toBeVisible();
    await expect(page).toHaveURL(`${server.url}${factoryView}`);
    await page.screenshot({
      path: info.outputPath("beside-factory-narrow.png"),
      animations: "disabled",
    });
    await page.keyboard.press("Escape");
    await expect(side).toHaveCount(0);
    await expect(closedNote).toBeVisible();
    await page.getByRole("button", { name: "다시 열기", exact: true }).click();
    await side.getByRole("button", { name: "본 대화에 넣기" }).click();
    await expect(side).toHaveCount(0);
    await expectComposerValue(narrowAsk, "정원에서 신청한 사람 수를 빼요.");
    await expect(narrowAsk).toBeFocused();
  } finally {
    if (existsSync(join(bin, "calls")))
      appendFileSync(info.outputPath("calls.txt"), readFileSync(join(bin, "calls")));
    await server.stop();
  }
});
