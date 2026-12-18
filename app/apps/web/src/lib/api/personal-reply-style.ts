import {
  type NetworkStatus,
  PersonalAssistContext,
  PersonalDraftStyleError,
  type PersonalDraftStyleErrorCode,
  PersonalReplyStyle,
  PersonalStyleAccess,
  PersonalStyleAdded,
  PersonalStyleDeviceId,
  PersonalStyleRemoved,
  PersonalStyleRevoked,
  PersonalStyleText,
  type RemoteDevice,
} from "@codeden/contracts";
import { serverOrigin } from "@/lib/api";
import { isClientDisconnected } from "@/lib/offline-guard";
import { useConnectionStore } from "@/stores/connection";

export type PersonalStyleChange =
  | { kind: "add"; text: string }
  | { kind: "remove"; exampleId: string }
  | { kind: "revoke" };

export class StyleChangeRejected extends Error {}
export class StyleSessionEnded extends Error {}
export class StyleUnavailable extends Error {}
export class StyleApplyRefused extends Error {
  constructor(readonly code: PersonalDraftStyleErrorCode) {
    super(code);
  }
}
class DeviceMissing extends StyleSessionEnded {}

const exampleListeners = new Set<(accountId: string) => void>();

export function onPersonalExamplesChanged(listener: (accountId: string) => void) {
  exampleListeners.add(listener);
  return () => {
    exampleListeners.delete(listener);
  };
}

function examplesChanged(accountId: string) {
  for (const listener of [...exampleListeners]) listener(accountId);
}

export async function openPersonalContext(signal: AbortSignal) {
  const connection = useConnectionStore.getState();
  function checkSession() {
    const current = useConnectionStore.getState();
    if (
      signal.aborted ||
      current.auth !== "ok" ||
      current.checkingDrafts ||
      current.accountScope !== connection.accountScope ||
      current.draftScope !== connection.draftScope ||
      current.hostInstanceId !== connection.hostInstanceId ||
      isClientDisconnected()
    ) {
      throw new StyleSessionEnded("Session ended");
    }
  }
  async function readJson(res: Response): Promise<unknown> {
    try {
      return await res.json();
    } finally {
      checkSession();
    }
  }
  async function request(path: string, method = "GET", body?: object) {
    checkSession();
    const res = await fetch(`${serverOrigin}/api/personal-assist/${path}`, {
      signal,
      credentials: "include",
      cache: "no-store",
      redirect: "error",
      method,
      ...(body
        ? { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }
        : {}),
    });
    checkSession();
    if (!res.ok) {
      if (res.status === 401 || res.status === 403) throw new StyleSessionEnded();
      if (res.status === 404 && path.startsWith("devices/")) throw new DeviceMissing();
      if (res.status === 503) throw new StyleUnavailable();
      if (
        path === "style/examples" &&
        method === "POST" &&
        (res.status === 400 || res.status === 422)
      )
        throw new StyleChangeRejected();
      if (path.startsWith("drafts/")) {
        const refusal = PersonalDraftStyleError.safeParse(await readJson(res));
        if (refusal.success) throw new StyleApplyRefused(refusal.data.error.code);
      }
      throw new Error("Style unavailable");
    }
    return readJson(res);
  }
  async function identity() {
    const result = PersonalAssistContext.safeParse(await request("context"));
    if (!result.success) throw new StyleSessionEnded();
    return result.data;
  }
  const context = await identity();
  const { accountId } = context;
  async function verify() {
    const next = await identity();
    if (next.accountId !== accountId || next.deviceId !== context.deviceId)
      throw new StyleSessionEnded("Session changed");
  }
  return { context, request, verify, checkSession };
}

