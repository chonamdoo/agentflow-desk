import { basename } from "node:path";
import { Notification, type ProxyConfig, type Session, session as sessions, shell } from "electron";
import {
  type BotPartitionConfig,
  buildBotPartitionConfig,
  validateBotPartitionConfig,
} from "../bot-computer/jail-profile";
import {
  allowViewPermission,
  browserUserAgent,
  isAllowedBrowserEgressUrl,
  partitionName,
  uniquePath,
} from "./policy";

export { partitionName };

export interface PartitionOptions {
  /** Where downloads go (the OS Downloads folder). */
  downloads: () => string;
  log: (message: string) => void;
}

export interface BotDownloadItemLike {
  getFilename: () => string;
  getURL: () => string;
  setSavePath: (path: string) => void;
}

export interface BotPartitionSessionLike {
  getUserAgent: () => string;
  setUserAgent: (userAgent: string) => void;
  setProxy: (config: ProxyConfig) => Promise<void>;
  closeAllConnections?: () => Promise<void>;
  setPermissionRequestHandler: (
    handler:
      | ((webContents: unknown, permission: string, callback: (granted: boolean) => void) => void)
      | null,
  ) => void;
  setPermissionCheckHandler: (
    handler: ((webContents: unknown, permission: string) => boolean) | null,
  ) => void;
  setDevicePermissionHandler: (handler: ((details: unknown) => boolean) | null) => void;
  setDisplayMediaRequestHandler?: (
    handler: ((request: unknown, callback: (streams: null) => void) => void) | null,
  ) => void;
  setDownloadPath?: (path: string) => void;
  webRequest?: {
    onBeforeRequest: (
      listener:
        | ((details: { url: string }, callback: (response: { cancel?: boolean }) => void) => void)
        | null,
    ) => void;
  };
  on: (
    event: "will-download",
    listener: (event: unknown, item: BotDownloadItemLike) => void,
  ) => unknown;
}

export interface BotWebContentsLike {
  session: object;
  setWebRTCIPHandlingPolicy: (
    policy:
      | "default"
      | "default_public_interface_only"
      | "default_public_and_private_interfaces"
      | "disable_non_proxied_udp",
  ) => void;
  on: (event: string, listener: (...args: unknown[]) => void) => unknown;
  setWindowOpenHandler?: (handler: (details: { url: string }) => { action: "deny" }) => void;
}

export interface BotSessionPartitionOptions {
  botId: string;
  workspaceDir: string;
  proxyPort: number;
  proxyHost?: string;
  workspacesRoot?: string;
  reservedPorts?: () => readonly number[];
  log: (message: string) => void;
  fromPartition?: (partition: string, options?: { cache: boolean }) => BotPartitionSessionLike;
}

export interface BotSessionPartitionResult {
  session: BotPartitionSessionLike;
  config: BotPartitionConfig;
}

const configured = new WeakSet<Session>();
const botPartitionConfigs = new WeakMap<object, BotPartitionConfig>();
const hardenedBotPartitions = new WeakSet<object>();

