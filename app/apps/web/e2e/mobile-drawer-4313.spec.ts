import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const fakeProvider = `
import { createInterface } from "node:readline";
const args = process.argv.slice(2);
const out = (value) => console.log(JSON.stringify(value));
if (args.includes("--version")) { console.log("claude 2.1.300"); process.exit(0); }
if (args[0] === "auth") {
  out({ loggedIn: true, authMethod: "oauth", email: "drawer-4313@example.test" });
  process.exit(0);
}
for await (const _line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  break;
}
out({ type: "assistant", message: { id: "m-" + process.pid, role: "assistant", model: "claude-fable-5-2", content: [{ type: "text", text: "ok" }] } });
out({ type: "result", subtype: "success", session_id: "s-" + process.pid, result: "ok" });
process.exit(0);
`;

async function seedLongDrawer(
  api: <T>(path: string, data?: unknown, method?: string) => Promise<T>,
  repoPath: string,
) {
  const model = { provider: "claude", model: discoveredModel };
  await api(
    "/settings",
    {
      appearance: { language: "ko" },
      providers: {
        allowlist: [{ ...model, account: "default" }],
        pm: model,
        orchestrator: model,
      },
    },
    "PATCH",
  );
  await api("/setup/complete", {});

  const botIds: string[] = [];
  for (let i = 1; i <= 6; i += 1) {
    const bot = await api<{ bot: { botId: string } }>("/bots", {
      displayName: `아주긴한글이름의테스트봇번호${i}확인용`,
      slug: `drawer-bot-${i}-${Date.now()}`,
      role: "assistant",
      autonomyLevel: 0,
    });
    botIds.push(bot.bot.botId);
  }

  for (let i = 1; i <= 3; i += 1) {
    await api("/bots/rooms", {
      title: `긴한글이름공동작업그룹방${i}테스트`,
      memberBotIds: botIds.slice(0, 3),
    });
  }

  const created = await api<{ project: { id: string } }>("/projects", {
    source: { type: "local", path: repoPath },
  });
  const projectId = created.project.id;

  for (let i = 1; i <= 20; i += 1) {
    await api<{ status: string; sessionId: string }>("/sessions", {
      projectId,
      ...model,
      role: "agent",
      autonomy: "supervised",
      workKey: `e2e:drawer-4313-${i}-${Date.now()}`,
      purpose: `모바일 서랍 긴 목록 검증 대화 항목 ${String(i).padStart(2, "0")}`,
      input: { text: `seed ${i}` },
    });
  }

  return { projectId };
}

interface BoxRect {
  top: number;
  bottom: number;
  left: number;
  right: number;
  width: number;
  height: number;
}

interface DrawerMetrics {
  keyboardOpenAttr: string | null;
  drawerCssTop: string;
  drawerCssHeight: string;
  drawerCssMaxHeight: string;
  drawerRect: BoxRect;
  headerRect: BoxRect;
  footerRect: BoxRect;
  closeBtnRect: BoxRect;
  closeBtnHit: boolean;
  settingsLinkRect: BoxRect;
  settingsLinkHit: boolean;
  viewportRect: BoxRect;
  viewportOverflowX: string;
  viewportOverflowY: string;
  viewportOverscroll: string;
  viewportScrollHeight: number;
  viewportClientHeight: number;
  viewportScrollWidth: number;
  viewportClientWidth: number;
  drawerOverflowX: number;
  asideOverflowX: number;
  docOverflowX: number;
  scrollableDescendants: Array<{
    tag: string;
    testId: string | null;
    overflowY: string;
    scrollHeight: number;
    clientHeight: number;
  }>;
  firstItemVisibleInVp: boolean;
  lastItemVisibleInVp: boolean;
  lastItemHit: boolean;
}

