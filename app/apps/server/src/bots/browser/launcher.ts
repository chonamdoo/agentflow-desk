import { existsSync } from "node:fs";
import { type Browser, type BrowserContext, chromium } from "playwright-core";
import type { BotBrowserEgressProxy } from "./egress-proxy";
import { type BotBrowserPosixIdentity, capturePosixProcessIdentity } from "./process-tree";

export class BotBrowserError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "BotBrowserError";
    this.code = code;
  }
}

export interface DiscoveredBrowserTarget {
  readonly executablePath?: string;
  readonly channel?: "chrome" | "msedge";
  readonly label: string;
}

export interface BotBrowserLaunchOptions {
  readonly platform?: NodeJS.Platform;
  readonly headed?: boolean;
  readonly allowDownloadedChromium?: boolean;
  readonly proxy: BotBrowserEgressProxy;
  readonly userDataDir?: string;
  readonly exists?: (path: string) => boolean;
  readonly downloadedExecutablePath?: () => string;
  readonly log?: (message: string) => void;
}

export interface LaunchedBotBrowser {
  readonly browser: Browser | null;
  readonly persistentContext: BrowserContext | null;
  readonly channel: string;
  readonly pid: number | null;
  readonly posixIdentity: BotBrowserPosixIdentity | null;
  readonly headless: boolean;
}

const MACOS_CANDIDATES: ReadonlyArray<{
  path: string;
  channel?: "chrome" | "msedge";
  label: string;
}> = [
  {
    path: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    channel: "chrome",
    label: "chrome",
  },
  {
    path: "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    channel: "msedge",
    label: "msedge",
  },
];

const LINUX_CANDIDATES: ReadonlyArray<{ path: string; label: string }> = [
  { path: "/usr/bin/google-chrome-stable", label: "chrome-stable" },
  { path: "/usr/bin/google-chrome", label: "chrome" },
  { path: "/usr/bin/chromium", label: "chromium" },
  { path: "/usr/bin/chromium-browser", label: "chromium-browser" },
  { path: "/snap/bin/chromium", label: "chromium-snap" },
];

export function discoverBotBrowserTargets(
  opts: {
    readonly platform?: NodeJS.Platform;
    readonly allowDownloadedChromium?: boolean;
    readonly exists?: (path: string) => boolean;
    readonly downloadedExecutablePath?: () => string;
  } = {},
): DiscoveredBrowserTarget[] {
  const platform = opts.platform ?? process.platform;
  const exists = opts.exists ?? existsSync;
  const targets: DiscoveredBrowserTarget[] = [];

  if (platform === "darwin") {
    for (const candidate of MACOS_CANDIDATES) {
      if (exists(candidate.path)) {
        targets.push({
          executablePath: candidate.path,
          channel: candidate.channel,
          label: candidate.label,
        });
      }
    }
  } else if (platform === "linux") {
    for (const candidate of LINUX_CANDIDATES) {
      if (exists(candidate.path)) {
        targets.push({ executablePath: candidate.path, label: candidate.label });
      }
    }
  } else if (platform === "win32") {
    const winRoots = [
      process.env["PROGRAMFILES(X86)"],
      process.env.PROGRAMFILES,
      process.env.LOCALAPPDATA,
    ].filter((r): r is string => Boolean(r));
    for (const root of winRoots) {
      const chromePath = `${root}\\Google\\Chrome\\Application\\chrome.exe`;
      if (exists(chromePath))
        targets.push({ executablePath: chromePath, channel: "chrome", label: "chrome" });
      const edgePath = `${root}\\Microsoft\\Edge\\Application\\msedge.exe`;
      if (exists(edgePath))
        targets.push({ executablePath: edgePath, channel: "msedge", label: "msedge" });
    }
  }

  if (opts.allowDownloadedChromium !== false) {
    const pwPath = (opts.downloadedExecutablePath ?? (() => chromium.executablePath()))();
    if (pwPath && exists(pwPath)) {
      targets.push({ executablePath: pwPath, label: "playwright-chromium" });
    }
  }

  return targets;
}

