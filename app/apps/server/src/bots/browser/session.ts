import type { BrowserContext, Locator, Page, Request, Response } from "playwright-core";
import {
  type BrowserTargetBinding,
  type ComputerBrowserStep,
  computeBrowserTargetBinding,
} from "../../mcp/tools/computer-commit-gate";
import {
  assertDestinationAllowed,
  DEFAULT_RESERVED_PORTS,
  SsrfBlockedError,
  type SsrfPolicyOptions,
} from "../../security/ssrf-policy";
import { isSolverBlockedHost } from "../box/egress-gate";
import {
  detectWall,
  type ObservedInputElement,
  type RedirectHop,
  type WallDetectionResult,
} from "../computer/wall-detector";
import { BotBrowserError } from "./launcher";

const DEFAULT_MAX_SNAPSHOT_CHARS = 32_000;
const DEFAULT_MAX_EXTRACT_CHARS = 16_000;
const REF_PATTERN = /^(f\d+)?e\d+$/;

export interface BotBrowserSessionOptions {
  readonly botId: string;
  readonly context: BrowserContext;
  readonly timeoutMs?: number;
  readonly allowedOrigins?: readonly string[];
  readonly reservedPorts?: () => ReadonlySet<number> | readonly number[];
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly ownsContext?: boolean;
}

export interface BotBrowserOpenResult {
  readonly url: string;
  readonly origin: string;
  readonly title: string;
  readonly statusCode: number | null;
  readonly wall: WallDetectionResult;
}

export interface BotBrowserSnapshotResult {
  readonly url: string;
  readonly origin: string;
  readonly title: string;
  readonly snapshot: string;
  readonly truncated: boolean;
  readonly wall: WallDetectionResult;
}

export interface BotBrowserScreenshotResult {
  readonly url: string;
  readonly origin: string;
  readonly title: string;
  readonly png: Buffer;
  readonly width: number;
  readonly height: number;
  readonly redacted: boolean;
  readonly wall: WallDetectionResult;
}

export interface BotBrowserExtractResult {
  readonly url: string;
  readonly origin: string;
  readonly title: string;
  readonly mode: "text" | "links" | "table";
  readonly content: string;
  readonly truncated: boolean;
  readonly wall: WallDetectionResult;
}

export interface BotBrowserActionResult {
  readonly url: string;
  readonly origin: string;
  readonly title: string;
  readonly wall: WallDetectionResult;
}

export interface WallLockState {
  readonly locked: true;
  readonly kind: "interstitial" | "captcha" | "sign_in" | "two_factor";
  readonly url: string;
  readonly origin: string;
  readonly siteEtld1: string;
  readonly signal: string;
}

function buildReservedPortSet(fn?: () => ReadonlySet<number> | readonly number[]): Set<number> {
  const ports = new Set<number>(DEFAULT_RESERVED_PORTS);
  if (fn) {
    for (const p of fn()) {
      if (Number.isInteger(p) && p >= 1 && p <= 65535) ports.add(p);
    }
  }
  return ports;
}

function originOfUrl(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") {
      return parsed.origin.toLowerCase();
    }
    return parsed.protocol;
  } catch {
    return "about:blank";
  }
}

function buildRedirectChain(request: Request | null): RedirectHop[] {
  const hops: RedirectHop[] = [];
  let cursor = request;
  let guard = 0;
  while (cursor && guard < 16) {
    guard += 1;
    const prev = cursor.redirectedFrom();
    if (!prev) break;
    hops.unshift({
      statusCode: 302,
      location: cursor.url(),
    });
    cursor = prev;
  }
  return hops;
}

export class BotBrowserSession {
  readonly botId: string;
  readonly context: BrowserContext;
  private page: Page | null = null;
  private closed = false;
  private lastTouchAt = Date.now();
  private lastMainStatus: number | undefined;
  private lastMainHeaders: Record<string, string | string[] | undefined> | undefined;
  private lastRedirectChain: RedirectHop[] = [];
  private wallLock: WallLockState | null = null;
  private routeInstalled = false;
  private readonly timeoutMs: number;
  private readonly ownsContext: boolean;