async function measureDrawer(page: Page): Promise<DrawerMetrics> {
  return page.evaluate(() => {
    const drawer = document.querySelector<HTMLElement>('[data-testid="mobile-nav"]');
    const aside = drawer?.querySelector<HTMLElement>('[data-testid="app-sidebar"]');
    const header = drawer?.querySelector<HTMLElement>('[data-testid="sidebar-pinned-header"]');
    const footer = drawer?.querySelector<HTMLElement>('[data-testid="sidebar-pinned-footer"]');
    const closeBtn = drawer?.querySelector<HTMLElement>('[data-testid="mobile-nav-close"]');
    const settingsLink = footer?.querySelector<HTMLElement>('a[href="/settings"]');
    const scrollRoot = drawer?.querySelector<HTMLElement>('[data-testid="sidebar-projects"]');
    const viewport = scrollRoot?.querySelector<HTMLElement>('[data-slot="scroll-area-viewport"]');
    if (!drawer || !aside || !header || !footer || !closeBtn || !settingsLink || !viewport) {
      throw new Error("mobile drawer structure missing");
    }

    const r = (el: Element): BoxRect => {
      const b = el.getBoundingClientRect();
      return {
        top: Math.round(b.top * 10) / 10,
        bottom: Math.round(b.bottom * 10) / 10,
        left: Math.round(b.left * 10) / 10,
        right: Math.round(b.right * 10) / 10,
        width: Math.round(b.width * 10) / 10,
        height: Math.round(b.height * 10) / 10,
      };
    };

    const scrollableDescendants: DrawerMetrics["scrollableDescendants"] = [];
    for (const el of drawer.querySelectorAll<HTMLElement>("*")) {
      if (el === viewport) continue;
      const cs = getComputedStyle(el);
      if (
        (cs.overflowY === "auto" || cs.overflowY === "scroll") &&
        el.scrollHeight > el.clientHeight + 1
      ) {
        scrollableDescendants.push({
          tag: el.tagName,
          testId: el.getAttribute("data-testid"),
          overflowY: cs.overflowY,
          scrollHeight: el.scrollHeight,
          clientHeight: el.clientHeight,
        });
      }
    }

    const hitInside = (el: HTMLElement | null) => {
      if (!el) return false;
      const b = el.getBoundingClientRect();
      if (b.width <= 0 || b.height <= 0) return false;
      const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
      return Boolean(hit && (el === hit || el.contains(hit)));
    };

    const vpRect = viewport.getBoundingClientRect();
    const firstItem = viewport.querySelector<HTMLElement>('[data-testid="sidebar-tree-root"] a');
    const rowItems = Array.from(viewport.querySelectorAll<HTMLElement>("[data-sidebar-row]"));
    const lastItem = rowItems.at(-1) ?? null;

    const drawerCs = getComputedStyle(drawer);
    const vpCs = getComputedStyle(viewport);

    return {
      keyboardOpenAttr: drawer.getAttribute("data-keyboard-open"),
      drawerCssTop: drawerCs.top,
      drawerCssHeight: drawerCs.height,
      drawerCssMaxHeight: drawerCs.maxHeight,
      drawerRect: r(drawer),
      headerRect: r(header),
      footerRect: r(footer),
      closeBtnRect: r(closeBtn),
      closeBtnHit: hitInside(closeBtn),
      settingsLinkRect: r(settingsLink),
      settingsLinkHit: hitInside(settingsLink),
      viewportRect: r(viewport),
      viewportOverflowX: vpCs.overflowX,
      viewportOverflowY: vpCs.overflowY,
      viewportOverscroll: vpCs.overscrollBehaviorY,
      viewportScrollHeight: viewport.scrollHeight,
      viewportClientHeight: viewport.clientHeight,
      viewportScrollWidth: viewport.scrollWidth,
      viewportClientWidth: viewport.clientWidth,
      drawerOverflowX: drawer.scrollWidth - drawer.clientWidth,
      asideOverflowX: aside.scrollWidth - aside.clientWidth,
      docOverflowX: document.documentElement.scrollWidth - window.innerWidth,
      scrollableDescendants,
      firstItemVisibleInVp: Boolean(
        firstItem &&
          firstItem.getBoundingClientRect().top >= vpRect.top - 1 &&
          firstItem.getBoundingClientRect().bottom <= vpRect.bottom + 1,
      ),
      lastItemVisibleInVp: Boolean(
        lastItem &&
          lastItem.getBoundingClientRect().top >= vpRect.top - 1 &&
          lastItem.getBoundingClientRect().bottom <= vpRect.bottom + 1,
      ),
      lastItemHit: hitInside(lastItem),
    };
  });
}