export function buildBotChromiumArgs(proxy: BotBrowserEgressProxy): string[] {
  return [
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--enforce-webrtc-ip-permission-check",
    ...proxy.chromiumArgs(),
  ];
}

export function isSandboxUnavailableError(err: unknown): boolean {
  const text = (err instanceof Error ? err.message : String(err)).toLowerCase();
  return (
    text.includes("no usable sandbox") ||
    text.includes("suid sandbox") ||
    text.includes("user_namespaces") ||
    (text.includes("clone") && text.includes("eperm")) ||
    (text.includes("zygote") && text.includes("sandbox"))
  );
}

async function readBrowserPidFromCdp(target: {
  newBrowserCDPSession(): Promise<{
    send(method: string): Promise<unknown>;
    detach(): Promise<void>;
  }>;
}): Promise<number | null> {
  try {
    const cdp = await target.newBrowserCDPSession();
    try {
      const info = (await cdp.send("SystemInfo.getProcessInfo")) as {
        processInfo?: Array<{ type: string; id: number }>;
      };
      return info.processInfo?.find((p) => p.type === "browser")?.id ?? null;
    } finally {
      await cdp.detach().catch(() => undefined);
    }
  } catch {
    return null;
  }
}

export async function launchBotChromium(
  opts: BotBrowserLaunchOptions,
): Promise<LaunchedBotBrowser> {
  const platform = opts.platform ?? process.platform;
  // Linux Cloud VM always runs headless (DISPLAY is not required); macOS defaults headless unless owner opted in.
  const headless = platform === "linux" ? true : opts.headed !== true;
  const targets = discoverBotBrowserTargets({
    platform,
    allowDownloadedChromium: opts.allowDownloadedChromium,
    exists: opts.exists,
    downloadedExecutablePath: opts.downloadedExecutablePath,
  });

  if (targets.length === 0) {
    throw new BotBrowserError(
      "browser_unavailable",
      `No Chromium-compatible browser executable found on ${platform}. Install Chrome/Chromium or Playwright Chromium.`,
    );
  }

  const args = buildBotChromiumArgs(opts.proxy);
  const failures: string[] = [];

  for (const target of targets) {
    try {
      if (opts.userDataDir) {
        const persistentContext = await chromium.launchPersistentContext(opts.userDataDir, {
          ...(target.executablePath ? { executablePath: target.executablePath } : {}),
          headless,
          handleSIGINT: false,
          handleSIGTERM: false,
          handleSIGHUP: false,
          acceptDownloads: false,
          permissions: [],
          proxy: opts.proxy.playwrightProxy(),
          args,
        });
        const browser = persistentContext.browser();
        const pid = browser ? await readBrowserPidFromCdp(browser) : null;
        const posixIdentity = pid ? capturePosixProcessIdentity(pid) : null;
        opts.log?.(`bot-browser: launched ${target.label} persistent (pid ${pid ?? "unknown"})`);
        return { browser, persistentContext, channel: target.label, pid, posixIdentity, headless };
      }

      const browser = await chromium.launch({
        ...(target.executablePath ? { executablePath: target.executablePath } : {}),
        headless,
        handleSIGINT: false,
        handleSIGTERM: false,
        handleSIGHUP: false,
        args,
      });
      const pid = await readBrowserPidFromCdp(browser);
      const posixIdentity = pid ? capturePosixProcessIdentity(pid) : null;
      opts.log?.(`bot-browser: launched ${target.label} (pid ${pid ?? "unknown"})`);
      return {
        browser,
        persistentContext: null,
        channel: target.label,
        pid,
        posixIdentity,
        headless,
      };
    } catch (err) {
      if (isSandboxUnavailableError(err)) {
        throw new BotBrowserError(
          "browser_sandbox_unavailable",
          `Chromium sandbox could not start on ${platform} (${target.label}). Enable OS user namespaces or AppArmor Chromium profile; --no-sandbox is never auto-enabled.`,
        );
      }
      const line = (err instanceof Error ? err.message : String(err)).split("\n")[0] ?? String(err);
      failures.push(`${target.label}: ${line}`);
    }
  }

  throw new BotBrowserError(
    "browser_unavailable",
    `Failed to launch bot browser (${failures.join("; ")})`,
  );
}