  constructor(private readonly opts: BotBrowserSessionOptions) {
    this.botId = opts.botId;
    this.context = opts.context;
    this.timeoutMs = opts.timeoutMs ?? 20_000;
    this.ownsContext = opts.ownsContext ?? true;
    this.context.setDefaultTimeout(this.timeoutMs);
    this.context.setDefaultNavigationTimeout(this.timeoutMs);
  }

  get isClosed(): boolean {
    return this.closed;
  }

  get lastActiveAt(): number {
    return this.lastTouchAt;
  }

  get currentWallLock(): WallLockState | null {
    return this.wallLock;
  }

  clearWallLock(): void {
    this.wallLock = null;
  }

  touch(): void {
    this.lastTouchAt = Date.now();
  }

  private assertOpenAndUnlocked(allowDuringWall = false): void {
    if (this.closed) {
      throw new BotBrowserError("browser_closed", "Bot browser session is closed");
    }
    if (!allowDuringWall && this.wallLock) {
      throw new BotBrowserError(
        "browser_wall_locked",
        `Browser input locked on ${this.wallLock.kind} wall (${this.wallLock.siteEtld1}). Human confirmation required.`,
      );
    }
  }

  private async validateDestinationUrl(rawUrl: string): Promise<URL> {
    const validated = await assertDestinationAllowed(rawUrl, {
      ...this.opts.ssrfOptions,
      allowLoopbackNonReserved: false,
      reservedPorts: buildReservedPortSet(this.opts.reservedPorts),
      allowedOrigins: this.opts.allowedOrigins,
    });
    if (isSolverBlockedHost(validated.hostname)) {
      throw new SsrfBlockedError("solver_domain_blocked");
    }
    return validated.url;
  }

  private async ensurePage(): Promise<Page> {
    if (!this.routeInstalled) {
      this.routeInstalled = true;
      await this.context.clearPermissions().catch(() => undefined);
      await this.context.route("**/*", async (route) => {
        const reqUrl = route.request().url();
        if (reqUrl === "about:blank") {
          await route.continue();
          return;
        }
        try {
          await this.validateDestinationUrl(reqUrl);
          await route.continue();
        } catch {
          await route.abort("blockedbyclient").catch(() => undefined);
        }
      });
    }
    if (this.page && !this.page.isClosed()) {
      return this.page;
    }
    const existing = this.context.pages().find((p) => !p.isClosed());
    const page = existing ?? (await this.context.newPage());
    page.on("response", (res: Response) => {
      try {
        if (res.frame() === page.mainFrame()) {
          this.lastMainStatus = res.status();
          this.lastMainHeaders = res.headers();
          this.lastRedirectChain = buildRedirectChain(res.request());
        }
      } catch {
        // page closing
      }
    });
    page.on("dialog", (dialog) => {
      void dialog.dismiss().catch(() => undefined);
    });
    this.page = page;
    return page;
  }