function assertDrawerInvariants(top: DrawerMetrics, bottom: DrawerMetrics, label: string) {
  for (const [phase, m] of [
    ["top", top],
    ["bottom", bottom],
  ] as const) {
    expect(m.drawerOverflowX, `${label} ${phase} drawer overflowX`).toBeLessThanOrEqual(0);
    expect(m.asideOverflowX, `${label} ${phase} aside overflowX`).toBeLessThanOrEqual(0);
    expect(m.docOverflowX, `${label} ${phase} doc overflowX`).toBeLessThanOrEqual(0);
    expect(m.viewportScrollWidth, `${label} ${phase} viewport scrollWidth`).toBeLessThanOrEqual(
      m.viewportClientWidth + 1,
    );
    expect(m.viewportOverflowX, `${label} ${phase} viewport overflowX`).toBe("hidden");
    expect(m.viewportOverflowY, `${label} ${phase} viewport overflowY`).toMatch(/auto|scroll/);
    expect(m.viewportOverscroll, `${label} ${phase} viewport overscrollY`).toBe("contain");
    expect(m.viewportScrollHeight, `${label} ${phase} list must overflow`).toBeGreaterThan(
      m.viewportClientHeight,
    );
    expect(m.scrollableDescendants, `${label} ${phase} single scroll area`).toEqual([]);
    expect(m.closeBtnHit, `${label} ${phase} close hit-testable`).toBe(true);
    expect(m.closeBtnRect.width, `${label} ${phase} close width`).toBeGreaterThanOrEqual(44);
    expect(m.closeBtnRect.height, `${label} ${phase} close height`).toBeGreaterThanOrEqual(44);
    expect(m.settingsLinkHit, `${label} ${phase} settings hit-testable`).toBe(true);
    expect(m.settingsLinkRect.height, `${label} ${phase} settings height`).toBeGreaterThanOrEqual(
      44,
    );
    expect(m.headerRect.top, `${label} ${phase} header inside drawer`).toBeGreaterThanOrEqual(
      m.drawerRect.top - 0.5,
    );
    expect(m.footerRect.bottom, `${label} ${phase} footer inside drawer`).toBeLessThanOrEqual(
      m.drawerRect.bottom + 0.5,
    );
  }

  expect(Math.abs(top.headerRect.top - bottom.headerRect.top), `${label} header top fixed`).toBe(0);
  expect(
    Math.abs(top.headerRect.bottom - bottom.headerRect.bottom),
    `${label} header bottom fixed`,
  ).toBe(0);
  expect(Math.abs(top.footerRect.top - bottom.footerRect.top), `${label} footer top fixed`).toBe(0);
  expect(
    Math.abs(top.footerRect.bottom - bottom.footerRect.bottom),
    `${label} footer bottom fixed`,
  ).toBe(0);
  expect(top.firstItemVisibleInVp, `${label} first item reachable at top`).toBe(true);
  expect(bottom.lastItemVisibleInVp, `${label} last item reachable at bottom`).toBe(true);
  expect(bottom.lastItemHit, `${label} last item hit-testable at bottom`).toBe(true);
}