function redactBotUrlForLog(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    if (
      parsed.protocol === "http:" ||
      parsed.protocol === "https:" ||
      parsed.protocol === "ws:" ||
      parsed.protocol === "wss:"
    ) {
      return `${parsed.origin}${parsed.pathname}`.slice(0, 200);
    }
    return `${parsed.protocol}//<redacted>`;
  } catch {
    return rawUrl.split(/[?#]/)[0]?.slice(0, 200) ?? "<invalid-url>";
  }
}

export function getBotPartitionConfigForSession(
  target: object | null | undefined,
): BotPartitionConfig | undefined {
  if (!target) return undefined;
  return botPartitionConfigs.get(target);
}

export function isBotPartitionSession(target: object | null | undefined): boolean {
  return getBotPartitionConfigForSession(target) !== undefined;
}

export async function applyBotPartitionJail(
  partition: BotPartitionSessionLike,
  config: BotPartitionConfig,
  opts: { reservedPorts?: () => readonly number[]; log: (message: string) => void },
): Promise<BotPartitionConfig> {
  validateBotPartitionConfig(config);
  await partition.setProxy({
    mode: "fixed_servers",
    proxyRules: config.proxyRules,
    proxyBypassRules: config.proxyBypassRules,
  });
  if (typeof partition.closeAllConnections === "function") {
    await partition.closeAllConnections();
  }
  botPartitionConfigs.set(partition, config);
  partition.setDownloadPath?.(config.downloadsDir);
  if (hardenedBotPartitions.has(partition)) {
    return config;
  }
  hardenedBotPartitions.add(partition);
  partition.setUserAgent(browserUserAgent(partition.getUserAgent()));
  partition.setPermissionRequestHandler((_wc, permission, callback) => {
    opts.log(`bot-browser: denied ${permission} for ${config.partition}`);
    callback(false);
  });
  partition.setPermissionCheckHandler(() => false);
  partition.setDevicePermissionHandler(() => false);
  partition.setDisplayMediaRequestHandler?.((_request, callback) => {
    callback(null);
  });
  partition.webRequest?.onBeforeRequest((details, callback) => {
    if (isAllowedBrowserEgressUrl(details.url, opts.reservedPorts?.())) {
      callback({});
      return;
    }
    opts.log(
      `bot-browser: blocked egress to ${redactBotUrlForLog(details.url)} for ${config.partition}`,
    );
    callback({ cancel: true });
  });
  partition.on("will-download", (_event, item) => {
    const activeConfig = botPartitionConfigs.get(partition) ?? config;
    const targetPath = uniquePath(activeConfig.downloadsDir, item.getFilename());
    item.setSavePath(targetPath);
    opts.log(
      `bot-browser: downloading ${redactBotUrlForLog(item.getURL())} to ${targetPath} for ${activeConfig.partition}`,
    );
  });
  return config;
}

export async function botSessionPartition(
  opts: BotSessionPartitionOptions,
): Promise<BotSessionPartitionResult> {
  const config = buildBotPartitionConfig(
    opts.botId,
    opts.workspaceDir,
    opts.proxyPort,
    opts.proxyHost,
    opts.workspacesRoot,
  );
  const openPartition =
    opts.fromPartition ??
    ((name: string, options?: { cache: boolean }) =>
      sessions.fromPartition(name, options) as unknown as BotPartitionSessionLike);
  const partition = openPartition(config.partition, { cache: true });
  await applyBotPartitionJail(partition, config, {
    reservedPorts: opts.reservedPorts,
    log: opts.log,
  });
  return { session: partition, config };
}

export function enforceBotWebContentsJail(
  contents: BotWebContentsLike,
  opts: { reservedPorts?: () => readonly number[]; log: (message: string) => void },
): boolean {
  const config = getBotPartitionConfigForSession(contents.session);
  if (!config) return false;
  contents.setWebRTCIPHandlingPolicy(config.webrtcIPHandlingPolicy);
  contents.on("will-attach-webview", (event) => {
    (event as { preventDefault?: () => void })?.preventDefault?.();
  });
  const blockDisallowed = (event: unknown, rawUrl: unknown) => {
    const url = typeof rawUrl === "string" ? rawUrl : "";
    if (isAllowedBrowserEgressUrl(url, opts.reservedPorts?.())) return;
    (event as { preventDefault?: () => void })?.preventDefault?.();
    opts.log(
      `bot-browser: blocked navigation to ${redactBotUrlForLog(url)} for ${config.partition}`,
    );
  };
  contents.on("will-navigate", blockDisallowed);
  contents.on("will-redirect", blockDisallowed);
  contents.setWindowOpenHandler?.(({ url }) => {
    opts.log(`bot-browser: denied popup to ${redactBotUrlForLog(url)} for ${config.partition}`);
    return { action: "deny" };
  });
  return true;
}

/** The session partition for a CodeDen session's native views, hardened once. */
export function sessionPartition(sessionId: string, opts: PartitionOptions): Session {
  const partition = sessions.fromPartition(partitionName(sessionId), { cache: true });
  if (configured.has(partition)) return partition;
  configured.add(partition);
  partition.setUserAgent(browserUserAgent(partition.getUserAgent()));
  partition.setPermissionRequestHandler((_wc, permission, callback) => {
    const ok = allowViewPermission(permission);
    if (!ok) opts.log(`browser: denied ${permission} for session ${sessionId}`);
    callback(ok);
  });
  partition.setPermissionCheckHandler((_wc, permission) => allowViewPermission(permission));
  partition.setDevicePermissionHandler(() => false);
  partition.on("will-download", (_event, item) => {
    const path = uniquePath(opts.downloads(), item.getFilename());
    item.setSavePath(path);
    opts.log(`browser: downloading ${item.getURL().slice(0, 200)} to ${path}`);
    item.once("done", (_e, state) => {
      if (state !== "completed" || !Notification.isSupported()) return;
      const note = new Notification({ title: "Download finished", body: basename(path) });
      note.on("click", () => shell.showItemInFolder(path));
      note.show();
    });
  });
  return partition;
}
