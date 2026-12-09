import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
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

function seedStoredRoomOwnerCards(
  dbPath: string,
  rows: readonly {
    readonly cardId: string;
    readonly roomId: string;
    readonly chainId: string;
    readonly reason: string;
    readonly optionsJson: string;
    readonly evidenceJson: string;
    readonly createdAt: number;
    readonly seqOrder: number;
  }[],
) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const stmt = db.prepare(
      `INSERT INTO p4_room_owner_cards (
        card_id, kind, room_id, chain_id, reason, bot_id, prompt,
        status, options_json, evidence_json, expires_at, committed_action, committed_ref,
        created_at, seq_order
      ) VALUES (?, 'action_proposal', ?, ?, ?, NULL, NULL, 'pending', ?, ?, NULL, NULL, NULL, ?, ?)`,
    );
    for (const row of rows) {
      stmt.run(
        row.cardId,
        row.roomId,
        row.chainId,
        row.reason,
        row.optionsJson,
        row.evidenceJson,
        row.createdAt,
        row.seqOrder,
      );
    }
  } finally {
    db.close();
  }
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

  const roomCreateRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/bots/rooms`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {
      name: "패리티 검증 룸",
      members: [botId],
      autoRun: false,
    },
  });
  expect(roomCreateRes.status()).toBe(201);
  const roomCreateBody = (await roomCreateRes.json()) as {
    roomId?: string;
    room?: { roomId?: string };
  };
  const roomId = roomCreateBody.roomId ?? roomCreateBody.room?.roomId;
  expect(roomId).toBeTruthy();

  const dbPath = join(env("CODEDEN_E2E_HOME"), "agentflow.db");
  seedStoredRoomOwnerCards(dbPath, [
    {
      cardId: "card-hostile-parity",
      roomId: roomId as string,
      chainId: "chain-parity",
      reason: "호스트 패리티 검증 카드",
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
    },
    {
      cardId: "card-canonical-parity",
      roomId: roomId as string,
      chainId: "chain-parity",
      reason: "정규 교차 확인 카드",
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
    },
  ]);

  const projectRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/projects`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: { source: { type: "local", path: env("CODEDEN_E2E_REPO") } },
  });
  expect(projectRes.status()).toBeLessThan(300);
  const formProjectId = ((await projectRes.json()) as { project: { id: string } }).project.id;
  mkdirSync(join(env("CODEDEN_E2E_REPO"), "src"), { recursive: true });
  writeFileSync(
    join(env("CODEDEN_E2E_REPO"), "src", "form.rs"),
    `${Array.from({ length: 12 }, (_, i) => `fn form_${i}() {}`).join("\n")}\n`,
  );

  const genUiPostRes = await page.request.fetch(
    `${env("CODEDEN_E2E_URL")}/api/bots/${encodeURIComponent(botId as string)}/genui`,
    {
      method: "POST",
      headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
      data: {
        blockId: "blk-form-parity",
        content: {
          blockId: "blk-form-parity",
          projectId: formProjectId,
          kind: "form",
          title: "폼 컨테이너 격리 검증",
          options: [{ id: "smuggled", title: "외부 밀수 선택지" }],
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
    },
  );
  expect(genUiPostRes.status()).toBe(201);

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots?room=${encodeURIComponent(roomId as string)}`);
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
  const hostileVoteChips = hostileTri.locator("ul > li > div:first-child > :first-child");
  await expect(hostileVoteChips).toHaveText(["확인", "확인"]);

  const canonicalTri = page
    .getByTestId("room-owner-card-evidence-card-canonical-parity")
    .locator('[data-slot="decision-triangulation"]');
  await expect(canonicalTri).toBeVisible();
  const canonicalVoteChips = canonicalTri.locator("ul > li > div:first-child > :first-child");
  await expect(canonicalVoteChips).toHaveText(["제안자", "2차 확인 (codex)"]);

  await page.screenshot({
    path: testInfo.outputPath("decision-card-room-parity.png"),
    fullPage: true,
  });

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${encodeURIComponent(botId as string)}`);
  const genUiForm = page.locator('[data-slot="genui-form"]');
  await expect(genUiForm).toBeVisible();
  const formText = (await genUiForm.textContent()) ?? "";
  expect(formText).toContain("폼 실제 영향");
  expect(formText).toContain("src/form.rs:9");
  expect(formText).not.toContain("외부 밀수 선택지");
  await expect(genUiForm.locator('[data-slot="decision-triangulation"]')).toHaveCount(0);
  await expect(genUiForm.locator('[data-slot="decision-recommendation"]')).toHaveCount(0);

  await page.screenshot({
    path: testInfo.outputPath("decision-card-form-parity.png"),
    fullPage: true,
  });

  expect(pageErrors).toEqual([]);
});