  async observeWall(page: Page): Promise<WallDetectionResult> {
    const currentUrl = page.url();
    const frameUrls = page
      .frames()
      .map((f) => f.url())
      .filter(Boolean);
    const domSignals = await page
      .evaluate(() => {
        const g = globalThis as unknown as {
          document: {
            querySelectorAll(sel: string): Iterable<{
              type?: string;
              autocomplete?: string;
              name?: string;
              id?: string;
              maxLength: number;
              offsetParent: unknown;
            }>;
            querySelector(sel: string): unknown;
          };
          window: {
            getComputedStyle(el: unknown): { display: string; visibility: string };
          };
        };
        const inputs: Array<{
          type?: string;
          autocomplete?: string;
          name?: string;
          id?: string;
          maxLength?: number;
          visible?: boolean;
        }> = [];
        for (const el of g.document.querySelectorAll("input")) {
          const style = g.window.getComputedStyle(el);
          const visible =
            style.display !== "none" && style.visibility !== "hidden" && el.offsetParent !== null;
          inputs.push({
            type: el.type || undefined,
            autocomplete: el.autocomplete || undefined,
            name: el.name || undefined,
            id: el.id || undefined,
            maxLength: el.maxLength > 0 ? el.maxLength : undefined,
            visible,
          });
        }
        const captchaWidget = Boolean(
          g.document.querySelector(
            ".g-recaptcha, .h-captcha, .cf-turnstile, [data-sitekey], #challenge-form, #cf-challenge-running",
          ),
        );
        return { inputs, captchaWidget };
      })
      .catch(() => ({ inputs: [] as ObservedInputElement[], captchaWidget: false }));

    const result = detectWall({
      url: currentUrl,
      statusCode: this.lastMainStatus,
      responseHeaders: this.lastMainHeaders,
      frameUrls: domSignals.captchaWidget
        ? [...frameUrls, "https://challenges.cloudflare.com/turnstile/v0/api.js"]
        : frameUrls,
      visibleInputs: domSignals.inputs,
      redirectChain: this.lastRedirectChain,
    });

    if (result.detected) {
      this.wallLock = {
        locked: true,
        kind: result.kind,
        url: currentUrl,
        origin: originOfUrl(currentUrl),
        siteEtld1: result.siteEtld1,
        signal: result.signal,
      };
    }
    return result;
  }

  async open(
    rawUrl: string,
    waitUntil: "domcontentloaded" | "load" | "networkidle" = "domcontentloaded",
  ): Promise<BotBrowserOpenResult> {
    this.assertOpenAndUnlocked(false);
    this.touch();
    const validatedUrl = await this.validateDestinationUrl(rawUrl);
    const page = await this.ensurePage();
    this.lastMainStatus = undefined;
    this.lastMainHeaders = undefined;
    this.lastRedirectChain = [];
    const response = await page.goto(validatedUrl.toString(), { waitUntil });
    const committedUrl = page.url();
    if (committedUrl !== "about:blank") {
      await this.validateDestinationUrl(committedUrl);
    }
    const wall = await this.observeWall(page);
    return {
      url: committedUrl,
      origin: originOfUrl(committedUrl),
      title: await page.title().catch(() => ""),
      statusCode: response?.status() ?? this.lastMainStatus ?? null,
      wall,
    };
  }

  async snapshot(
    opts: { readonly scope?: string; readonly maxChars?: number } = {},
  ): Promise<BotBrowserSnapshotResult> {
    this.assertOpenAndUnlocked(true);
    this.touch();
    const page = await this.ensurePage();
    const currentUrl = page.url();
    if (currentUrl !== "about:blank") {
      await this.validateDestinationUrl(currentUrl);
    }
    const wall = await this.observeWall(page);
    const maxChars = Math.min(Math.max(500, opts.maxChars ?? DEFAULT_MAX_SNAPSHOT_CHARS), 100_000);
    const rawSnapshot = opts.scope
      ? await page.locator(opts.scope).first().ariaSnapshot({ mode: "ai" })
      : await page.ariaSnapshot({ mode: "ai" });
    const truncated = rawSnapshot.length > maxChars;
    return {
      url: currentUrl,
      origin: originOfUrl(currentUrl),
      title: await page.title().catch(() => ""),
      snapshot: truncated ? `${rawSnapshot.slice(0, maxChars)}\n# ... truncated` : rawSnapshot,
      truncated,
      wall,
    };
  }

