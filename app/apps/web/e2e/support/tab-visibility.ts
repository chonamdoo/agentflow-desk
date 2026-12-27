import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type Browser, type BrowserContext, chromium, expect, type Page } from "@playwright/test";

interface RealVisibilitySession {
  readonly browser: Browser;
  readonly page: Page;
  hide(): Promise<number>;
  reveal(): Promise<number>;
}

const HEADLESS_CHROME_ARGS = [
  "--headless=new",
  "--window-size=1440,900",
  "--remote-debugging-port=0",
  "--remote-debugging-address=127.0.0.1",
  "--no-first-run",
  "--no-default-browser-check",
  "--disable-background-networking",
  "--disable-background-timer-throttling",
  "--disable-backgrounding-occluded-windows",
  "--disable-renderer-backgrounding",
  "--disable-sync",
  "--password-store=basic",
  "--use-mock-keychain",
  "--disable-component-update",
  "--disable-default-apps",
  "--no-proxy-server",
  "--disable-dev-shm-usage",
  "--disable-extensions",
  "--no-startup-window",
];

async function waitBounded<T>(promise: Promise<T>, timeoutMs: number): Promise<T | undefined> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise.catch(() => undefined),
      new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), timeoutMs);
      }),
    ]);
  } finally {
    if (timer) clearTimeout(timer);
  }
}

async function waitForVisibilityState(
  page: Page,
  expected: { visibilityState: "hidden" | "visible"; hasFocus: boolean },
) {
  await expect
    .poll(
      () =>
        page.evaluate(() => ({
          visibilityState: document.visibilityState,
          hasFocus: document.hasFocus(),
        })),
      { timeout: 10_000 },
    )
    .toEqual(expected);
}

export async function dwellUntilElapsed(sinceMs: number, minElapsedMs: number): Promise<number> {
  while (Date.now() - sinceMs < minElapsedMs) {
    const remainingMs = minElapsedMs - (Date.now() - sinceMs);
    await new Promise<void>((resolve) => setTimeout(resolve, remainingMs));
  }
  return Date.now() - sinceMs;
}

export async function withRealVisibilityBrowser<T>(
  run: (session: RealVisibilitySession) => Promise<T>,
): Promise<T> {
  const userDataDir = mkdtempSync(join(tmpdir(), "af-e2e-chromium-"));
  const chromeProcess = spawn(
    chromium.executablePath(),
    [...HEADLESS_CHROME_ARGS, `--user-data-dir=${userDataDir}`],
    { stdio: "ignore" },
  );

  let spawnError: Error | null = null;
  let exitCode: number | null = null;
  let exitSignal: NodeJS.Signals | null = null;
  let exited = false;
  let resolveExit: (() => void) | null = null;
  const processExited = new Promise<void>((resolve) => {
    resolveExit = resolve;
  });
  chromeProcess.once("error", (err) => {
    spawnError = err;
    exited = true;
    resolveExit?.();
  });
  chromeProcess.once("exit", (code, signal) => {
    exitCode = code;
    exitSignal = signal;
    exited = true;
    resolveExit?.();
  });

  let browser: Browser | null = null;
  let context: BrowserContext | null = null;
  let page: Page | null = null;
  let awayTab: Page | null = null;

  try {
    const devToolsActivePortPath = join(userDataDir, "DevToolsActivePort");
    let wsEndpoint = "";
    await expect
      .poll(
        () => {
          if (spawnError) throw spawnError;
          if (exited) {
            throw new Error(
              `Chromium exited before DevToolsActivePort (code=${String(exitCode)}, signal=${String(exitSignal)})`,
            );
          }
          if (!existsSync(devToolsActivePortPath)) return false;
          const [port = "", path = ""] = readFileSync(devToolsActivePortPath, "utf8")
            .trim()
            .split(/\r?\n/)
            .map((line) => line.trim())
            .filter(Boolean);
          if (!/^\d+$/.test(port) || !path.startsWith("/")) {
            return false;
          }
          wsEndpoint = `ws://127.0.0.1:${port}${path}`;
          return true;
        },
        { timeout: 15_000 },
      )
      .toBe(true);

    browser = await chromium.connectOverCDP(wsEndpoint, {
      noDefaults: true,
      timeout: 15_000,
    });
    const defaultContext = browser.contexts()[0];
    if (!defaultContext) {
      throw new Error("missing default browser context");
    }
    context = defaultContext;
    page = await context.newPage();
    page.setDefaultNavigationTimeout(15_000);
    page.setDefaultTimeout(15_000);

    awayTab = await context.newPage();
    await awayTab.goto("about:blank");
    await page.bringToFront();
    await waitForVisibilityState(page, { visibilityState: "visible", hasFocus: true });

    const activePage = page;
    const backgroundTab = awayTab;

    return await run({
      browser,
      page: activePage,
      hide: async () => {
        await backgroundTab.bringToFront();
        await waitForVisibilityState(activePage, { visibilityState: "hidden", hasFocus: false });
        return Date.now();
      },
      reveal: async () => {
        await activePage.bringToFront();
        await waitForVisibilityState(activePage, { visibilityState: "visible", hasFocus: true });
        return Date.now();
      },
    });
  } finally {
    if (awayTab && !awayTab.isClosed()) {
      await waitBounded(awayTab.close(), 5_000);
    }
    if (page && !page.isClosed()) {
      await waitBounded(page.unrouteAll({ behavior: "ignoreErrors" }), 3_000);
      await waitBounded(page.close(), 5_000);
    }
    if (context) {
      for (const openPage of context.pages()) {
        if (!openPage.isClosed()) {
          await waitBounded(openPage.close(), 5_000);
        }
      }
      await waitBounded(context.close(), 5_000);
    }
    if (browser) {
      for (const extraContext of browser.contexts()) {
        if (extraContext !== context) {
          await waitBounded(extraContext.close(), 5_000);
        }
      }
      const browserCdp = await waitBounded(browser.newBrowserCDPSession(), 3_000);
      if (browserCdp) {
        await waitBounded(browserCdp.send("Browser.close"), 5_000);
        await waitBounded(browserCdp.detach(), 2_000);
      }
      await waitBounded(browser.close(), 5_000);
    }
    await waitBounded(processExited, 5_000);
    if (!exited) {
      chromeProcess.kill("SIGTERM");
      await waitBounded(processExited, 5_000);
    }
    if (!exited) {
      chromeProcess.kill("SIGKILL");
      await waitBounded(processExited, 2_000);
    }
    rmSync(userDataDir, { recursive: true, force: true });
  }
}

export async function setDocumentHidden(page: Page, hidden: boolean): Promise<void> {
  await page.evaluate((value) => {
    Object.defineProperty(document, "hidden", { configurable: true, get: () => value });
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => (value ? "hidden" : "visible"),
    });
    document.dispatchEvent(new Event("visibilitychange"));
  }, hidden);
}
