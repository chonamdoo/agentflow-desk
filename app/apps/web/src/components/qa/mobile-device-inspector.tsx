import { skipToken, useMutation, useQuery } from "@tanstack/react-query";
import { Activity, Camera, GitCompare, Layers, Play, RefreshCw, ShieldAlert } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import {
  type ElementActionRequest,
  ElementActionRequestSchema,
  type ElementActionResponse,
  isValidAndroidPackage,
  type MobileBaselineResponse,
  type MobileCompareResponse,
  type MobileDevice,
  type MobileFrameStatsResponse,
  type MobileHierarchyResponse,
  type ScrollDirection,
  type UiNode,
  type UiSelector,
} from "@/lib/api/mobile-qa-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, type MessageParams, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { canMutateQaSession, formatBytes, type QaSessionScope } from "./qa-helpers";

type ElementActionKind = ElementActionRequest["action"];
type TranslateFn = (key: MessageKey, params?: MessageParams) => string;

interface ScopedInspectorState {
  readonly scopeKey: string;
  readonly hierarchy: MobileHierarchyResponse | null;
  readonly actionResult: ElementActionResponse | null;
  readonly baseline: MobileBaselineResponse | null;
  readonly compareResult: MobileCompareResponse | null;
  readonly frameStats: MobileFrameStatsResponse | null;
  readonly error: string | null;
}

function emptyScopedState(scopeKey: string): ScopedInspectorState {
  return {
    scopeKey,
    hierarchy: null,
    actionResult: null,
    baseline: null,
    compareResult: null,
    frameStats: null,
    error: null,
  };
}

function isDeviceRunning(device: MobileDevice): boolean {
  const lower = device.state.trim().toLowerCase();
  return lower === "booted" || lower === "device" || lower === "online" || lower === "running";
}

function formatInspectorError(err: unknown, t: TranslateFn): string {
  if (err instanceof ApiRequestError) {
    if (err.code === "element_not_found") return t("qa.inspector.error.elementNotFound");
    if (err.code === "baseline_not_found") return t("qa.inspector.error.baselineNotFound");
    if (err.code === "ambiguous_selector") return t("qa.inspector.error.ambiguousSelector");
    if (err.code === "element_disabled") return t("qa.inspector.error.elementDisabled");
    if (err.code === "capability_unavailable") {
      return err.capabilityReason ? `${err.message} (${err.capabilityReason})` : err.message;
    }
    if (err.code === "qa_timeout") return t("qa.inspector.error.timeout");
    return err.message;
  }
  return err instanceof Error ? err.message : String(err);
}