  async screenshot(
    opts: { readonly fullPage?: boolean; readonly ref?: string } = {},
  ): Promise<BotBrowserScreenshotResult> {
    this.assertOpenAndUnlocked(true);
    this.touch();
    const page = await this.ensurePage();
    const currentUrl = page.url();
    if (currentUrl !== "about:blank") {
      await this.validateDestinationUrl(currentUrl);
    }
    const wall = await this.observeWall(page);

    const sensitiveLocators: Locator[] = [];
    const sensitiveCount = await page
      .locator(
        'input[type="password"], input[autocomplete="one-time-code"], input[autocomplete*="cc-"]',
      )
      .count()
      .catch(() => 0);
    if (sensitiveCount > 0) {
      sensitiveLocators.push(
        page.locator(
          'input[type="password"], input[autocomplete="one-time-code"], input[autocomplete*="cc-"]',
        ),
      );
    }

    const maskOpt = sensitiveLocators.length > 0 ? { mask: sensitiveLocators } : {};
    const png = opts.ref
      ? await page.getByRef(opts.ref).screenshot({ type: "png", scale: "css", ...maskOpt })
      : await page.screenshot({
          type: "png",
          scale: "css",
          fullPage: opts.fullPage === true,
          ...maskOpt,
        });

    const dims = readPngDimensions(png);
    return {
      url: currentUrl,
      origin: originOfUrl(currentUrl),
      title: await page.title().catch(() => ""),
      png,
      width: dims.width,
      height: dims.height,
      redacted: sensitiveCount > 0,
      wall,
    };
  }

  async extract(opts: {
    readonly selector?: string;
    readonly mode: "text" | "links" | "table";
    readonly maxChars?: number;
  }): Promise<BotBrowserExtractResult> {
    this.assertOpenAndUnlocked(true);
    this.touch();
    const page = await this.ensurePage();
    const currentUrl = page.url();
    if (currentUrl !== "about:blank") {
      await this.validateDestinationUrl(currentUrl);
    }
    const wall = await this.observeWall(page);
    const maxChars = Math.min(Math.max(200, opts.maxChars ?? DEFAULT_MAX_EXTRACT_CHARS), 50_000);
    const selector = opts.selector?.trim() || undefined;

    const rawContent = await page.evaluate(
      ({ sel, mode }) => {
        type DomNode = {
          textContent: string | null;
          getAttribute(name: string): string | null;
          querySelectorAll(selector: string): Iterable<DomNode>;
        };
        const g = globalThis as unknown as {
          document: {
            body: DomNode | null;
            querySelector(selector: string): DomNode | null;
          };
        };
        const root = (sel ? g.document.querySelector(sel) : g.document.body) ?? g.document.body;
        if (!root) return "";
        if (mode === "links") {
          const anchors = Array.from(root.querySelectorAll("a[href]"));
          return anchors
            .slice(0, 200)
            .map((a) => {
              const label = (a.textContent ?? "").replace(/\s+/g, " ").trim();
              const href = a.getAttribute("href") ?? "";
              return `${label || "(link)"} -> ${href}`;
            })
            .join("\n");
        }
        if (mode === "table") {
          const tables = Array.from(root.querySelectorAll("table"));
          if (tables.length === 0) return "(no tables found)";
          return tables
            .slice(0, 10)
            .map((table) => {
              const rows = Array.from(table.querySelectorAll("tr"));
              return rows
                .slice(0, 100)
                .map((row) =>
                  Array.from(row.querySelectorAll("th, td"))
                    .map((cell) => (cell.textContent ?? "").replace(/\s+/g, " ").trim())
                    .join(" | "),
                )
                .join("\n");
            })
            .join("\n\n");
        }
        return (root.textContent ?? "")
          .replace(/[ \t]+\n/g, "\n")
          .replace(/\n{3,}/g, "\n\n")
          .trim();
      },
      { sel: selector, mode: opts.mode },
    );

    const truncated = rawContent.length > maxChars;
    return {
      url: currentUrl,
      origin: originOfUrl(currentUrl),
      title: await page.title().catch(() => ""),
      mode: opts.mode,
      content: truncated ? `${rawContent.slice(0, maxChars)}\n...[truncated]` : rawContent,
      truncated,
      wall,
    };
  }

