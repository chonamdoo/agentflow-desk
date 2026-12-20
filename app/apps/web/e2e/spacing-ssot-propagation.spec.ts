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

async function finishAnimations(page: Page) {
  await page.evaluate(() => {
    for (const anim of document.getAnimations()) {
      if (anim.playbackRate > 0 && Number.isFinite(anim.effect?.getComputedTiming().endTime)) {
        anim.finish();
      }
    }
  });
}

test("DS2 Web A2UI spacing follows :root --s*u mutations with 0px baseline drift across light and dark themes", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await authenticate(page);

  const botRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/bots`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {
      displayName: "DS2 Spacing E2E Bot",
      role: "qa",
      kind: "assistant",
      autonomyLevel: 1,
    },
  });
  expect(botRes.status()).toBeLessThan(300);
  const botJson = (await botRes.json()) as { bot?: { botId?: string }; botId?: string };
  const botId = botJson.bot?.botId ?? botJson.botId ?? "";
  expect(botId).toBeTruthy();

  const blocks = [
    {
      blockId: "blk-ds2-e2e-form",
      content: {
        blockId: "blk-ds2-e2e-form",
        kind: "form",
        title: "여백 연동 폼",
        subtitle: "원본 변수 연동 확인",
        fields: [{ name: "env", label: "대상 환경", defaultValue: "staging" }],
        submitLabel: "검토 요청",
      },
    },
    {
      blockId: "blk-ds2-e2e-choice",
      content: {
        blockId: "blk-ds2-e2e-choice",
        kind: "choice_list",
        title: "여백 연동 선택지",
        items: [
          {
            id: "opt-a",
            label: "안 A",
            detail: "기본 세부 설명",
            impact: [
              {
                text: "영향 범위 근거",
                evidence: [{ kind: "file_line", path: "src/app.tsx", line: 10 }],
              },
            ],
          },
          { id: "opt-b", label: "안 B", detail: "대안 설명" },
        ],
        unverified: [{ text: "미확인 항목", optionId: "opt-a", field: "impact" }],
      },
    },
    {
      blockId: "blk-ds2-e2e-preview",
      content: {
        blockId: "blk-ds2-e2e-preview",
        kind: "preview_card",
        title: "여백 연동 프리뷰",
        description: "프리뷰 카드 설명",
        url: "https://example.com/preview",
        statusText: "준비됨",
      },
    },
  ];

  for (const payload of blocks) {
    const res = await page.request.fetch(
      `${env("CODEDEN_E2E_URL")}/api/bots/${encodeURIComponent(botId)}/genui`,
      {
        method: "POST",
        headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
        data: payload,
      },
    );
    expect(res.status()).toBe(201);
  }

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${encodeURIComponent(botId)}`);
  await expect(page.locator('[data-slot="genui-form"]')).toBeVisible();
  await expect(page.locator('[data-slot="genui-choice-list"]')).toBeVisible();
  await expect(page.locator('[data-slot="genui-preview-card"]')).toBeVisible();

  const readMetrics = async () => {
    await finishAnimations(page);
    return page.evaluate(() => {
      const frame = document.querySelector('[data-slot="genui-frame"]');
      const form = document.querySelector('[data-slot="genui-form"]');
      const formFooter = form?.querySelector("div:last-of-type");
      const choiceBtn = document.querySelector('[data-slot="genui-choice-list"] button');
      const unverified = document.querySelector('[data-slot="decision-unverified"]');
      const previewBody = document.querySelector(
        '[data-slot="genui-preview-card"] > div:nth-child(2)',
      );
      const previewHeader = previewBody?.querySelector("div");
      const pick = (el: Element | null | undefined) => {
        if (!el) return null;
        const cs = getComputedStyle(el);
        const rect = el.getBoundingClientRect();
        return {
          gap: cs.gap,
          paddingTop: Number.parseFloat(cs.paddingTop),
          paddingBottom: Number.parseFloat(cs.paddingBottom),
          paddingLeft: Number.parseFloat(cs.paddingLeft),
          paddingRight: Number.parseFloat(cs.paddingRight),
          marginTop: Number.parseFloat(cs.marginTop),
          height: Math.round(rect.height * 100) / 100,
        };
      };
      return {
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
        frame: pick(frame),
        form: pick(form),
        formFooter: pick(formFooter),
        choiceBtn: pick(choiceBtn),
        unverified: pick(unverified),
        previewBody: pick(previewBody),
        previewHeader: pick(previewHeader),
      };
    });
  };

  for (const theme of ["light", "dark"] as const) {
    await page.evaluate((mode) => {
      document.documentElement.dataset.theme = mode;
      document.documentElement.classList.toggle("dark", mode === "dark");
    }, theme);

    const before = await readMetrics();
    expect(before.overflowX).toBeLessThanOrEqual(0);
    expect(before.frame?.paddingTop).toBe(14);
    expect(before.frame?.paddingBottom).toBe(15);
    expect(
      Math.abs((before.frame?.paddingTop ?? 0) - (before.frame?.paddingBottom ?? 0)),
    ).toBeLessThanOrEqual(1.5);
    expect(before.form?.gap).toBe("12px");
    expect(before.formFooter?.marginTop).toBe(4);
    expect(before.formFooter?.gap).toBe("12px");
    expect(before.choiceBtn?.paddingTop).toBe(8);
    expect(before.choiceBtn?.paddingBottom).toBe(8);
    expect(before.choiceBtn?.paddingLeft).toBe(12);
    expect(before.choiceBtn?.paddingRight).toBe(12);
    expect(before.choiceBtn?.gap).toBe("10px");
    expect(before.choiceBtn?.height).toBeGreaterThanOrEqual(44);
    expect(before.unverified?.paddingTop).toBe(8);
    expect(before.unverified?.gap).toBe("6px");
    expect(before.previewBody?.paddingTop).toBe(12);
    expect(before.previewBody?.paddingBottom).toBe(12);
    expect(before.previewBody?.paddingLeft).toBe(12);
    expect(before.previewBody?.paddingRight).toBe(12);
    expect(before.previewHeader?.gap).toBe("8px");

    await page.evaluate(() => {
      document.documentElement.style.setProperty("--s1u", "10px");
      document.documentElement.style.setProperty("--s2u", "18px");
      document.documentElement.style.setProperty("--s3u", "26px");
      document.documentElement.style.setProperty("--s4u", "34px");
    });

    const mutated = await readMetrics();
    expect(mutated.form?.gap).toBe("26px");
    expect(mutated.formFooter?.marginTop).toBe(10);
    expect(mutated.formFooter?.gap).toBe("26px");
    expect(mutated.choiceBtn?.paddingTop).toBe(18);
    expect(mutated.choiceBtn?.paddingBottom).toBe(18);
    expect(mutated.choiceBtn?.paddingLeft).toBe(26);
    expect(mutated.choiceBtn?.paddingRight).toBe(26);
    expect(mutated.choiceBtn?.gap).toBe("10px");
    expect(mutated.unverified?.paddingTop).toBe(18);
    expect(mutated.unverified?.gap).toBe("6px");
    expect(mutated.previewBody?.paddingTop).toBe(26);
    expect(mutated.previewBody?.paddingBottom).toBe(26);
    expect(mutated.previewBody?.paddingLeft).toBe(26);
    expect(mutated.previewBody?.paddingRight).toBe(26);
    expect(mutated.previewHeader?.gap).toBe("18px");

    await page.evaluate(() => {
      document.documentElement.style.removeProperty("--s1u");
      document.documentElement.style.removeProperty("--s2u");
      document.documentElement.style.removeProperty("--s3u");
      document.documentElement.style.removeProperty("--s4u");
    });

    const restored = await readMetrics();
    expect(restored.form?.height).toBe(before.form?.height);
    expect(restored.choiceBtn?.height).toBe(before.choiceBtn?.height);
    expect(restored.previewBody?.height).toBe(before.previewBody?.height);
  }

  expect(pageErrors).toEqual([]);
});

