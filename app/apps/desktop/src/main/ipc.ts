import {
  type DesktopInfo,
  DesktopNotification,
  Id,
  type NativeBrowserBounds,
  NativeBrowserShow,
} from "@codeden/contracts";
import {
  BrowserWindow,
  dialog,
  type IpcMainEvent,
  type IpcMainInvokeEvent,
  ipcMain,
  Notification,
  shell,
} from "electron";
import { z } from "zod";
import { CHANNELS } from "../shared/channels";
import {
  AMBIENT_IPC_CHANNELS,
  type AmbientControllerStats,
  type AmbientStatus,
  AmbientStatusSchema,
  type EstopTriggerEvent,
} from "./ambient/ambient-controller";
import type {
  ElectronOpaqueFillErrorCode,
  LiveNodeBoundingBox,
} from "./bot-computer/cdp-opaque-fill";
import { createNotifier } from "./notifications";
import { externalUrl, isServerUrl } from "./security";

export const OPAQUE_FILL_IPC_CHANNELS = {
  execute: "codeden:bot-opaque-fill-execute",
} as const;

const NonEmptyTrimmedStringSchema = z
  .string()
  .min(1)
  .max(256)
  .refine((value) => value === value.trim() && !value.includes("\0"), {
    message: "Value must be trimmed and contain no null bytes",
  });

const SafeHttpOriginSchema = z
  .string()
  .min(1)
  .max(2048)
  .refine(
    (value) => {
      try {
        const parsed = new URL(value.trim());
        return parsed.protocol === "http:" || parsed.protocol === "https:";
      } catch {
        return false;
      }
    },
    { message: "Origin must be a valid http or https URL" },
  );

export const OpaqueFillAadBindingSchema = z
  .object({
    hostId: NonEmptyTrimmedStringSchema,
    ownerId: NonEmptyTrimmedStringSchema,
    vaultId: NonEmptyTrimmedStringSchema,
    origin: SafeHttpOriginSchema,
    purpose: NonEmptyTrimmedStringSchema.optional(),
  })
  .strict();

export const OpaqueFillIpcRequestSchema = z
  .object({
    botId: z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/),
    fieldId: NonEmptyTrimmedStringSchema,
    credentialId: NonEmptyTrimmedStringSchema,
    backendNodeId: z.number().int().positive(),
    aadBinding: OpaqueFillAadBindingSchema,
    childSessionId: NonEmptyTrimmedStringSchema.optional(),
    sensitiveNodeIds: z.array(z.number().int().positive()).max(64).optional(),
  })
  .strict()
  .refine((req) => req.aadBinding.vaultId === req.credentialId, {
    message: "aadBinding.vaultId must match credentialId",
    path: ["aadBinding", "vaultId"],
  });

export type OpaqueFillIpcRequest = z.infer<typeof OpaqueFillIpcRequestSchema>;
export type OpaqueFillRedactedBox = LiveNodeBoundingBox;
export type OpaqueFillIpcErrorCode =
  | ElectronOpaqueFillErrorCode
  | "E_INVALID_REQUEST"
  | "E_OPAQUE_FILL_FAILED";

export type OpaqueFillIpcResponse =
  | {
      readonly ok: true;
      readonly fieldId: string;
      readonly redactedBoxes: readonly OpaqueFillRedactedBox[];
    }
  | {
      readonly ok: false;
      readonly fieldId: string;
      readonly redactedBoxes: readonly OpaqueFillRedactedBox[];
      readonly errorCode: OpaqueFillIpcErrorCode;
    };

export interface OpaqueFillBridgeHost {
  execute(request: OpaqueFillIpcRequest): Promise<OpaqueFillIpcResponse>;
}

const ALLOWED_OPAQUE_FILL_ERROR_CODES = new Set<OpaqueFillIpcErrorCode>([
  "E_VAULT_BINDING_INVALID",
  "E_VAULT_KEY_UNAVAILABLE",
  "E_VAULT_ENVELOPE_MISSING",
  "E_VAULT_DECRYPT_FAILED",
  "E_CDP_TARGET_UNAVAILABLE",
  "E_CDP_FOCUS_FAILED",
  "E_CDP_INSERT_FAILED",
  "E_ESTOPPED",
  "E_STALE_REDACTION_COORDS",
  "E_INVALID_REQUEST",
  "E_OPAQUE_FILL_FAILED",
]);

