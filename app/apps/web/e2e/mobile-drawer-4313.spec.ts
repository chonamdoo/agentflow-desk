import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

type ApiFn = <T>(path: string, data?: unknown, method?: string) => Promise<T>;

async function seedDrawer(api: ApiFn, repoPath: string) {
  const model = { provider: "claude", model: discoveredModel };
  await api(
    "/settings",
    {
      appearance: { language: "ko" },
      providers: { allowlist: [{ ...model, account: "default" }], pm: model, orchestrator: model },
    },
    "PATCH",
  );
  await api("/setup/complete", {});

  const botIds: string[] = [];
  for (let i = 1; i <= 3; i += 1) {
    const { bot } = await api<{ bot: { botId: string } }>("/bots", {
      displayName: `아주긴한글이름의테스트봇${i}`,
      slug: `drawer-bot-${i}`,
      role: "assistant",
      autonomyLevel: 0,
    });
    botIds.push(bot.botId);
  }
  await api("/bots/rooms", {
    title: "긴한글이름공동작업그룹방테스트",
    memberBotIds: botIds,
  });

  const { project } = await api<{ project: { id: string } }>("/projects", {
    source: { type: "local", path: repoPath },
  });
  for (let i = 1; i <= 14; i += 1) {
    await api("/sessions", {
      projectId: project.id,
      ...model,
      role: "agent",
      autonomy: "supervised",
      workKey: `e2e:drawer-4313-${i}`,
      purpose: `모바일 서랍 긴 목록 검증 대화 ${String(i).padStart(2, "0")}`,
      input: { text: `seed ${i}` },
    });
  }
}

async function setVisualViewport(page: Page, height: number | null, offsetTop = 0) {
  await page.evaluate(
    ({ h, top }) => {
      const win = window as unknown as {
        __fakeVv: EventTarget & { height: number; offsetTop: number };
        __kbSim: boolean;
      };
      win.__kbSim = h !== null;
      win.__fakeVv.height = h ?? window.innerHeight;
      win.__fakeVv.offsetTop = h !== null ? top : 0;
      win.__fakeVv.dispatchEvent(new Event("resize"));
    },
    { h: height, top: offsetTop },
  );
}

async function measureDrawer(page: Page) {
  return page.evaluate(() => {
    const drawer = document.querySelector<HTMLElement>('[data-testid="mobile-nav"]');
    const aside = drawer?.querySelector<HTMLElement>('[data-testid="app-sidebar"]');
    const header = drawer?.querySelector<HTMLElement>('[data-testid="sidebar-pinned-header"]');
    const footer = drawer?.querySelector<HTMLElement>('[data-testid="sidebar-pinned-footer"]');
    const closeBtn = drawer?.querySelector<HTMLElement>('[data-testid="mobile-nav-close"]');
    const settingsLink = footer?.querySelector<HTMLElement>('a[href="/settings"]');
    const vp = drawer?.querySelector<HTMLElement>(
      '[data-testid="sidebar-projects"] [data-slot="scroll-area-viewport"]',
    );
    if (!drawer || !aside || !header || !footer || !closeBtn || !settingsLink || !vp) {
      throw new Error("mobile drawer structure missing");
    }

    const round = (v: number) => Math.round(v * 10) / 10;
    const box = (el: Element) => {
      const b = el.getBoundingClientRect();
      return {
        top: round(b.top),
        bottom: round(b.bottom),
        width: round(b.width),
        height: round(b.height),
      };
    };
    const hit = (el: HTMLElement | null) => {
      if (!el) return false;
      const b = el.getBoundingClientRect();
      if (b.width <= 0 || b.height <= 0) return false;
      const found = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
      return Boolean(found && (el === found || el.contains(found)));
    };
    const insideVp = (el: Element | null) => {
      if (!el) return false;
      const b = el.getBoundingClientRect();
      const v = vp.getBoundingClientRect();
      return b.top >= v.top - 1 && b.bottom <= v.bottom + 1;
    };

    const nestedScroll = Array.from(drawer.querySelectorAll<HTMLElement>("*"))
      .filter((el) => {
        if (el === vp) return false;
        const cs = getComputedStyle(el);
        return (
          (cs.overflowY === "auto" || cs.overflowY === "scroll") &&
          el.scrollHeight > el.clientHeight + 1
        );
      })
      .map((el) => el.getAttribute("data-testid") ?? el.tagName);

    const firstRow = vp.querySelector<HTMLElement>('[data-testid="sidebar-tree-root"] a');
    const lastRow =
      Array.from(vp.querySelectorAll<HTMLElement>("[data-sidebar-row]")).at(-1) ?? null;
    const drawerCs = getComputedStyle(drawer);
    const asideCs = getComputedStyle(aside);
    const vpCs = getComputedStyle(vp);

    return {
      drawerCss: { top: drawerCs.top, height: drawerCs.height, maxHeight: drawerCs.maxHeight },
      asidePadBottom: parseFloat(asideCs.paddingBottom),
      asidePadTop: parseFloat(asideCs.paddingTop),
      drawer: box(drawer),
      header: box(header),
      footer: box(footer),
      close: { ...box(closeBtn), hit: hit(closeBtn) },
      settings: { ...box(settingsLink), hit: hit(settingsLink) },
      vpOverflow: { x: vpCs.overflowX, y: vpCs.overflowY, overscrollY: vpCs.overscrollBehaviorY },
      vpScroll: { h: vp.scrollHeight, ch: vp.clientHeight, w: vp.scrollWidth, cw: vp.clientWidth },
      overflowX: {
        drawer: drawer.scrollWidth - drawer.clientWidth,
        aside: aside.scrollWidth - aside.clientWidth,
        doc: document.documentElement.scrollWidth - window.innerWidth,
      },
      nestedScroll,
      firstVisible: insideVp(firstRow),
      lastVisible: insideVp(lastRow),
      lastHit: hit(lastRow),
    };
  });
}

