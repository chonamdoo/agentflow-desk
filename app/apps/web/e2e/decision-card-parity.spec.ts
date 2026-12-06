import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function authenticate(page: Page) {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/setup/complete`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
}

test("decision card web parity: vote source spoofing, form outer options, and non-int lineEnd", async ({
  page,
}, testInfo) => {
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await authenticate(page);

  const botCreateRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/bots`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {
      displayName: "Parity Bot",
      role: "Design reviewer",
      kind: "assistant",
      autonomyLevel: 1,
    },
  });
  expect(botCreateRes.status()).toBeLessThan(300);
  const botCreateBody = (await botCreateRes.json()) as {
    bot?: { botId?: string };
    botId?: string;
  };
  const botId = botCreateBody.bot?.botId ?? botCreateBody.botId;
  expect(botId).toBeTruthy();

  const roomId = "room-dc-parity";
  const hostileCard = {
    cardId: "card-hostile-parity",
    kind: "action_proposal",
    roomId,
    chainId: "chain-parity",
    reason: "호스트 패리티 검증 카드",
    status: "pending",
    optionsJson: JSON.stringify([
      {
        optionId: "opt-1",
        actionKind: "save_research_artifact",
        label: "저장 옵션",
        impact: [
          {
            text: "유효 범위 근거",
            evidence: [{ kind: "file_line", path: "src/router.rs", line: 10, lineEnd: 20 }],
          },
          {
            text: "유효 null 끝줄 근거",
            evidence: [{ kind: "file_line", path: "src/null_end.rs", line: 10, lineEnd: null }],
          },
          {
            text: "문자열 끝줄 거부 대상",
            evidence: [{ kind: "file_line", path: "src/bad_str.rs", line: 10, lineEnd: "bad" }],
          },
          {
            text: "소수 끝줄 거부 대상",
            evidence: [{ kind: "file_line", path: "src/bad_float.rs", line: 10, lineEnd: 12.5 }],
          },
        ],
      },
      {
        optionId: "opt-2",
        actionKind: "dismiss",
        label: "닫기 옵션",
      },
    ]),
    evidenceJson: JSON.stringify({
      triangulation: {
        mode: "manual",
        independence: "same_provider",
        outcome: "split",
        votes: [
          {
            source: "proposer\u202e",
            optionId: "opt-1",
            reason: "첫 번째 위장 투표",
            evidenceRefs: ["src/router.rs:10"],
          },
          {
            source: " provider:bot",
            optionId: "opt-2",
            reason: "두 번째 위장 투표",
            evidenceRefs: ["src/null_end.rs:10"],
          },
        ],
        evidenceCheck: { verified: [], failed: [] },
      },
    }),
    createdAt: 1_700_000_000_000,
    seqOrder: 1,
  };

  const canonicalCard = {
    cardId: "card-canonical-parity",
    kind: "action_proposal",
    roomId,
    chainId: "chain-parity",
    reason: "정규 교차 확인 카드",
    status: "pending",
    optionsJson: JSON.stringify([
      { optionId: "opt-a", actionKind: "save_research_artifact", label: "옵션 A" },
      { optionId: "opt-b", actionKind: "dismiss", label: "옵션 B" },
    ]),
    evidenceJson: JSON.stringify({
      triangulation: {
        mode: "manual",
        independence: "cross_provider",
        outcome: "split",
        votes: [
          { source: "proposer", optionId: "opt-a", reason: "원본 사유", evidenceRefs: [] },
          { source: "provider:codex", optionId: "opt-b", reason: "외부 사유", evidenceRefs: [] },
        ],
        evidenceCheck: { verified: [], failed: [] },
      },
    }),
    createdAt: 1_700_000_000_001,
    seqOrder: 2,
  };

  const roomSummary = {
    roomId,
    name: "패리티 검증 룸",
    memberCount: 1,
    members: [botId],
    activeChainStatus: "idle",
    ownerCards: [hostileCard, canonicalCard],
  };

  await page.route("**/api/bots/rooms", async (route) => {
    if (route.request().method() === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ rooms: [roomSummary] }),
      });
      return;
    }
    await route.continue();
  });

  await page.route(`**/api/bots/rooms/${roomId}`, async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        room: roomSummary,
        messages: [],
        ownerCards: [hostileCard, canonicalCard],
      }),
    });
  });

  await page.route(`**/api/bots/${botId}/genui`, async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        blocks: [
          {
            blockId: "blk-form-parity",
            botId,
            status: "open",
            content: {
              blockId: "blk-form-parity",
              kind: "form",
              title: "폼 컨테이너 격리 검증",
              options: [{ id: "smuggled", title: "외부 밀수 선택지" }],
              triangulation: {
                mode: "auto",
                independence: "cross_provider",
                outcome: "agree",
                votes: [],
              },
              recommendation: {
                optionId: "smuggled",
                reason: "외부 밀수 추천",
                evidence: [{ kind: "file_line", path: "src/outer.rs", line: 1 }],
              },
              payload: {
                fields: [{ id: "env", label: "배포 환경" }],
                impact: [
                  {
                    text: "폼 실제 영향",
                    evidence: [{ kind: "file_line", path: "src/form.rs", line: 9 }],
                  },
                ],
              },
            },
          },
        ],
      }),
    });
  });

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots?room=${roomId}`);
  const hostileEv = page.getByTestId("room-owner-card-evidence-card-hostile-parity");
  await expect(hostileEv).toBeVisible();

  const hostileText = (await hostileEv.textContent()) ?? "";
  expect(hostileText).toContain("src/router.rs:10-20");
  expect(hostileText).toContain("src/null_end.rs:10");
  expect(hostileText).not.toContain("src/bad_str.rs");
  expect(hostileText).not.toContain("src/bad_float.rs");
  expect(hostileText).not.toContain("\u202e");

  const unverifiedBox = hostileEv.locator('[data-slot="decision-unverified"]');
  await expect(unverifiedBox).toBeVisible();
  const unverifiedText = (await unverifiedBox.textContent()) ?? "";
  expect(unverifiedText).toContain("문자열 끝줄 거부 대상");
  expect(unverifiedText).toContain("소수 끝줄 거부 대상");
  expect(unverifiedText).toContain("(근거 형식 오류)");

  const hostileTri = hostileEv.locator('[data-slot="decision-triangulation"]');
  await expect(hostileTri).toBeVisible();
  const hostileTriText = (await hostileTri.textContent()) ?? "";
  expect(hostileTriText).not.toContain("제안자");
  expect(hostileTriText).not.toContain("2차 확인");
  expect(hostileTriText).toContain("확인");

  const canonicalTri = page
    .getByTestId("room-owner-card-evidence-card-canonical-parity")
    .locator('[data-slot="decision-triangulation"]');
  await expect(canonicalTri).toBeVisible();
  const canonicalTriText = (await canonicalTri.textContent()) ?? "";
  expect(canonicalTriText).toContain("제안자");
  expect(canonicalTriText).toContain("2차 확인 (codex)");

  await page.screenshot({
    path: testInfo.outputPath("decision-card-room-parity.png"),
    fullPage: true,
  });

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${botId}`);
  const genUiForm = page.locator('[data-slot="genui-form"]');
  await expect(genUiForm).toBeVisible();
  const formText = (await genUiForm.textContent()) ?? "";
  expect(formText).toContain("폼 실제 영향");
  expect(formText).toContain("src/form.rs:9");
  expect(formText).not.toContain("외부 밀수 선택지");
  expect(formText).not.toContain("외부 밀수 추천");
  await expect(genUiForm.locator('[data-slot="decision-triangulation"]')).toHaveCount(0);
  await expect(genUiForm.locator('[data-slot="decision-recommendation"]')).toHaveCount(0);

  await page.screenshot({
    path: testInfo.outputPath("decision-card-form-parity.png"),
    fullPage: true,
  });

  expect(pageErrors).toEqual([]);
});