test.describe("mobile web drawer scroll invariants (#4313)", () => {
  test("keeps header and settings fixed with one scroll region at 320px/280px, locks background scroll, and stays reachable with landscape keyboard", async ({
    browser,
  }) => {
    test.setTimeout(150_000);
    const server = await startE2eServer({
      pinPath: true,
      env(base, env) {
        const dir = join(base, "drawer-4313-provider");
        mkdirSync(dir);
        const script = join(dir, "provider.mjs");
        const cli = join(dir, "claude");
        writeFileSync(script, fakeProvider);
        const command = [process.execPath, script]
          .map((p) => `'${p.replaceAll("'", "'\\''")}'`)
          .join(" ");
        writeFileSync(cli, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
        chmodSync(cli, 0o755);
        return {
          ...withClaudeDiscovery(base, env),
          AFDESK_TEST_PROVIDER_BIN: cli,
          PATH: `${dir}:${env.PATH}`,
        };
      },
    });

    const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      isMobile: true,
    });
    const page = await context.newPage();
    await page.addInitScript(() => {
      const fakeVv = new EventTarget() as EventTarget & {
        height: number;
        width: number;
        offsetTop: number;
        offsetLeft: number;
        pageTop: number;
        pageLeft: number;
        scale: number;
      };
      fakeVv.height = window.innerHeight;
      fakeVv.width = window.innerWidth;
      fakeVv.offsetTop = 0;
      fakeVv.offsetLeft = 0;
      fakeVv.pageTop = 0;
      fakeVv.pageLeft = 0;
      fakeVv.scale = 1;
      Object.defineProperty(window, "visualViewport", {
        configurable: true,
        writable: true,
        value: fakeVv,
      });
      (window as unknown as { __fakeVv: typeof fakeVv; __kbSim?: boolean }).__fakeVv = fakeVv;
      window.addEventListener("resize", () => {
        if (!(window as unknown as { __kbSim?: boolean }).__kbSim) {
          fakeVv.height = window.innerHeight;
          fakeVv.width = window.innerWidth;
          fakeVv.offsetTop = 0;
        }
      });
    });

    const api = async <T>(path: string, data?: unknown, method = data ? "POST" : "GET") => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(res.ok(), `${method} ${path} (${res.status()})`).toBeTruthy();
      return (await res.json()) as T;
    };

    try {
      await page.goto(server.launchUrl);
      await seedLongDrawer(api, server.repo);
      await page.goto(`${server.url}/inbox`);
      await expect(page.getByTestId("mobile-nav-button")).toBeVisible();

      for (const c of [
        { label: "320x740", width: 320, height: 740 },
        { label: "280x653-folded", width: 280, height: 653 },
      ]) {
        await page.setViewportSize({ width: c.width, height: c.height });
        await page.getByTestId("mobile-nav-button").tap();
        const drawer = page.getByTestId("mobile-nav");
        await expect(drawer).toBeVisible();
        await drawer.getByTestId("sidebar-tools-btn").tap();
        await expect(drawer.getByTestId("sidebar-tools-panel")).toBeVisible();

        const vp = drawer.locator('[data-slot="scroll-area-viewport"]');
        await vp.evaluate((el) => {
          el.scrollTop = 0;
        });
        const topState = await measureDrawer(page);
        await vp.evaluate((el) => {
          el.scrollTop = el.scrollHeight;
        });
        const bottomState = await measureDrawer(page);

        assertDrawerInvariants(topState, bottomState, c.label);

        await drawer.getByTestId("mobile-nav-close").tap();
        await expect(drawer).toHaveCount(0);
      }

      await page.setViewportSize({ width: 390, height: 844 });
      await page.goto(`${server.url}/inbox`);
      await expect(page.getByTestId("inbox-scroll")).toBeVisible();
      const bgScrollable = await page.evaluate(() => {
        const scroller = document.querySelector<HTMLElement>('[data-testid="inbox-scroll"]');
        if (!scroller) return false;
        const spacer = document.createElement("div");
        spacer.setAttribute("data-probe-spacer", "true");
        spacer.style.height = "2000px";
        spacer.style.flexShrink = "0";
        scroller.appendChild(spacer);
        return scroller.scrollHeight > scroller.clientHeight + 100;
      });
      expect(bgScrollable).toBe(true);

      await page.getByTestId("mobile-nav-button").tap();
      const drawerLock = page.getByTestId("mobile-nav");
      await expect(drawerLock).toBeVisible();

      const overlayBox = await page.locator('[data-slot="sheet-overlay"]').boundingBox();
      if (overlayBox) {
        await page.mouse.move(overlayBox.x + overlayBox.width - 5, overlayBox.y + 200);
        await page.mouse.wheel(0, 500);
      }
      const headerBox = await drawerLock.getByTestId("sidebar-pinned-header").boundingBox();
      if (headerBox) {
        await page.mouse.move(headerBox.x + 60, headerBox.y + 20);
        await page.mouse.wheel(0, 500);
      }
      const drawerVp = drawerLock.locator('[data-slot="scroll-area-viewport"]');
      await drawerVp.evaluate((el) => {
        el.scrollTop = el.scrollHeight;
      });
      const vpBox = await drawerVp.boundingBox();
      if (vpBox) {
        await page.mouse.move(vpBox.x + vpBox.width / 2, vpBox.y + vpBox.height / 2);
        await page.mouse.wheel(0, 800);
      }

      const bgAfter = await page.evaluate(() => ({
        docScrollTop: document.documentElement.scrollTop,
        bodyDataScrollLocked: document.body.getAttribute("data-scroll-locked"),
        bodyOverflow: getComputedStyle(document.body).overflow,
        inboxScrollTop:
          document.querySelector<HTMLElement>('[data-testid="inbox-scroll"]')?.scrollTop ?? -1,
      }));
      expect(bgAfter.bodyDataScrollLocked).toBe("1");
      expect(bgAfter.bodyOverflow).toBe("hidden");
      expect(bgAfter.docScrollTop).toBe(0);
      expect(bgAfter.inboxScrollTop).toBe(0);

      await drawerLock.getByTestId("mobile-nav-close").tap();
      await expect(drawerLock).toHaveCount(0);
      await page.evaluate(() => {
        document.querySelector("[data-probe-spacer]")?.remove();
      });

      await page.setViewportSize({ width: 844, height: 390 });
      await page.getByTestId("mobile-nav-button").tap();
      const landDrawer = page.getByTestId("mobile-nav");
      await expect(landDrawer).toBeVisible();

      for (const kb of [
        { label: "landscape-kb-200-top0", height: 200, offsetTop: 0 },
        { label: "landscape-kb-200-top16", height: 200, offsetTop: 16 },
      ]) {
        await page.evaluate(({ height, offsetTop }) => {
          (window as unknown as { __kbSim?: boolean }).__kbSim = true;
          const vv = (
            window as unknown as {
              __fakeVv: EventTarget & { height: number; offsetTop: number };
            }
          ).__fakeVv;
          vv.height = height;
          vv.offsetTop = offsetTop;
          vv.dispatchEvent(new Event("resize"));
        }, kb);
        await expect(landDrawer).toHaveAttribute("data-keyboard-open", "true");
        const vp = landDrawer.locator('[data-slot="scroll-area-viewport"]');
        await vp.evaluate((el) => {
          el.scrollTop = 0;
        });
        const topKb = await measureDrawer(page);
        await vp.evaluate((el) => {
          el.scrollTop = el.scrollHeight;
        });
        const botKb = await measureDrawer(page);

        expect(topKb.drawerCssHeight, `${kb.label} height`).toBe(`${kb.height}px`);
        expect(topKb.drawerCssMaxHeight, `${kb.label} maxHeight`).toBe(`${kb.height}px`);
        expect(topKb.drawerCssTop, `${kb.label} top`).toBe(`${kb.offsetTop}px`);
        assertDrawerInvariants(topKb, botKb, kb.label);
      }

      await page.evaluate(() => {
        (window as unknown as { __kbSim?: boolean }).__kbSim = false;
        const vv = (
          window as unknown as {
            __fakeVv: EventTarget & { height: number; offsetTop: number };
          }
        ).__fakeVv;
        vv.height = 390;
        vv.offsetTop = 0;
        vv.dispatchEvent(new Event("resize"));
      });
      await expect(landDrawer).not.toHaveAttribute("data-keyboard-open", "true");
      await landDrawer.getByTestId("mobile-nav-close").tap();
      await expect(landDrawer).toHaveCount(0);
    } finally {
      await context.close();
      await server.stop();
    }
  });
});