async function requireBox(locator: Locator, label: string) {
  const box = await locator.boundingBox();
  if (!box) throw new Error(`${label} box missing`);
  return box;
}

async function expectPinnedScroll(page: Page, label: string, minPadBottom: number) {
  const vp = page.getByTestId("mobile-nav").locator('[data-slot="scroll-area-viewport"]');
  await vp.evaluate((el) => {
    el.scrollTop = 0;
  });
  const top = await measureDrawer(page);
  await vp.evaluate((el) => {
    el.scrollTop = el.scrollHeight;
  });
  const bot = await measureDrawer(page);

  for (const [phase, m] of [
    ["top", top],
    ["bottom", bot],
  ] as const) {
    expect(m.overflowX, `${label} ${phase} overflowX`).toEqual({ drawer: 0, aside: 0, doc: 0 });
    expect(m.vpScroll.w, `${label} ${phase} vp width`).toBeLessThanOrEqual(m.vpScroll.cw + 1);
    expect(m.vpOverflow, `${label} ${phase} vp overflow`).toEqual({
      x: "hidden",
      y: "scroll",
      overscrollY: "contain",
    });
    expect(m.vpScroll.h, `${label} ${phase} list must overflow`).toBeGreaterThan(m.vpScroll.ch);
    expect(m.nestedScroll, `${label} ${phase} nested scroll`).toEqual([]);
    expect(m.close.hit, `${label} ${phase} close hit`).toBe(true);
    expect(m.close.width, `${label} ${phase} close width`).toBeGreaterThanOrEqual(44);
    expect(m.close.height, `${label} ${phase} close height`).toBeGreaterThanOrEqual(44);
    expect(m.settings.hit, `${label} ${phase} settings hit`).toBe(true);
    expect(m.settings.height, `${label} ${phase} settings height`).toBeGreaterThanOrEqual(44);
    expect(m.asidePadTop, `${label} ${phase} top margin`).toBeGreaterThanOrEqual(8);
    expect(m.asidePadBottom, `${label} ${phase} bottom margin`).toBeGreaterThanOrEqual(
      minPadBottom,
    );
    expect(m.header.top, `${label} ${phase} header top`).toBeGreaterThanOrEqual(m.drawer.top - 0.5);
    expect(m.footer.bottom, `${label} ${phase} footer bottom`).toBeLessThanOrEqual(
      m.drawer.bottom + 0.5,
    );
  }

  expect(top.header, `${label} header fixed`).toEqual(bot.header);
  expect(top.footer, `${label} footer fixed`).toEqual(bot.footer);
  expect(top.firstVisible, `${label} first item reachable`).toBe(true);
  expect(bot.lastVisible, `${label} last item reachable`).toBe(true);
  expect(bot.lastHit, `${label} last item hit`).toBe(true);
  return top;
}