export function MobileDeviceInspector({
  projectId,
  afRun,
  sessionScope,
}: {
  projectId: string;
  afRun: string;
  sessionScope: QaSessionScope | null | undefined;
}) {
  const client = useClient();
  const { t } = useI18n();
  const authEpoch = useComposerDraftAuthEpoch();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const mobileToolingAvailable = isCapabilityAvailable(capabilities, "qa.mobile_tooling");
  const canMutate = canMutateQaSession(sessionScope);

  const [selectedDeviceKey, setSelectedDeviceKey] = useState<string>("");
  const [selector, setSelector] = useState<UiSelector>({});
  const [actionKind, setActionKind] = useState<ElementActionKind>("tap");
  const [inputText, setInputText] = useState("");
  const [timeoutMs, setTimeoutMs] = useState("5000");
  const [pollIntervalMs, setPollIntervalMs] = useState("400");
  const [scrollDirection, setScrollDirection] = useState<ScrollDirection>("down");
  const [maxSwipes, setMaxSwipes] = useState("5");
  const [launchPackage, setLaunchPackage] = useState("");
  const [launchActivity, setLaunchActivity] = useState("");
  const [framePackage, setFramePackage] = useState("");

  const devicesQuery = useQuery({
    queryKey: ["qa", "mobile", "devices", projectId, afRun, authEpoch] as const,
    queryFn: mobileToolingAvailable
      ? ({ signal }) => client.qa.mobile.listMobileDevices({ signal })
      : skipToken,
    staleTime: 10_000,
    retry: false,
  });

  const devices = devicesQuery.data?.devices ?? [];
  const activeDevice =
    devices.find((d) => `${d.platform}:${d.deviceId}` === selectedDeviceKey) ?? devices[0] ?? null;
  const activeDeviceKey = activeDevice ? `${activeDevice.platform}:${activeDevice.deviceId}` : "";
  const currentScopeKey = `${projectId}|${afRun}|${activeDeviceKey}|${sessionScope ?? ""}|${authEpoch}`;

  const [scopedState, setScopedState] = useState<ScopedInspectorState>(() =>
    emptyScopedState(currentScopeKey),
  );

  if (scopedState.scopeKey !== currentScopeKey) {
    setScopedState(emptyScopedState(currentScopeKey));
    setSelector({});
    setInputText("");
    setLaunchPackage("");
    setLaunchActivity("");
    setFramePackage("");
  }

  const activeState =
    scopedState.scopeKey === currentScopeKey ? scopedState : emptyScopedState(currentScopeKey);

  const isIosBlocked = activeDevice?.platform === "ios";
  const isAndroidStopped =
    activeDevice !== null && activeDevice.platform === "android" && !isDeviceRunning(activeDevice);
  const inspectionAllowed =
    mobileToolingAvailable && activeDevice !== null && !isIosBlocked && !isAndroidStopped;

  const hierarchyMutation = useMutation({
    mutationFn: async (scopeKey: string) => {
      if (!activeDevice || !inspectionAllowed) {
        throw new Error("Device inspection is blocked");
      }
      const data = await client.qa.mobile.getMobileHierarchy(
        activeDevice.platform,
        activeDevice.deviceId,
      );
      return { scopeKey, data };
    },
    onSuccess: ({ scopeKey, data }) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, hierarchy: data, error: null } : prev,
      );
    },
    onError: (err, scopeKey) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, error: formatInspectorError(err, t) } : prev,
      );
    },
  });

  const elementActionMutation = useMutation({
    mutationFn: async ({
      scopeKey,
      request,
    }: {
      scopeKey: string;
      request: ElementActionRequest;
    }) => {
      if (!activeDevice || !inspectionAllowed || !canMutate) {
        throw new Error("Device mutation is blocked");
      }
      const data = await client.qa.mobile.performMobileElementAction(
        activeDevice.platform,
        activeDevice.deviceId,
        request,
      );
      return { scopeKey, data };
    },
    onSuccess: ({ scopeKey, data }) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, actionResult: data, error: null } : prev,
      );
    },
    onError: (err, vars) => {
      setScopedState((prev) =>
        prev.scopeKey === vars.scopeKey ? { ...prev, error: formatInspectorError(err, t) } : prev,
      );
    },
  });

  const baselineMutation = useMutation({
    mutationFn: async (scopeKey: string) => {
      if (!activeDevice || !inspectionAllowed || !canMutate) {
        throw new Error("Device baseline capture is blocked");
      }
      const data = await client.qa.mobile.captureMobileBaseline(
        activeDevice.platform,
        activeDevice.deviceId,
      );
      return { scopeKey, data };
    },
    onSuccess: ({ scopeKey, data }) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, baseline: data, error: null } : prev,
      );
    },
    onError: (err, scopeKey) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, error: formatInspectorError(err, t) } : prev,
      );
    },
  });

  const compareMutation = useMutation({
    mutationFn: async (scopeKey: string) => {
      if (!activeDevice || !inspectionAllowed || !canMutate) {
        throw new Error("Device comparison is blocked");
      }
      const data = await client.qa.mobile.compareMobileBaseline(
        activeDevice.platform,
        activeDevice.deviceId,
      );
      return { scopeKey, data };
    },
    onSuccess: ({ scopeKey, data }) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, compareResult: data, error: null } : prev,
      );
    },
    onError: (err, scopeKey) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, error: formatInspectorError(err, t) } : prev,
      );
    },
  });

  const framestatsMutation = useMutation({
    mutationFn: async ({ scopeKey, pkg }: { scopeKey: string; pkg: string }) => {
      if (!activeDevice || !inspectionAllowed) {
        throw new Error("Device framestats inspection is blocked");
      }
      const data = await client.qa.mobile.getMobileFrameStats(
        activeDevice.platform,
        activeDevice.deviceId,
        pkg,
      );
      return { scopeKey, data };
    },
    onSuccess: ({ scopeKey, data }) => {
      setScopedState((prev) =>
        prev.scopeKey === scopeKey ? { ...prev, frameStats: data, error: null } : prev,
      );
    },
    onError: (err, vars) => {
      setScopedState((prev) =>
        prev.scopeKey === vars.scopeKey ? { ...prev, error: formatInspectorError(err, t) } : prev,
      );
    },
  });

  const busy =
    hierarchyMutation.isPending ||
    elementActionMutation.isPending ||
    baselineMutation.isPending ||
    compareMutation.isPending ||
    framestatsMutation.isPending;

  const setLocalError = (message: string | null) => {
    setScopedState((prev) =>
      prev.scopeKey === currentScopeKey ? { ...prev, error: message } : prev,
    );
  };

  const selectNode = (node: UiNode) => {
    const next: UiSelector = {};
    if (node.resourceId) next.resourceId = node.resourceId;
    if (node.text) next.text = node.text;
    if (node.contentDesc) next.contentDesc = node.contentDesc;
    if (node.className) next.className = node.className;
    if (node.packageName) next.packageName = node.packageName;
    setSelector(next);
    if (node.packageName && !framePackage) setFramePackage(node.packageName);
    if (node.packageName && !launchPackage) setLaunchPackage(node.packageName);
  };

  const buildCleanedSelector = (): UiSelector => {
    const cleaned: Record<string, string> = {};
    if (selector.resourceId?.trim()) cleaned.resourceId = selector.resourceId.trim();
    if (selector.text?.trim()) cleaned.text = selector.text.trim();
    if (selector.contentDesc?.trim()) cleaned.contentDesc = selector.contentDesc.trim();
    if (selector.className?.trim()) cleaned.className = selector.className.trim();
    if (selector.packageName?.trim()) cleaned.packageName = selector.packageName.trim();
    return cleaned as UiSelector;
  };

  const handleRunElementAction = () => {
    if (!inspectionAllowed || !canMutate || busy) return;
    let draft: unknown;
    switch (actionKind) {
      case "tap":
        draft = { action: "tap", selector: buildCleanedSelector() };
        break;
      case "input":
        draft = {
          action: "input",
          selector: buildCleanedSelector(),
          inputText,
        };
        break;
      case "wait":
        draft = {
          action: "wait",
          selector: buildCleanedSelector(),
          timeoutMs: Number(timeoutMs),
          pollIntervalMs: Number(pollIntervalMs),
        };
        break;
      case "scroll":
        draft = {
          action: "scroll",
          selector: buildCleanedSelector(),
          direction: scrollDirection,
          maxSwipes: Number(maxSwipes),
        };
        break;
      case "launch_app":
        draft = {
          action: "launch_app",
          package: launchPackage.trim(),
          ...(launchActivity.trim() ? { activity: launchActivity.trim() } : {}),
        };
        break;
    }
    const parsed = ElementActionRequestSchema.safeParse(draft);
    if (!parsed.success) {
      setLocalError(parsed.error.issues[0]?.message ?? "Invalid element action input");
      return;
    }
    setLocalError(null);
    elementActionMutation.mutate({ scopeKey: currentScopeKey, request: parsed.data });
  };

  const handleFetchFramestats = () => {
    if (!inspectionAllowed || busy) return;
    const trimmed = framePackage.trim();
    if (!isValidAndroidPackage(trimmed)) {
      setLocalError(t("qa.inspector.invalidPackage"));
      return;
    }
    setLocalError(null);
    framestatsMutation.mutate({ scopeKey: currentScopeKey, pkg: trimmed });
  };

  if (!mobileToolingAvailable) {
    return (
      <section
        data-testid="mobile-device-inspector"
        className="card space-y-[var(--s2u)] p-[var(--s4u)]"
      >
        <div className="flex items-center gap-[var(--s2u)]">
          <ShieldAlert className="size-4 text-[var(--fg3)]" />
          <p className="t-ui text-[var(--fg)]">{t("qa.inspector.title")}</p>
        </div>
        <p className="t-2xs ink3" data-testid="mobile-inspector-capability-blocked">
          {t("qa.inspector.capabilityBlocked")}
        </p>
      </section>
    );
  }

  return (
    <section
      data-testid="mobile-device-inspector"
      className="card space-y-[var(--s3u)] p-[var(--s4u)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
        <div>
          <p className="t-ui text-[var(--fg)]">{t("qa.inspector.title")}</p>
          <p className="t-3xs ink4">{t("qa.inspector.notRunDone")}</p>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          data-testid="mobile-inspector-refresh-devices"
          disabled={devicesQuery.isFetching}
          onClick={() => void devicesQuery.refetch()}
        >
          <RefreshCw className="mr-1.5 size-3.5" />
          {t("qa.inspector.refreshDevices")}
        </Button>
      </div>

      {!canMutate && (
        <p className="t-2xs text-[var(--needs)]" data-testid="mobile-inspector-readonly-notice">
          {t("qa.inspector.readOnlyNotice")}
        </p>
      )}

      {devices.length === 0 ? (
        <p className="t-2xs ink3" data-testid="mobile-inspector-empty-devices">
          {t("qa.inspector.emptyDevices")}
        </p>
      ) : (
        <div className="space-y-[var(--s3u)]">
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <select
              aria-label={t("qa.inspector.title")}
              data-testid="mobile-inspector-device-select"
              value={activeDeviceKey}
              onChange={(event) => setSelectedDeviceKey(event.target.value)}
              className="in h-8 px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
            >
              {devices.map((device) => {
                const key = `${device.platform}:${device.deviceId}`;
                return (
                  <option key={key} value={key}>
                    {device.platform.toUpperCase()} · {device.name} ({device.state})
                  </option>
                );
              })}
            </select>
          </div>

          {isIosBlocked && (
            <div
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] text-xs text-[var(--needs)]"
              data-testid="mobile-inspector-ios-blocked"
            >
              <p>{t("qa.inspector.unsupported")}</p>
              <p className="mt-1 font-mono text-[var(--fg3)]">
                {activeDevice?.touchBlockedReason || "qa.ios_simulator_input / not_built"}
              </p>
            </div>
          )}

          {isAndroidStopped && (
            <p
              className="text-xs text-[var(--needs)]"
              data-testid="mobile-inspector-android-stopped"
            >
              {activeDevice?.canBoot === false && activeDevice.bootBlockedReason
                ? activeDevice.bootBlockedReason
                : t("qa.inspector.deviceStopped")}
            </p>
          )}

          {activeState.error && (
            <p
              className="text-xs text-[var(--needs)]"
              data-testid="mobile-inspector-error"
              role="alert"
            >
              {activeState.error}
            </p>
          )}

          <div className="flex flex-wrap gap-[var(--s2u)]">
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="mobile-inspector-hierarchy-btn"
              disabled={!inspectionAllowed || busy}
              onClick={() => hierarchyMutation.mutate(currentScopeKey)}
            >
              <Layers className="mr-1.5 size-3.5" />
              {t("qa.inspector.hierarchy")}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="mobile-inspector-baseline-btn"
              disabled={!inspectionAllowed || !canMutate || busy}
              onClick={() => baselineMutation.mutate(currentScopeKey)}
            >
              <Camera className="mr-1.5 size-3.5" />
              {t("qa.inspector.baseline")}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="mobile-inspector-compare-btn"
              disabled={!inspectionAllowed || !canMutate || busy}
              onClick={() => compareMutation.mutate(currentScopeKey)}
            >
              <GitCompare className="mr-1.5 size-3.5" />
              {t("qa.inspector.compare")}
            </Button>
          </div>

          {activeState.hierarchy && (
            <div
              className="space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/60 p-[var(--s3u)]"
              data-testid="mobile-inspector-hierarchy-list"
            >
              <p className="text-xs text-[var(--fg3)]">
                Nodes:{" "}
                <span className="font-mono text-[var(--fg)]">
                  {activeState.hierarchy.nodeCount}
                </span>
                {activeState.hierarchy.truncated ? " (truncated)" : ""}
              </p>
              <ul className="max-h-40 space-y-1 overflow-y-auto">
                {activeState.hierarchy.nodes.map((node, index) => (
                  <li
                    key={`${node.resourceId}-${node.className}-${node.bounds.left}-${node.bounds.top}-${node.bounds.right}-${node.bounds.bottom}-${node.text}`}
                  >
                    <button
                      type="button"
                      data-testid={`mobile-inspector-node-${index}`}
                      className="row-item w-full justify-between py-1 text-left text-xs"
                      onClick={() => selectNode(node)}
                    >
                      <span className="truncate font-mono text-[var(--fg)]">
                        {node.resourceId || node.text || node.className}
                      </span>
                      <span className="chip t-3xs">{node.text || node.contentDesc || "node"}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}

          <div
            className="space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/40 p-[var(--s3u)]"
            data-testid="mobile-inspector-action-form"
          >
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              <select
                aria-label={t("qa.inspector.elementAction")}
                data-testid="mobile-inspector-action-kind"
                value={actionKind}
                onChange={(event) => setActionKind(event.target.value as ElementActionKind)}
                className="in h-8 px-2 text-xs"
              >
                <option value="tap">tap</option>
                <option value="input">input</option>
                <option value="wait">wait</option>
                <option value="scroll">scroll</option>
                <option value="launch_app">launch_app</option>
              </select>

              {actionKind !== "launch_app" ? (
                <>
                  <input
                    type="text"
                    placeholder="resourceId"
                    data-testid="mobile-inspector-selector-resource-id"
                    value={selector.resourceId ?? ""}
                    onChange={(event) =>
                      setSelector((prev) => ({ ...prev, resourceId: event.target.value }))
                    }
                    className="in h-8 px-2 text-xs"
                  />
                  <input
                    type="text"
                    placeholder="text"
                    data-testid="mobile-inspector-selector-text"
                    value={selector.text ?? ""}
                    onChange={(event) =>
                      setSelector((prev) => ({ ...prev, text: event.target.value }))
                    }
                    className="in h-8 px-2 text-xs"
                  />
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid="mobile-inspector-clear-selector"
                    onClick={() => setSelector({})}
                  >
                    {t("qa.inspector.clearSelector")}
                  </Button>
                </>
              ) : (
                <>
                  <input
                    type="text"
                    placeholder="com.example.app"
                    data-testid="mobile-inspector-launch-package"
                    value={launchPackage}
                    onChange={(event) => setLaunchPackage(event.target.value)}
                    className="in h-8 px-2 text-xs"
                  />
                  <input
                    type="text"
                    placeholder=".MainActivity (optional)"
                    data-testid="mobile-inspector-launch-activity"
                    value={launchActivity}
                    onChange={(event) => setLaunchActivity(event.target.value)}
                    className="in h-8 px-2 text-xs"
                  />
                </>
              )}

              {actionKind === "input" && (
                <input
                  type="text"
                  placeholder="ASCII input text"
                  data-testid="mobile-inspector-input-text"
                  value={inputText}
                  onChange={(event) => setInputText(event.target.value)}
                  className="in h-8 px-2 text-xs"
                />
              )}

              {actionKind === "wait" && (
                <>
                  <input
                    type="number"
                    data-testid="mobile-inspector-wait-timeout"
                    value={timeoutMs}
                    onChange={(event) => setTimeoutMs(event.target.value)}
                    className="in h-8 w-24 px-2 text-xs"
                  />
                  <input
                    type="number"
                    data-testid="mobile-inspector-wait-poll"
                    value={pollIntervalMs}
                    onChange={(event) => setPollIntervalMs(event.target.value)}
                    className="in h-8 w-20 px-2 text-xs"
                  />
                </>
              )}

              {actionKind === "scroll" && (
                <>
                  <select
                    data-testid="mobile-inspector-scroll-direction"
                    value={scrollDirection}
                    onChange={(event) => setScrollDirection(event.target.value as ScrollDirection)}
                    className="in h-8 px-2 text-xs"
                  >
                    <option value="down">down</option>
                    <option value="up">up</option>
                    <option value="left">left</option>
                    <option value="right">right</option>
                  </select>
                  <input
                    type="number"
                    data-testid="mobile-inspector-scroll-swipes"
                    value={maxSwipes}
                    onChange={(event) => setMaxSwipes(event.target.value)}
                    className="in h-8 w-16 px-2 text-xs"
                  />
                </>
              )}

              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="mobile-inspector-action-submit"
                disabled={!inspectionAllowed || !canMutate || busy}
                onClick={handleRunElementAction}
              >
                <Play className="mr-1.5 size-3.5" />
                {t("qa.inspector.elementAction")}
              </Button>
            </div>

            {activeState.actionResult && (
              <p
                className="font-mono text-xs text-[var(--done)]"
                data-testid="mobile-inspector-action-result"
              >
                {activeState.actionResult.action === "tap" ||
                activeState.actionResult.action === "input"
                  ? `${activeState.actionResult.action} ok (${activeState.actionResult.tapped.x}, ${activeState.actionResult.tapped.y})`
                  : activeState.actionResult.action === "wait"
                    ? `wait ok (${activeState.actionResult.attempts} attempts)`
                    : activeState.actionResult.action === "scroll"
                      ? `scroll ok (${activeState.actionResult.swipes} swipes)`
                      : `launch_app ok (${activeState.actionResult.package})`}
              </p>
            )}
          </div>

          {activeState.baseline && (
            <div
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/40 p-[var(--s3u)] text-xs"
              data-testid="mobile-inspector-baseline-result"
            >
              {t("qa.inspector.baselineCaptured", {
                size: formatBytes(activeState.baseline.screenshotBytes),
                count: activeState.baseline.nodeCount,
              })}
            </div>
          )}

          {activeState.compareResult && (
            <div
              className="space-y-1 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/40 p-[var(--s3u)] text-xs"
              data-testid="mobile-inspector-compare-result"
            >
              <p className="font-mono text-[var(--fg)]">
                diff {(activeState.compareResult.pixelChangeRatio * 100).toFixed(2)}% (
                {activeState.compareResult.changedPixels}/{activeState.compareResult.totalPixels}{" "}
                px)
              </p>
              <p className="text-[var(--fg3)]">
                +{activeState.compareResult.addedCount} / -{activeState.compareResult.removedCount}{" "}
                elements
                {activeState.compareResult.dimensionsChanged ? " · dimensions changed" : ""}
              </p>
            </div>
          )}

          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <input
              type="text"
              placeholder="com.example.app"
              data-testid="mobile-inspector-framestats-package"
              value={framePackage}
              onChange={(event) => setFramePackage(event.target.value)}
              className="in h-8 px-2.5 text-xs"
            />
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="mobile-inspector-framestats-btn"
              disabled={!inspectionAllowed || busy}
              onClick={handleFetchFramestats}
            >
              <Activity className="mr-1.5 size-3.5" />
              {t("qa.inspector.framestats")}
            </Button>
          </div>

          {activeState.frameStats && (
            <div
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/40 p-[var(--s3u)] text-xs"
              data-testid="mobile-inspector-framestats-result"
            >
              {!activeState.frameStats.hasFrames ||
              activeState.frameStats.status === "no_frames_recorded" ? (
                <p className="text-[var(--fg3)]" data-testid="mobile-inspector-framestats-empty">
                  {t("qa.inspector.noFrames")}
                </p>
              ) : (
                <p className="font-mono text-[var(--fg)]">
                  frames={activeState.frameStats.totalFrames} janky=
                  {activeState.frameStats.jankyFrames} (
                  {(activeState.frameStats.jankRatio * 100).toFixed(1)}%) p50=
                  {activeState.frameStats.p50Ms}ms p95={activeState.frameStats.p95Ms}ms p99=
                  {activeState.frameStats.p99Ms}ms
                </p>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