function sanitizeOpaqueFillBoxes(
  rawBoxes: readonly OpaqueFillRedactedBox[] | undefined,
): OpaqueFillRedactedBox[] {
  if (!Array.isArray(rawBoxes)) return [];
  const clean: OpaqueFillRedactedBox[] = [];
  for (const box of rawBoxes) {
    if (
      typeof box?.backendNodeId === "number" &&
      Number.isInteger(box.backendNodeId) &&
      box.backendNodeId > 0 &&
      typeof box.x === "number" &&
      Number.isFinite(box.x) &&
      typeof box.y === "number" &&
      Number.isFinite(box.y) &&
      typeof box.width === "number" &&
      Number.isFinite(box.width) &&
      box.width > 0 &&
      typeof box.height === "number" &&
      Number.isFinite(box.height) &&
      box.height > 0
    ) {
      clean.push({
        backendNodeId: box.backendNodeId,
        x: box.x,
        y: box.y,
        width: box.width,
        height: box.height,
      });
    }
  }
  return clean;
}

function sanitizeOpaqueFillResponse(
  expectedFieldId: string,
  response: OpaqueFillIpcResponse,
): OpaqueFillIpcResponse {
  if (response.ok) {
    return {
      ok: true,
      fieldId: expectedFieldId,
      redactedBoxes: sanitizeOpaqueFillBoxes(response.redactedBoxes),
    };
  }
  const errorCode = ALLOWED_OPAQUE_FILL_ERROR_CODES.has(response.errorCode)
    ? response.errorCode
    : "E_OPAQUE_FILL_FAILED";
  return {
    ok: false,
    fieldId: expectedFieldId,
    redactedBoxes: [],
    errorCode,
  };
}

export interface AmbientBridgeHost {
  pushStatus(status: AmbientStatus): void;
  getStatus(): AmbientStatus | null;
  getStats(): AmbientControllerStats;
  triggerEstop(source?: EstopTriggerEvent["source"]): void;
  jumpToCard(cardId: string): void;
}

export interface BridgeHost {
  info: () => DesktopInfo;
  /** The server origin the window may call from, null before it loaded. */
  origin: () => string | null;
  window: () => BrowserWindow | null;
  /** Bring the window up (a notification was clicked). */
  showWindow: () => void;
  setBadge: (count: number) => void;
  icon: string;
  log: (message: string) => void;
  /** Native browser views (§17 Phase 2). */
  browser: {
    show(sessionId: string, bounds: NativeBrowserBounds): void;
    hide(sessionId: string): void;
    capture(sessionId: string): Promise<string | null>;
    inspect(sessionId: string): void;
  };
  ambient?: AmbientBridgeHost;
  opaqueFill?: OpaqueFillBridgeHost;
  isRemote?: () => boolean;
}

const AmbientCardIdSchema = z.string().regex(/^[a-zA-Z0-9._-]{1,96}$/);
const EstopTriggerSourceSchema = z.enum([
  "tray_menu",
  "focused_shortcut",
  "global_shortcut",
  "api",
]);

const PickFolder = z
  .object({ title: z.string().max(200).optional(), defaultPath: z.string().max(4096).optional() })
  .default({});

/**
 * The main-process side of `window.codedenDesktop` (§17). Calls are accepted only from the
 * CodeDen window showing the server's UI, and every payload is validated.
 */