export async function openPersonalStyle(signal: AbortSignal) {
  const {
    context: { accountId },
    request,
    verify,
  } = await openPersonalContext(signal);
  const query = new URLSearchParams({ accountId });
  async function read() {
    const style = PersonalReplyStyle.parse(await request(`style?${query}`));
    if (style.accountId !== accountId) throw new StyleSessionEnded("Account changed");
    return style;
  }
  async function changeExamples(path: string, method: string, body?: object) {
    let rejected = false;
    try {
      return await request(path, method, body);
    } catch (error) {
      rejected = error instanceof StyleChangeRejected;
      throw error;
    } finally {
      if (!rejected) examplesChanged(accountId);
    }
  }
  let style = await read();
  await verify();
  return {
    get style() {
      return style;
    },
    async change(change: PersonalStyleChange) {
      await verify();
      if (change.kind === "add") {
        const input = { accountId, text: PersonalStyleText.parse(change.text) };
        const { example } = PersonalStyleAdded.parse(
          await changeExamples("style/examples", "POST", input),
        );
        if (example.accountId !== accountId) throw new StyleSessionEnded("Account changed");
      } else if (change.kind === "remove") {
        const example = style.examples.find((item) => item.exampleId === change.exampleId);
        if (!example) throw new Error("Unknown example");
        PersonalStyleRemoved.parse(
          await changeExamples(
            `style/examples/${encodeURIComponent(example.exampleId)}?${query}`,
            "DELETE",
          ),
        );
      } else {
        PersonalStyleRevoked.parse(await changeExamples("style/revoke", "POST", { accountId }));
        await verify();
        style = { accountId, styleActive: false, examples: [] };
        return style;
      }
      style = await read();
      await verify();
      return style;
    },
  };
}

export function personalStyleDevices(status: NetworkStatus): RemoteDevice[] {
  if (status.remote !== false || status.devices.some((device) => device.current)) return [];
  return status.devices.filter(
    (device) =>
      !!(device.label.trim() || device.platform?.trim()) &&
      device.scope === "mobile:standard" &&
      Date.parse(device.expiresAt) > Date.now() &&
      PersonalStyleDeviceId.safeParse(device.id).success &&
      status.devices.filter((other) => other.id === device.id).length === 1,
  );
}

export async function openPersonalDevices(
  status: NetworkStatus,
  getStatus: () => Promise<NetworkStatus>,
  signal: AbortSignal,
) {
  const devices = personalStyleDevices(status);
  if (!devices.length) throw new StyleSessionEnded("No linked devices");
  const { context, request, verify } = await openPersonalContext(signal);
  const path = (id: string) => `devices/${encodeURIComponent(id)}/access`;
  const check = async (id: string) => PersonalStyleAccess.parse(await request(path(id))).allowed;
  const access = await Promise.allSettled(
    devices
      .filter((d) => d.id !== context.deviceId)
      .map(async (device) => ({ device, allowed: await check(device.id) })),
  );
  let partial = false;
  let unavailable = false;
  for (const result of access) {
    if (result.status === "fulfilled" || result.reason instanceof DeviceMissing) continue;
    if (result.reason instanceof StyleSessionEnded) throw result.reason;
    if (result.reason instanceof StyleUnavailable) unavailable = true;
    partial = true;
  }
  await verify();
  if (unavailable) throw new StyleUnavailable();
  const rows = access.flatMap((result) => (result.status === "fulfilled" ? [result.value] : []));
  return {
    rows,
    partial,
    async change(id: string, allowed: boolean) {
      const previous = rows.find((item) => item.device.id === id);
      if (!previous || previous.allowed === allowed) throw new Error("Invalid access request");
      const active = personalStyleDevices(await getStatus()).find((device) => device.id === id);
      if (
        !active ||
        active.createdAt !== previous.device.createdAt ||
        active.label !== previous.device.label ||
        active.platform !== previous.device.platform
      )
        throw new StyleSessionEnded("Device unavailable");
      try {
        if ((await check(id)) !== previous.allowed) throw new Error("Permission changed");
        await verify();
        if (Date.parse(active.expiresAt) <= Date.now())
          throw new StyleSessionEnded("Device expired");
        const next = PersonalStyleAccess.parse(
          await request(path(id), "PUT", { accountId: context.accountId, allowed }),
        );
        if (next.allowed !== allowed) throw new Error("Access change failed");
        await verify();
        previous.allowed = next.allowed;
      } catch (error) {
        if (!(error instanceof DeviceMissing)) throw error;
        await verify();
        const index = rows.indexOf(previous);
        if (index >= 0) rows.splice(index, 1);
      }
      return rows.map((row) => ({ ...row }));
    },
  };
}