test("DS2 Web settings surfaces and shared spacing utilities follow :root --s*u mutations while preserving non-grid padding", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await authenticate(page);

  await page.goto(`${env("CODEDEN_E2E_URL")}/settings/providers`);
  await expect(page.getByTestId("provider-accounts-section")).toBeVisible();
  await expect(page.getByTestId("http-endpoint-hosts-section")).toBeVisible();
  await finishAnimations(page);

  const readProviders = () =>
    page.evaluate(() => {
      const header = document.querySelector('[data-testid="settings-account-actions"]');
      const row = document.querySelector(
        '[data-testid="http-endpoint-hosts-section"] .card > .set-option',
      );
      const headerCs = header ? getComputedStyle(header) : null;
      const rowCs = row ? getComputedStyle(row) : null;
      return {
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
        headerGap: headerCs?.gap ?? null,
        rowGap: rowCs?.gap ?? null,
        rowPadTop: rowCs ? Number.parseFloat(rowCs.paddingTop) : null,
        rowPadBottom: rowCs ? Number.parseFloat(rowCs.paddingBottom) : null,
        rowPadLeft: rowCs ? Number.parseFloat(rowCs.paddingLeft) : null,
      };
    });

  const providersBefore = await readProviders();
  expect(providersBefore.overflowX).toBeLessThanOrEqual(0);
  expect(providersBefore.headerGap).toBe("8px");
  expect(providersBefore.rowGap).toBe("20px");
  expect(providersBefore.rowPadTop).toBe(14);
  expect(providersBefore.rowPadBottom).toBe(14);
  expect(providersBefore.rowPadLeft).toBe(16);
  expect(
    Math.abs((providersBefore.rowPadTop ?? 0) - (providersBefore.rowPadBottom ?? 0)),
  ).toBeLessThanOrEqual(1.5);

  await page.evaluate(() => {
    document.documentElement.style.setProperty("--s2u", "18px");
    document.documentElement.style.setProperty("--s5u", "38px");
  });

  const providersMutated = await readProviders();
  expect(providersMutated.headerGap).toBe("18px");
  expect(providersMutated.rowGap).toBe("38px");
  expect(providersMutated.rowPadTop).toBe(14);
  expect(providersMutated.rowPadLeft).toBe(16);

  await page.evaluate(() => {
    document.documentElement.style.removeProperty("--s2u");
    document.documentElement.style.removeProperty("--s5u");
  });

  await page.goto(`${env("CODEDEN_E2E_URL")}/settings/autonomy`);
  await expect(page.getByTestId("autonomy-cards")).toBeVisible();
  await finishAnimations(page);

  const readAutonomy = () =>
    page.evaluate(() => {
      const grid = document.querySelector('[data-testid="autonomy-cards"]');
      const desc = grid?.querySelector("button span.t-2xs");
      const gridCs = grid ? getComputedStyle(grid) : null;
      const descCs = desc ? getComputedStyle(desc) : null;
      return {
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
        gridGap: gridCs?.gap ?? null,
        gridPadTop: gridCs ? Number.parseFloat(gridCs.paddingTop) : null,
        gridPadBottom: gridCs ? Number.parseFloat(gridCs.paddingBottom) : null,
        descMarginTop: descCs ? Number.parseFloat(descCs.marginTop) : null,
      };
    });

  const autonomyBefore = await readAutonomy();
  expect(autonomyBefore.overflowX).toBeLessThanOrEqual(0);
  expect(autonomyBefore.gridGap).toBe("12px");
  expect(autonomyBefore.gridPadTop).toBe(16);
  expect(autonomyBefore.gridPadBottom).toBe(16);
  expect(autonomyBefore.descMarginTop).toBe(8);

  await page.evaluate(() => {
    document.documentElement.style.setProperty("--s2u", "18px");
    document.documentElement.style.setProperty("--s3u", "26px");
    document.documentElement.style.setProperty("--s4u", "34px");
    document.documentElement.style.setProperty("--s5u", "38px");
    document.documentElement.style.setProperty("--s6u", "44px");
  });

  const autonomyMutated = await readAutonomy();
  expect(autonomyMutated.gridGap).toBe("26px");
  expect(autonomyMutated.gridPadTop).toBe(34);
  expect(autonomyMutated.descMarginTop).toBe(18);

  const bundleUtilities = await page.evaluate(() => {
    const probe = document.createElement("div");
    probe.className = "flex p-[var(--s4u)] gap-[var(--s4u)] ml-[var(--s6u)]";
    document.body.appendChild(probe);
    const cs4 = getComputedStyle(probe);
    const p4 = cs4.paddingTop;
    const g4 = cs4.gap;
    const m6 = cs4.marginLeft;
    probe.className = "p-[var(--s5u)]";
    const p5 = getComputedStyle(probe).paddingTop;
    probe.remove();
    return { p4, g4, m6, p5 };
  });

  expect(bundleUtilities).toEqual({
    p4: "34px",
    g4: "34px",
    m6: "44px",
    p5: "38px",
  });

  expect(pageErrors).toEqual([]);
});
