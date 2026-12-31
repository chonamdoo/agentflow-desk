import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("the permission limit set on screen reaches the provider the session starts", async ({
  page,
}) => {
  test.setTimeout(120_000);
  let log = "";
  const server = await startE2eServer({
    env: (base, env) => {
      log = join(base, "provider-args.jsonl");
      const script = join(base, "cap-provider.mjs");
      const bin = join(base, "af-bin", "cap-provider");
      writeFileSync(
        script,
        [
          'import { appendFileSync } from "node:fs";',
          `appendFileSync(${JSON.stringify(log)}, JSON.stringify(process.argv.slice(2)) + "\\n");`,
          'process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "cap", result: "ok" }) + "\\n");',
          "process.exit(0);",
        ].join("\n"),
      );
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const api = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        ...(data ? { data } : {}),
      });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      appearance: { language: "ko" },
      autonomy: { default: "auto" },
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    const added = await api("POST", "/projects", { path: server.repo });
    const open = async (title: string, autonomy: string) => {
      const created = await api("POST", "/sessions", {
        projectId: added.id ?? added.project.id,
        role: "agent",
        cwd: server.repo,
        provider: "claude",
        model: discoveredModel,
        autonomy,
        title,
        purpose: title,
      });
      return created.session.id as string;
    };
    const free = await open("모집 글 정리", "full");
    const careful = await open("문구 검토", "read_only");
    const session = async (id: string) => {
      const snapshot = await api("GET", "/snapshot");
      return snapshot.sessions.find((s: { id: string }) => s.id === id) as {
        autonomy: string;
        status: string;
      };
    };
    const calls = (): string[][] =>
      existsSync(log)
        ? readFileSync(log, "utf8")
            .trim()
            .split("\n")
            .map((line) => JSON.parse(line) as string[])
        : [];
    const turn = async (text: string) => {
      const before = calls().length;
      await api("POST", `/sessions/${free}/messages`, { text });
      await expect.poll(() => calls().length, { timeout: 15_000 }).toBe(before + 1);
      await expect.poll(async () => (await session(free)).status, { timeout: 15_000 }).toBe("idle");
      return calls().at(-1) ?? [];
    };
    expect(await turn("첫 답변")).toContain("--dangerously-skip-permissions");

    await page.goto(`${server.url}/settings/autonomy`);
    const cap = page.getByTestId("owner-cap-cards");
    await expect(page.getByTestId("owner-cap-warning")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("permission-scope-policy")).toBeVisible();
    await expect(page.getByTestId("permission-scope-table")).toBeVisible();
    const policyEvalResponse = await page.request.fetch(`${server.url}/api/policy/evaluate`, {
      method: "POST",
      headers: { authorization: `Bearer ${server.token}` },
      data: { provider: "claude", surface: "session", role: "agent" },
    });
    expect(policyEvalResponse.ok()).toBe(true);
    const policyEvalBody = (await policyEvalResponse.json()) as Record<string, unknown>;
    expect(policyEvalBody).toMatchObject({
      requestedAutonomy: "auto",
      requestedAutonomySource: "global_default",
      autonomyRestrictions: expect.any(Array),
      allowed: false,
      code: "model_not_allowed",
    });
    const scopeResult = page.getByTestId("permission-scope-result");
    await expect(scopeResult).toHaveAttribute("data-scope-status", "denied");
    await expect(page.getByTestId("permission-scope-effective")).toContainText("model_not_allowed");
    const readOnlyWrites: string[] = [];
    let sessionPolicyEvaluateCalls = 0;
    let inspectingSession = false;
    const onScopeRequest = (req: { method(): string; url(): string }) => {
      if (
        (req.method() === "PATCH" && req.url().includes("/api/settings")) ||
        (req.method() === "PATCH" && req.url().includes("/api/projects/")) ||
        (req.method() === "POST" && req.url().includes("/api/sessions"))
      ) {
        readOnlyWrites.push(`${req.method()} ${req.url()}`);
      }
      if (
        inspectingSession &&
        req.method() === "POST" &&
        req.url().endsWith("/api/policy/evaluate")
      ) {
        sessionPolicyEvaluateCalls += 1;
      }
    };
    const levelLabelKo: Record<string, string> = {
      read_only: "읽기 전용",
      supervised: "먼저 묻기",
      auto: "자동",
      full: "전체 허용",
    };
    page.on("request", onScopeRequest);
    const scopeSelector = page.getByTestId("permission-scope-selector");
    for (const label of ["프로젝트", "대화", "관리 역할", "무인 실행", "전체 기본"]) {
      if (label === "대화") {
        inspectingSession = true;
        const sessionFetch = page.waitForResponse(
          (response) =>
            response.url().includes("/api/sessions?ids=") && response.request().method() === "GET",
          { timeout: 10_000 },
        );
        await scopeSelector.getByRole("button", { name: label }).click();
        const response = await sessionFetch;
        expect(response.ok()).toBe(true);
        const sessionsBody = (await response.json()) as { id: string; effectiveAutonomy: string }[];
        expect(sessionsBody).toHaveLength(1);
        const current = sessionsBody[0];
        if (!current) throw new Error("Missing current session permission");
        expect([careful, free]).toContain(current.id);
        expect(current.effectiveAutonomy).toBe(current.id === free ? "full" : "read_only");
        await expect(scopeResult).toHaveAttribute("data-scope-status", "session_effective");
        await expect(page.getByTestId("permission-scope-requested")).toHaveText("미확인");
        await expect(page.getByTestId("permission-scope-effective")).toHaveText(
          levelLabelKo[current.effectiveAutonomy] ?? current.effectiveAutonomy,
        );
        inspectingSession = false;
        continue;
      }
      const evaluation = page.waitForResponse(
        (response) =>
          response.url().endsWith("/api/policy/evaluate") && response.request().method() === "POST",
        { timeout: 10_000 },
      );
      await scopeSelector.getByRole("button", { name: label }).click();
      const response = await evaluation;
      expect(response.ok()).toBe(true);
      const decision = await response.json();
      expect(typeof decision.allowed).toBe("boolean");
      const expected = decision.allowed ? "confirmed" : "denied";
      expect(decision).toMatchObject({
        requestedAutonomy: expect.any(String),
        requestedAutonomySource: expect.any(String),
        autonomyRestrictions: expect.any(Array),
      });
      await expect(scopeResult).toHaveAttribute("data-scope-status", expected);
    }
    page.off("request", onScopeRequest);
    expect(sessionPolicyEvaluateCalls).toBe(0);
    expect(readOnlyWrites).toEqual([]);
    await expect(page.getByText("읽기 전용은 코딩 작업에서 ‘먼저 묻기’와 같아요.")).toBeVisible();
    await cap.getByRole("button", { name: /^먼저 묻기/ }).click();
    await expect(page.getByTestId("autonomy-cards").getByRole("button")).toHaveCount(4);
    await expect(
      page.getByTestId("autonomy-cards").getByText("실행할 때 먼저 묻기 권한으로 낮춰요."),
    ).toHaveCount(2);
    const sessions = page.getByTestId("settings-open-sessions");
    await expect(sessions).toContainText("1개는 상한보다 높게 저장돼 있어요");

    const limited = await turn("상한을 낮춘 뒤");
    expect(limited).not.toContain("--dangerously-skip-permissions");
    expect(limited).toContain("--permission-prompt-tool");

    await page.goto(`${server.url}/sessions/${free}`);
    await page.locator('button[data-composer-picker="model"]').click();
    const picker = page.locator('[data-composer-picker="permissions"]');
    await expect(picker).toHaveAttribute("data-permission-level", "supervised");
    const levels = page.getByTestId("permissions-menu").getByRole("radio");
    await expect(levels).toHaveCount(4);
    await expect(levels.nth(3)).toHaveAttribute("title", /실행할 때 먼저 묻기 권한으로 낮춰요\./);
    await levels.nth(2).click();
    await expect.poll(async () => (await session(free)).autonomy).toBe("auto");
    expect(await turn("상한보다 높게 고른 뒤")).toContain("--permission-prompt-tool");

    await page.goto(`${server.url}/settings/autonomy`);
    await sessions.getByRole("button", { name: "모두 바꾸기" }).click();
    await expect(sessions).toContainText("1개는 지금보다 권한이 높아져요.");
    await page.setViewportSize({ width: 390, height: 844 });
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
    ).toBe(true);
    await sessions.getByRole("button", { name: "2개 모두 바꾸기" }).click();
    await expect(sessions).toContainText("대화 2개를 먼저 묻기 권한으로 바꿨어요");
    for (const id of [free, careful]) {
      expect((await session(id)).autonomy).toBe("supervised");
    }

    await cap.getByRole("button", { name: /^전체 허용/ }).click();
    await expect(page.getByTestId("owner-cap-warning")).toBeVisible();
    expect(await turn("상한을 다시 올린 뒤")).not.toContain("--dangerously-skip-permissions");
  } finally {
    await server.stop();
  }
});
