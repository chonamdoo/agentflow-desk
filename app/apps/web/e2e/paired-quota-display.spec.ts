import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("PR 08 paired quota display on real af-desk-server without route mocking", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        headers,
        method,
        ...(data !== undefined ? { data } : {}),
      });
      expect(res.ok()).toBe(true);
      return res.json();
    };

    await api("POST", "setup/complete", {});
    await api("PATCH", "settings", { appearance: { language: "ko", theme: "light" } });

    const createdPaired = (await api("POST", "provider-accounts", {
      providerKind: "codex",
      label: "계정 알파",
      displayAlias: "계정 알파",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    const createdRestricted = (await api("POST", "provider-accounts", {
      providerKind: "codex",
      label: "계정 베타",
      displayAlias: "계정 베타",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    const createdStale = (await api("POST", "provider-accounts", {
      providerKind: "codex",
      label: "계정 감마",
      displayAlias: "계정 감마",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    const pairedId = createdPaired.account.id;
    const restrictedId = createdRestricted.account.id;
    const staleId = createdStale.account.id;

    const nowMs = Date.now();
    const observedAt = new Date(nowMs - 60_000).toISOString();
    const fiveHourResetsAt = new Date(nowMs + 2 * 3_600_000).toISOString();
    const weeklyResetsAt = new Date(nowMs + 7 * 3_600_000).toISOString();

    const db = new DatabaseSync(join(server.home, "agentflow.db"), { timeout: 5_000 });
    try {
      const insert = db.prepare(
        `INSERT INTO rate_limit_windows (
          account_id,
          provider,
          auth_generation,
          window_id,
          status,
          used_percent,
          used_percent_at,
          resets_at,
          observed_at,
          session_id,
          observation_source
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, 'official_cli')`,
      );
      const genPaired = createdPaired.account.authGeneration ?? 1;
      const genRestricted = createdRestricted.account.authGeneration ?? 1;
      const genStale = createdStale.account.authGeneration ?? 1;

      writeFileSync(
        join(server.home, "provider-account-probes.json"),
        JSON.stringify(
          Object.fromEntries(
            ([
              [pairedId, genPaired],
              [restrictedId, genRestricted],
              [staleId, genStale],
            ] as const).map(([id, authGeneration]) => [
              id,
              {
                authState: "ready",
                lastCheckedAt: observedAt,
                verificationState: "verified",
                isolationStatus: "isolated_verified",
                identitySource: "official_cli",
                identitySubject: id,
                boundSubject: id,
                identityOrg: id,
                boundOrg: id,
                authGeneration,
              },
            ]),
          ),
        ),
      );

      insert.run(
        pairedId,
        "codex",
        genPaired,
        "5h",
        "ok",
        20,
        observedAt,
        fiveHourResetsAt,
        observedAt,
      );
      insert.run(
        pairedId,
        "codex",
        genPaired,
        "weekly",
        "warning",
        90,
        observedAt,
        weeklyResetsAt,
        observedAt,
      );
      insert.run(
        restrictedId,
        "codex",
        genRestricted,
        "weekly",
        "restricted",
        null,
        null,
        null,
        observedAt,
      );
      insert.run(staleId, "codex", genStale, "weekly", "stale", 55, observedAt, null, observedAt);
    } finally {
      db.close();
    }

    const accountsRes = (await api("GET", "provider-accounts")) as {
      accounts: Array<{
        account: { id: string };
        status: {
          quotaSnapshot: {
            limitingWindowId?: string | null;
            limitingRemainingPercent?: number | null;
            limitingResetsAt?: string | null;
            earliestResetsAt?: string | null;
            status: string;
          };
        };
      }>;
    };

    const pairedEntry = accountsRes.accounts.find((entry) => entry.account.id === pairedId);
    expect(pairedEntry?.status.quotaSnapshot.limitingWindowId).toBe("weekly");
    expect(pairedEntry?.status.quotaSnapshot.limitingRemainingPercent).toBe(10);
    expect(pairedEntry?.status.quotaSnapshot.limitingResetsAt).toBe(weeklyResetsAt);
    expect(pairedEntry?.status.quotaSnapshot.earliestResetsAt).toBe(fiveHourResetsAt);

    const restrictedEntry = accountsRes.accounts.find((entry) => entry.account.id === restrictedId);
    expect(restrictedEntry?.status.quotaSnapshot.limitingRemainingPercent).toBeNull();

    const staleEntry = accountsRes.accounts.find((entry) => entry.account.id === staleId);
    expect(staleEntry?.status.quotaSnapshot.limitingRemainingPercent).toBeNull();

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);

    const section = page.getByTestId("provider-accounts-section");
    await expect(section).toBeVisible();
    await expect(page.getByTestId("account-failover-section")).toHaveCount(0);

    const pairedRow = page.getByTestId(`provider-account-row-${pairedId}`);
    await expect(pairedRow).toBeVisible();
    await expect(pairedRow).toContainText("남은 사용량 10%");
    await expect(pairedRow).toContainText("주간 한도");
    await expect(pairedRow).toContainText("초기화");
    await expect(pairedRow).toContainText("측정");

    const restrictedRow = page.getByTestId(`provider-account-row-${restrictedId}`);
    await expect(restrictedRow).toBeVisible();
    await expect(restrictedRow).toContainText(/구독 한도에 도달했어요|사용 제한 중/);
    await expect(restrictedRow).not.toContainText("0%");

    const staleRow = page.getByTestId(`provider-account-row-${staleId}`);
    await expect(staleRow).toBeVisible();
    await expect(staleRow).toContainText(/사용량 정보가 오래되었습니다|정보 미제공/);
    await expect(staleRow).not.toContainText("45%");

    await page.setViewportSize({ width: 390, height: 844 });
    const overflow = await section.evaluate((el) => el.scrollWidth - el.clientWidth);
    expect(overflow).toBeLessThanOrEqual(1);
    await page.setViewportSize({ width: 1280, height: 800 });

    await page.goto(`${server.url}/reports`);
    const meters = page.getByTestId("rate-limit-meters");
    await expect(meters).toBeVisible();
    const leftThisWeek = /이번 주 · 10% 남음 · [67]시간( \d+분)? 뒤 초기화/;
    await expect(meters).toContainText(leftThisWeek);
    await expect(meters).toContainText("사용 제한 중");
    await expect(meters).toContainText("새 정보 대기 중");
    await expect(meters).not.toContainText(/used|Restricted|reset/i);

    await page.goto(`${server.url}/settings/usage`);
    const usage = page.getByTestId("settings-usage");
    await expect(usage.getByText(leftThisWeek)).toBeVisible();
    await usage.getByRole("button", { name: "계정 베타" }).click();
    await expect(usage.getByText("이번 주 · 사용 제한 중")).toBeVisible();

    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
