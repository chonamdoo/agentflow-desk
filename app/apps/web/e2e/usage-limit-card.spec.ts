import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

const SCRIPTED_CLI = `#!/bin/sh
case "$1" in
  --version) echo '2.1.353 (Claude Code)'; exit 0 ;;
  auth)
    profile="\${CLAUDE_CONFIG_DIR##*/}"
    marker="\${0%/*}/signed-in-$profile"
    if [ -f "$marker" ]; then
      email=""
      IFS= read -r email < "$marker" || true
      [ -n "$email" ] || email="$profile@example.invalid"
      printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","email":"%s","orgId":"org-e2e"}\\n' "$email"
    else
      echo '{"loggedIn":false}'
    fi
    exit 0 ;;
esac
case " $* " in
  *" -p "*)
    read -r at < "\${0%/*}/resets"
    printf '{"type":"result","is_error":true,"result":"You have hit your limit · resets %s"}\\n' "$at" ;;
esac
`;

test.use({ timezoneId: "Asia/Seoul" });

for (const multiAccountLogin of [true, false]) {
  test(`a conversation stopped by a usage limit tells when it can go on and ${multiAccountLogin ? "starts over on another account" : "goes on with another account"}`, async ({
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
        return { ...env, AFDESK_ISOLATED_BIN_DIR: bin };
      },
    });
    try {
      writeFileSync(join(bin, "resets"), `${new Date(Date.now() + 2 * 3_600_000).toISOString()}\n`);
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
      const legacyEnabled = await api("PATCH", "/settings", {
        appearance: { language: "ko" },
        sessions: { autoRetry: true },
        providers: { multiAccountLogin },
      });
      expect(legacyEnabled.sessions).toMatchObject({
        autoRetry: true,
        limitResumeMode: "notify",
      });
      const { project } = await api("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      const addAccount = async (label: string) =>
        (
          await api("POST", "/provider-accounts", {
            providerKind: "claude",
            label,
            authMode: "subscription_cli",
            profileIsolation: "isolated_dir",
          })
        ).account.id as string;
      const own = await addAccount("낮 계정");
      const other = await addAccount("밤 계정");
      await addAccount("로그인 안 한 계정");
      for (const id of [own, other]) {
        writeFileSync(join(bin, `signed-in-${id}`), "");
        const probed = await api("POST", `/provider-accounts/${id}/probe?refresh=manual`, {});
        expect(probed.status.verificationState).toBe("verified");
        expect(probed.status.accountEmail).toBe(`${id}@example.invalid`);
      }
      const duplicate = await addAccount("중복 신원 계정");
      writeFileSync(join(bin, `signed-in-${duplicate}`), `${own}@example.invalid\n`);
      const rejected = await api(
        "POST",
        `/provider-accounts/${duplicate}/probe?refresh=manual`,
        {},
      );
      expect(rejected.status).toMatchObject({
        authState: "error",
        verificationState: "unverified",
        failureClass: "account_org_mismatch",
      });
      const notifySession = (
        await api("POST", "/sessions", {
          projectId: project.id,
          role: "agent",
          provider: "claude",
          purpose: "알림 전용 한도 시험",
          workKey: "task:limit-notify",
          accountId: multiAccountLogin ? own : undefined,
        })
      ).session;
      const created = await api("POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "한도 시험",
        workKey: "task:limit",
        accountId: multiAccountLogin ? own : undefined,
      });
      const session = created.session;

      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/sessions/${notifySession.id}`);
      const box = page.getByRole("combobox", { name: "메시지" });
      const card = page.getByTestId("usage-limit-card").last();
      const outlook = card.getByTestId("usage-limit-outlook");
      const say = async (text: string) => {
        await box.fill(text);
        await page.getByRole("button", { name: "전송", exact: true }).click();
      };
      const labelAt = (iso: string) =>
        page.evaluate((value) => {
          const time = new Date(value);
          const today = new Date();
          const day = time.toDateString() === today.toDateString() ? "오늘" : "내일";
          const year = time.getFullYear() === today.getFullYear() ? "" : `${time.getFullYear()}.`;
          const clock = time.toLocaleTimeString("ko-KR", {
            hour: "2-digit",
            minute: "2-digit",
            hourCycle: "h23",
          });
          return `${day} ${year}${time.getMonth() + 1}/${time.getDate()} ${clock} KST (UTC+9)`;
        }, iso);

      await say("알림만 확인해 주세요");
      await expect(outlook).toContainText("직접 이어 갈 때까지 작업은 멈춰 있어요.");
      const notifyDetail = await api("GET", `/sessions/${notifySession.id}`);
      expect(notifyDetail.session.limitResume).toMatchObject({
        state: "not_scheduled",
        reason: "notify_only",
      });
      expect(notifyDetail.session.limitNotification).toMatchObject({
        state: "scheduled",
        reason: null,
      });
      const notifyAt = await labelAt(notifyDetail.session.limitNotification.notifyAt as string);
      await expect(outlook).toHaveText(
        `한도가 풀리면 ${notifyAt}에 알려 드려요. 직접 이어 갈 때까지 작업은 멈춰 있어요.`,
      );
      await expect(outlook).not.toContainText("저절로 이어서 해요.");

      const autoResumeEnabled = await api("PATCH", "/settings", {
        sessions: { limitResumeMode: "auto_resume" },
      });
      expect(autoResumeEnabled.sessions).toMatchObject({
        autoRetry: true,
        limitResumeMode: "auto_resume",
      });

      await page.goto(`${server.url}/sessions/${session.id}`);
      await say("안내문을 써 주세요");
      await expect(outlook).toContainText("저절로 이어서 해요.");
      const scheduledDetail = await api("GET", `/sessions/${session.id}`);
      expect(scheduledDetail.session.limitResume).toMatchObject({
        state: "scheduled",
        reason: null,
      });
      const resumeAt = scheduledDetail.session.limitResume.resumeAt as string;
      const resetAt = scheduledDetail.turns.at(-1).error.resetsAt as string;
      const expectedResume = `Nara를 켜 두면 ${await labelAt(resumeAt)}에 저절로 이어서 해요.`;
      const expectedManual = `${await labelAt(resetAt)}에 다시 쓸 수 있어요. 자동 이어 하기가 꺼져 있어요. 직접 다시 보내 주세요.`;
      await expect(outlook).toContainText(expectedResume);
      await expect(card).not.toContainText("중복 신원 계정");
      await expect(
        card
          .getByRole("group", {
            name: multiAccountLogin ? "새 대화에 쓸 계정" : "이 대화에서 쓸 계정",
          })
          .getByRole("button"),
      ).toHaveText([/밤 계정/]);
      await expect(page.getByText(/Turn failed|답변하지 못했어요/)).toHaveCount(0);
      await page.screenshot({ path: info.outputPath("limit-light.png") });
      await page.emulateMedia({ colorScheme: "dark" });
      await page.screenshot({ path: info.outputPath("limit-dark.png"), animations: "disabled" });
      await page.emulateMedia({ colorScheme: "light" });

      await page.reload();
      await expect(card).toBeVisible();
      await expect(outlook).toContainText(expectedResume);

      const legacyDisabled = await api("PATCH", "/settings", { sessions: { autoRetry: false } });
      expect(legacyDisabled.sessions).toMatchObject({
        autoRetry: false,
        limitResumeMode: "manual",
      });
      await expect(outlook).toContainText(expectedManual);
      const disabledDetail = await api("GET", `/sessions/${session.id}`);
      expect(disabledDetail.session.limitResume).toMatchObject({
        state: "not_scheduled",
        reason: "setting_off",
      });

      const legacyReenabled = await api("PATCH", "/settings", { sessions: { autoRetry: true } });
      expect(legacyReenabled.sessions).toMatchObject({
        autoRetry: true,
        limitResumeMode: "manual",
      });
      const reenabledDetail = await api("GET", `/sessions/${session.id}`);
      expect(reenabledDetail.session.limitResume).toMatchObject({
        state: "not_scheduled",
        reason: "setting_off",
      });
      await expect(outlook).toContainText(expectedManual);
      await expect(outlook).not.toContainText("저절로 이어서 해요.");
      if (!multiAccountLogin) {
        const autoResumeRestored = await api("PATCH", "/settings", {
          sessions: { limitResumeMode: "auto_resume" },
        });
        expect(autoResumeRestored.sessions).toMatchObject({
          autoRetry: true,
          limitResumeMode: "auto_resume",
        });
        const beforeSecondTurn = await api("GET", `/sessions/${session.id}`);
        expect(beforeSecondTurn.session.limitResume).toMatchObject({
          state: "not_scheduled",
          reason: "setting_off",
        });
        await expect(outlook).toContainText(expectedManual);
      }
      await say("다시 해 주세요");
      await expect(page.getByTestId("usage-limit-card")).toHaveCount(2);
      await expect(outlook).toContainText(multiAccountLogin ? expectedManual : expectedResume);
      const secondDetail = await api("GET", `/sessions/${session.id}`);
      expect(secondDetail.session.limitResume).toMatchObject(
        multiAccountLogin
          ? { state: "not_scheduled", reason: "setting_off" }
          : { state: "scheduled", reason: null },
      );
      await expect(page.getByTestId("usage-limit-outlook")).toHaveCount(1);
      await page.setViewportSize({ width: 390, height: 844 });
      await page.screenshot({ path: info.outputPath("limit-narrow.png") });
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        ),
      ).toBe(0);
      await page.setViewportSize({ width: 1280, height: 800 });

      if (!multiAccountLogin) await page.reload();
      const draftText = "계정 전환 전 초안";
      await box.fill(draftText);
      await expectComposerValue(box, draftText);
      const request = page.waitForRequest((r) => r.url().endsWith("/switch-account"));
      await card
        .getByRole("button", {
          name: multiAccountLogin ? "새 대화 시작하기" : "이 계정으로 바꾸기",
        })
        .click();
      expect((await request).postDataJSON()).toEqual({ accountId: other });
      if (!multiAccountLogin) {
        await expect(outlook).toContainText("계정을 바꿨어요: Claude · 밤 계정");
        await expect(outlook).not.toContainText("이어서 해요");
        await expectComposerValue(box, draftText);
        await page.reload();
        await expect(outlook).toHaveText(
          "계정이나 로그인, 모델이 바뀌어 이어 하지 않아요. 직접 다시 보내 주세요.",
        );
        await expect(outlook).not.toContainText(/\d{2}:\d{2}/);
        await expectComposerValue(box, draftText);
        await expect(card.getByRole("button", { name: "다시 시도하기" })).toBeVisible();
        await expect(page).toHaveURL(new RegExp(session.id));
        await page.screenshot({ path: info.outputPath("limit-switched.png") });
        const same = await api("GET", `/sessions/${session.id}`);
        expect(same.session.accountId).toBe(other);
        expect(same.turns).toHaveLength(2);
        await card.getByRole("button", { name: "다시 시도하기" }).click();
        await expect(page.getByTestId("usage-limit-card")).toHaveCount(3);
        await expect(card).toContainText("밤 계정");
        await expectComposerValue(box, draftText);

        await api("POST", "/bots", {
          botId: "limitbot",
          slug: "limitbot",
          displayName: "limitbot",
          role: "assistant",
          agentHarness: "claude",
        });
        await api("POST", `/sessions/${session.id}/messages`, {
          input: { text: "@limitbot 이 변경을 봐 주세요" },
          mode: "send",
        });
        await expect(page.getByTestId("usage-limit-card")).toHaveCount(4);
        await expect(card).toContainText("봇이 쓰는 계정의 한도일 수 있어서");
        await expect(card).not.toContainText("밤 계정");
        await expect(card.getByRole("button")).toHaveCount(0);
        await page.screenshot({ path: info.outputPath("limit-bot.png") });
        return;
      }
      await expect(page.getByText("이전 대화 내용은 넘어가지 않았어요.")).toBeVisible();
      await expect(page).not.toHaveURL(new RegExp(session.id));
      await expectComposerValue(box, "");
      const next = new URL(page.url()).pathname.split("/").at(-1);
      const { sessions } = await api("GET", "/snapshot");
      expect(sessions.find((s: { id: string }) => s.id === next)).toMatchObject({
        accountId: other,
        projectId: project.id,
      });
      expect((await api("GET", `/sessions/${next}`)).turns).toEqual([]);
      const before = await api("GET", `/sessions/${session.id}`);
      expect(before.session.accountId).toBe(own);
      expect(before.session.archivedAt ?? null).toBeNull();
      expect(before.turns).toHaveLength(2);
      await page.goto(`${server.url}/sessions/${session.id}`);
      await expect(page.getByTestId("usage-limit-card")).toHaveCount(2);
      await expectComposerValue(box, draftText);
    } finally {
      await server.stop();
    }
  });
}
