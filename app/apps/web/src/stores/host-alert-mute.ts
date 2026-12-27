import { useSyncExternalStore } from "react";
import { z } from "zod";
import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { HostPressureKind, HostResourcesSnapshot } from "@/generated/contracts";
import { resolveHostPressureKind, withoutHostLoadPressure } from "@/lib/host-resources";
import { isClientDisconnected } from "@/lib/offline-guard";
import { useConnectionStore } from "./connection";

const HOST_ALERT_CLEAR_HOLD_MS = 3 * 60_000;
export const HOST_ALERT_HOUR_MS = 60 * 60_000;
const EXPIRY_SLACK_MS = 1_000;

const MutableKind = z.enum(["cpu", "memory"]);
const HostAlertMute = z.discriminatedUnion("mode", [
  z.object({
    mode: z.literal("until-clear"),
    kind: MutableKind,
    calmSince: z.number().finite().nullable(),
  }),
  z.object({ mode: z.literal("hour"), kind: MutableKind, until: z.number().finite() }),
]);

type HostAlertMute = z.infer<typeof HostAlertMute>;
export type MutableHostPressure = z.infer<typeof MutableKind>;

export function isMutableHostPressure(kind: HostPressureKind | null): kind is MutableHostPressure {
  return kind === "cpu" || kind === "memory";
}

function nextHostAlertMute(
  mute: HostAlertMute | null,
  kind: HostPressureKind | null,
  now: number,
): HostAlertMute | null {
  if (!mute) return null;
  if (kind === "disk") return null;
  if (isMutableHostPressure(kind) && kind !== mute.kind) return null;
  if (mute.mode === "hour") {
    return now < mute.until && mute.until - now <= HOST_ALERT_HOUR_MS ? mute : null;
  }
  if (mute.calmSince === null) return kind === mute.kind ? mute : { ...mute, calmSince: now };
  if (now - mute.calmSince >= HOST_ALERT_CLEAR_HOLD_MS) return null;
  return kind === mute.kind ? { ...mute, calmSince: null } : mute;
}

interface HostAlertMuteState {
  mute: HostAlertMute | null;
  muteUntilClear: (kind: MutableHostPressure) => void;
  muteForHour: (kind: MutableHostPressure) => void;
  observe: (kind: HostPressureKind | null) => void;
}

export const useHostAlertMuteStore = create<HostAlertMuteState>()(
  persist<HostAlertMuteState, [], [], Pick<HostAlertMuteState, "mute">>(
    (set) => ({
      mute: null,
      muteUntilClear: (kind) => set({ mute: { mode: "until-clear", kind, calmSince: null } }),
      muteForHour: (kind) =>
        set({ mute: { mode: "hour", kind, until: Date.now() + HOST_ALERT_HOUR_MS } }),
      observe: (kind) =>
        set((state) => {
          const mute = nextHostAlertMute(state.mute, kind, Date.now());
          return mute === state.mute ? state : { mute };
        }),
    }),
    {
      name: "agentflow.host-alert-mute",
      partialize: ({ mute }) => ({ mute }),
      merge: (persisted, current) => {
        const parsed = z.object({ mute: HostAlertMute }).safeParse(persisted);
        return { ...current, mute: parsed.success ? parsed.data.mute : null };
      },
    },
  ),
);

function observeHostPressure() {
  const { hostResources } = useConnectionStore.getState();
  if (!hostResources || isClientDisconnected()) return;
  useHostAlertMuteStore.getState().observe(resolveHostPressureKind(hostResources));
}

function subscribeHostAlertMute(listener: () => void) {
  let expiry: ReturnType<typeof setTimeout> | undefined;
  const scheduleExpiry = () => {
    clearTimeout(expiry);
    const { mute } = useHostAlertMuteStore.getState();
    if (mute?.mode !== "hour") return;
    expiry = setTimeout(
      observeHostPressure,
      Math.max(0, mute.until - Date.now()) + EXPIRY_SLACK_MS,
    );
  };
  const stopMute = useHostAlertMuteStore.subscribe(() => {
    observeHostPressure();
    scheduleExpiry();
    listener();
  });
  const stopConnection = useConnectionStore.subscribe(observeHostPressure);
  observeHostPressure();
  scheduleExpiry();
  return () => {
    clearTimeout(expiry);
    stopMute();
    stopConnection();
  };
}

export function useShownHostResources(): HostResourcesSnapshot | null {
  const resources = useConnectionStore((s) => s.hostResources);
  const mute = useSyncExternalStore(
    subscribeHostAlertMute,
    () => useHostAlertMuteStore.getState().mute,
    () => null,
  );
  const kind = resolveHostPressureKind(resources);
  if (!resources || !isMutableHostPressure(kind)) return resources;
  return nextHostAlertMute(mute, kind, Date.now()) ? withoutHostLoadPressure(resources) : resources;
}