test("mobile drawer keeps header/settings pinned with one scroll area, locks background scroll, and fits landscape keyboard (#4313)", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ pinPath: true, env: withClaudeDiscovery });
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  const page = await context.newPage();
  await page.addInitScript(() => {
    const fakeVv = Object.assign(new EventTarget(), {
      height: window.innerHeight,
      width: window.innerWidth,
      offsetTop: 0,
      offsetLeft: 0,
      pageTop: 0,
      pageLeft: 0,
      scale: 1,
    });
    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      writable: true,
      value: fakeVv,
    });
    const win = window as unknown as { __fakeVv: typeof fakeVv; __kbSim: boolean };
    win.__fakeVv = fakeVv;
    win.__kbSim = false;
    window.addEventListener("resize", () => {
      if (!win.__kbSim) {
        fakeVv.height = window.innerHeight;
        fakeVv.width = window.innerWidth;
        fakeVv.offsetTop = 0;
      }
    });
  });

  const api: ApiFn = async (path, data, method = data ? "POST" : "GET") => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(res.ok(), `${method} ${path} (${res.status()})`).toBeTruthy();
    return res.json();
  };

  try {
    await page.goto(server.launchUrl);
    await seedDrawer(api, server.repo);
    await page.goto(`${server.url}/inbox`);
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();

    const drawer = page.getByTestId("mobile-nav");
    const closeDrawer = async () => {
      await drawer.getByTestId("mobile-nav-close").tap();
      await expect(drawer).toHaveCount(0);
    };

    for (const [label, width, height] of [
      ["320x740", 320, 740],
      ["280x653-folded", 280, 653],
    ] as const) {
      await page.setViewportSize({ width, height });
      await page.getByTestId("mobile-nav-button").tap();
      await expect(drawer).toBeVisible();
      await drawer.getByTestId("sidebar-tools-btn").tap();
      await expect(drawer.getByTestId("sidebar-tools-panel")).toBeVisible();
      await expectPinnedScroll(page, label, 12);
      await closeDrawer();
    }

    await page.setViewportSize({ width: 390, height: 844 });
    const inboxScroll = page.getByTestId("inbox-scroll");
    await expect(inboxScroll).toBeVisible();
    const bgScrollable = await inboxScroll.evaluate((el) => {
      const spacer = document.createElement("div");
      spacer.setAttribute("data-probe-spacer", "true");
      spacer.style.height = "2000px";
      spacer.style.flexShrink = "0";
      el.appendChild(spacer);
      return el.scrollHeight > el.clientHeight + 100;
    });
    expect(bgScrollable, "background inbox must be scrollable").toBe(true);

    await page.getByTestId("mobile-nav-button").tap();
    await expect(drawer).toBeVisible();

    const vp = drawer.locator('[data-slot="scroll-area-viewport"]');
    await vp.evaluate((el) => {
      el.scrollTop = 0;
    });
    const vpBox = await requireBox(vp, "viewport");
    const headerBox = await requireBox(drawer.getByTestId("sidebar-pinned-header"), "header");
    const overlayBox = await requireBox(page.locator('[data-slot="sheet-overlay"]'), "overlay");

    await page.mouse.move(vpBox.x + vpBox.width / 2, vpBox.y + vpBox.height / 2);
    await page.mouse.wheel(0, 400);
    await expect.poll(() => vp.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);

    await vp.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await page.mouse.wheel(0, 800);
    await page.mouse.move(headerBox.x + headerBox.width / 2, headerBox.y + headerBox.height / 2);
    await page.mouse.wheel(0, 500);
    await page.mouse.move(
      overlayBox.x + overlayBox.width - 5,
      overlayBox.y + overlayBox.height / 2,
    );
    await page.mouse.wheel(0, 500);

    await expect
      .poll(() =>
        page.evaluate(() => ({
          locked: document.body.getAttribute("data-scroll-locked"),
          bodyOverflow: getComputedStyle(document.body).overflow,
          docTop: document.documentElement.scrollTop,
          bgTop:
            document.querySelector<HTMLElement>('[data-testid="inbox-scroll"]')?.scrollTop ?? -1,
        })),
      )
      .toEqual({ locked: "1", bodyOverflow: "hidden", docTop: 0, bgTop: 0 });

    await closeDrawer();
    const inboxBox = await requireBox(inboxScroll, "inbox scroll");
    await page.mouse.move(inboxBox.x + inboxBox.width / 2, inboxBox.y + inboxBox.height / 2);
    await page.mouse.wheel(0, 400);
    await expect.poll(() => inboxScroll.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
    await inboxScroll.evaluate((el) => {
      el.scrollTop = 0;
      el.querySelector("[data-probe-spacer]")?.remove();
    });

    await page.setViewportSize({ width: 844, height: 390 });
    await page.getByTestId("mobile-nav-button").tap();
    await expect(drawer).toBeVisible();
    for (const [label, kbHeight, offsetTop] of [
      ["landscape-kb-200-top0", 200, 0],
      ["landscape-kb-200-top16", 200, 16],
    ] as const) {
      await setVisualViewport(page, kbHeight, offsetTop);
      await expect(drawer).toHaveAttribute("data-keyboard-open", "true");
      const measured = await expectPinnedScroll(page, label, 8);
      expect(measured.drawerCss, `${label} css`).toEqual({
        top: `${offsetTop}px`,
        height: `${kbHeight}px`,
        maxHeight: `${kbHeight}px`,
      });
    }
    await setVisualViewport(page, null);
    await expect(drawer).not.toHaveAttribute("data-keyboard-open", "true");
    await closeDrawer();
  } finally {
    await context.close();
    await server.stop();
  }
});