  async readLiveTargetBinding(
    step: Omit<ComputerBrowserStep, "url">,
  ): Promise<BrowserTargetBinding> {
    this.assertOpenAndUnlocked(false);
    const page = await this.ensurePage();
    const liveUrl = page.url();
    if (!liveUrl || liveUrl === "about:blank") {
      throw new BotBrowserError("browser_no_active_page", "No active web page is open");
    }
    await this.validateDestinationUrl(liveUrl);

    let controlLabel = step.controlLabel;
    if (step.ref) {
      if (!REF_PATTERN.test(step.ref)) {
        throw new BotBrowserError("invalid_ref", `Invalid element ref '${step.ref}'`);
      }
      const locator = page.getByRef(step.ref);
      const count = await locator.count();
      if (count === 0) {
        throw new BotBrowserError(
          "browser_target_changed",
          `Element ref '${step.ref}' no longer exists`,
        );
      }
      if (!controlLabel) {
        controlLabel = await locator
          .first()
          .evaluate((el) => {
            const aria = el.getAttribute("aria-label") ?? "";
            const txt = (el.textContent ?? "").replace(/\s+/g, " ").trim();
            const tag = el.tagName.toLowerCase();
            return `${tag}:${aria || txt}`.slice(0, 120);
          })
          .catch(() => undefined);
      }
    }

    return computeBrowserTargetBinding({
      ...step,
      url: liveUrl,
      ...(controlLabel ? { controlLabel } : {}),
    });
  }

  async click(opts: {
    readonly ref: string;
    readonly button?: "left" | "middle" | "right";
    readonly doubleClick?: boolean;
  }): Promise<BotBrowserActionResult> {
    this.assertOpenAndUnlocked(false);
    this.touch();
    if (!REF_PATTERN.test(opts.ref)) {
      throw new BotBrowserError("invalid_ref", `Invalid element ref '${opts.ref}'`);
    }
    const page = await this.ensurePage();
    const locator = page.getByRef(opts.ref);
    if ((await locator.count()) === 0) {
      throw new BotBrowserError("browser_target_changed", `Element ref '${opts.ref}' not found`);
    }
    const clickOpts = opts.button ? { button: opts.button } : {};
    if (opts.doubleClick) {
      await locator.dblclick(clickOpts);
    } else {
      await locator.click(clickOpts);
    }
    const committedUrl = page.url();
    if (committedUrl !== "about:blank") {
      await this.validateDestinationUrl(committedUrl);
    }
    const wall = await this.observeWall(page);
    return {
      url: committedUrl,
      origin: originOfUrl(committedUrl),
      title: await page.title().catch(() => ""),
      wall,
    };
  }

  async type(opts: {
    readonly ref: string;
    readonly text: string;
    readonly submit?: boolean;
  }): Promise<BotBrowserActionResult> {
    this.assertOpenAndUnlocked(false);
    this.touch();
    if (!REF_PATTERN.test(opts.ref)) {
      throw new BotBrowserError("invalid_ref", `Invalid element ref '${opts.ref}'`);
    }
    const page = await this.ensurePage();
    const locator = page.getByRef(opts.ref);
    if ((await locator.count()) === 0) {
      throw new BotBrowserError("browser_target_changed", `Element ref '${opts.ref}' not found`);
    }
    await locator.fill(opts.text);
    if (opts.submit) {
      await locator.press("Enter");
    }
    const committedUrl = page.url();
    if (committedUrl !== "about:blank") {
      await this.validateDestinationUrl(committedUrl);
    }
    const wall = await this.observeWall(page);
    return {
      url: committedUrl,
      origin: originOfUrl(committedUrl),
      title: await page.title().catch(() => ""),
      wall,
    };
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    this.page = null;
    if (this.ownsContext) {
      await this.context.close().catch(() => undefined);
    }
  }
}

function readPngDimensions(png: Buffer): { width: number; height: number } {
  if (
    png.length >= 24 &&
    png[0] === 0x89 &&
    png[1] === 0x50 &&
    png[2] === 0x4e &&
    png[3] === 0x47
  ) {
    return {
      width: Math.max(1, png.readUInt32BE(16)),
      height: Math.max(1, png.readUInt32BE(20)),
    };
  }
  return { width: 1280, height: 800 };
}