export function registerBridge(host: BridgeHost): void {
  const trusted = (event: IpcMainEvent | IpcMainInvokeEvent): boolean => {
    const origin = host.origin();
    const url = event.senderFrame?.url ?? "";
    const ok = origin !== null && isServerUrl(url, origin);
    if (!ok) host.log(`bridge: ignored a call from ${url || "an unknown frame"}`);
    return ok;
  };

  ipcMain.handle(CHANNELS.info, (event) => (trusted(event) ? host.info() : null));

  ipcMain.handle(CHANNELS.pickFolder, async (event, raw) => {
    if (!trusted(event) || host.isRemote?.()) return null;
    const opts = PickFolder.parse(raw ?? {});
    const win = BrowserWindow.fromWebContents(event.sender) ?? host.window();
    const options = {
      title: opts.title ?? "Choose a folder",
      defaultPath: opts.defaultPath,
      properties: ["openDirectory", "createDirectory"] as Array<
        "openDirectory" | "createDirectory"
      >,
    };
    const result = win
      ? await dialog.showOpenDialog(win, options)
      : await dialog.showOpenDialog(options);
    return result.canceled ? null : (result.filePaths[0] ?? null);
  });

  // A notification with the tag of one still on screen replaces it (a grouped burst stays one).
  const notifier = createNotifier(
    (opts) =>
      new Notification({ ...opts, icon: process.platform === "darwin" ? undefined : host.icon }),
    (tag) => {
      host.showWindow();
      if (tag) host.window()?.webContents.send(CHANNELS.notificationClick, tag);
    },
  );
  ipcMain.on(CHANNELS.notify, (event, raw) => {
    if (!trusted(event) || !Notification.isSupported()) return;
    const parsed = DesktopNotification.safeParse(raw);
    if (!parsed.success) return;
    notifier.show({
      title: parsed.data.title,
      body: parsed.data.body ?? "",
      tag: parsed.data.tag || undefined,
    });
  });

  ipcMain.on(CHANNELS.openExternal, (event, raw) => {
    if (!trusted(event) || typeof raw !== "string") return;
    const url = externalUrl(raw);
    if (url) void shell.openExternal(url);
  });

  ipcMain.on(CHANNELS.setBadge, (event, raw) => {
    if (!trusted(event)) return;
    const count = z.int().min(0).max(100_000).safeParse(raw);
    if (count.success) host.setBadge(count.data);
  });

  // Native browser views: the UI only places them; tabs and navigation go through the server.
  ipcMain.on(CHANNELS.browserShow, (event, raw) => {
    if (!trusted(event)) return;
    const show = NativeBrowserShow.safeParse(raw);
    if (show.success) host.browser.show(show.data.sessionId, show.data.bounds);
  });
  ipcMain.on(CHANNELS.browserHide, (event, raw) => {
    if (!trusted(event)) return;
    const sessionId = Id.safeParse(raw);
    if (sessionId.success) host.browser.hide(sessionId.data);
  });
  ipcMain.handle(CHANNELS.browserCapture, (event, raw) => {
    if (!trusted(event)) return null;
    const sessionId = Id.safeParse(raw);
    return sessionId.success ? host.browser.capture(sessionId.data) : null;
  });
  ipcMain.on(CHANNELS.browserInspect, (event, raw) => {
    if (!trusted(event)) return;
    const sessionId = Id.safeParse(raw);
    if (sessionId.success) host.browser.inspect(sessionId.data);
  });

  ipcMain.on(AMBIENT_IPC_CHANNELS.statusPush, (event, raw) => {
    if (!trusted(event) || !host.ambient) return;
    const parsed = AmbientStatusSchema.safeParse(raw);
    if (parsed.success) host.ambient.pushStatus(parsed.data);
  });
  ipcMain.handle(AMBIENT_IPC_CHANNELS.statusGet, (event) => {
    if (!trusted(event) || !host.ambient) return null;
    return host.ambient.getStatus();
  });
  ipcMain.handle(AMBIENT_IPC_CHANNELS.statsGet, (event) => {
    if (!trusted(event) || !host.ambient) return null;
    return host.ambient.getStats();
  });
  ipcMain.handle(AMBIENT_IPC_CHANNELS.estopTrigger, (event, rawSource) => {
    if (!trusted(event) || !host.ambient) return null;
    const parsedSource = EstopTriggerSourceSchema.safeParse(rawSource);
    host.ambient.triggerEstop(parsedSource.success ? parsedSource.data : "api");
    return host.ambient.getStatus();
  });
  ipcMain.on(AMBIENT_IPC_CHANNELS.jumpToCard, (event, rawCardId) => {
    if (!trusted(event) || !host.ambient) return;
    const parsed = AmbientCardIdSchema.safeParse(rawCardId);
    if (parsed.success) host.ambient.jumpToCard(parsed.data);
  });

  ipcMain.handle(OPAQUE_FILL_IPC_CHANNELS.execute, async (event, raw) => {
    if (!trusted(event) || !host.opaqueFill) return null;
    const parsed = OpaqueFillIpcRequestSchema.safeParse(raw);
    if (!parsed.success) {
      return {
        ok: false,
        fieldId: "",
        redactedBoxes: [],
        errorCode: "E_INVALID_REQUEST",
      } satisfies OpaqueFillIpcResponse;
    }
    if (host.isRemote?.()) {
      return {
        ok: false,
        fieldId: parsed.data.fieldId,
        redactedBoxes: [],
        errorCode: "E_ESTOPPED",
      } satisfies OpaqueFillIpcResponse;
    }
    try {
      const response = await host.opaqueFill.execute(parsed.data);
      return sanitizeOpaqueFillResponse(parsed.data.fieldId, response);
    } catch {
      return {
        ok: false,
        fieldId: parsed.data.fieldId,
        redactedBoxes: [],
        errorCode: "E_OPAQUE_FILL_FAILED",
      } satisfies OpaqueFillIpcResponse;
    }
  });
}
