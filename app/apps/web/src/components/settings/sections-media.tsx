import type { Settings } from "@codeden/contracts";
import { AlertTriangle, BellRing, Volume2 } from "lucide-react";
import { useRef, useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
} from "@/lib/api/http-orchestration";
import { chime } from "@/lib/attention/chime";
import { deliverNotificationChannel } from "@/lib/attention/delivery";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import {
  hasSettingsServerSwitched,
  Segmented,
  SettingRow,
  SettingsSection,
  useSettings,
} from "./settings-ui";

type NotificationCategories = Settings["notifications"]["categories"];
type NotificationCategoryKey = keyof NotificationCategories;
type NotificationCategoriesPatch = Partial<Record<NotificationCategoryKey, boolean>>;
type NotificationSummaryPreset = "all" | "needs_you" | "custom";

interface CategoryMeta {
  id: NotificationCategoryKey;
  labelKey: MessageKey;
  helpKey: MessageKey;
}

const CATEGORIES: readonly CategoryMeta[] = [
  {
    id: "needs_you",
    labelKey: "settings.notifications.catNeedsYou",
    helpKey: "settings.notifications.catNeedsYouHelp",
  },
  {
    id: "failure",
    labelKey: "settings.notifications.catFailure",
    helpKey: "settings.notifications.catFailureHelp",
  },
  {
    id: "turn_completed",
    labelKey: "settings.notifications.catTurnCompleted",
    helpKey: "settings.notifications.catTurnCompletedHelp",
  },
  {
    id: "factory",
    labelKey: "settings.notifications.catFactory",
    helpKey: "settings.notifications.catFactoryHelp",
  },
  {
    id: "automation",
    labelKey: "settings.notifications.catAutomation",
    helpKey: "settings.notifications.catAutomationHelp",
  },
];

function getVisibleCategories(supportsTurnCompleted: boolean): readonly CategoryMeta[] {
  return supportsTurnCompleted ? CATEGORIES : CATEGORIES.filter((c) => c.id !== "turn_completed");
}

function readCategory(categories: NotificationCategories, id: NotificationCategoryKey): boolean {
  if (id === "turn_completed") {
    return categories.turn_completed ?? categories.needs_you;
  }
  return categories[id];
}

function deriveSummaryPreset(
  categories: NotificationCategories,
  visible: readonly CategoryMeta[],
): NotificationSummaryPreset {
  if (visible.every((c) => readCategory(categories, c.id))) {
    return "all";
  }
  const needsOnly =
    readCategory(categories, "needs_you") &&
    readCategory(categories, "failure") &&
    visible.every(
      (c) => c.id === "needs_you" || c.id === "failure" || !readCategory(categories, c.id),
    );
  return needsOnly ? "needs_you" : "custom";
}

function presetTarget(
  preset: Exclude<NotificationSummaryPreset, "custom">,
  id: NotificationCategoryKey,
): boolean {
  if (preset === "all") return true;
  return id === "needs_you" || id === "failure";
}

function buildPresetPatch(
  categories: NotificationCategories,
  supportsTurnCompleted: boolean,
  preset: Exclude<NotificationSummaryPreset, "custom">,
): { patch: NotificationCategoriesPatch; keys: NotificationCategoryKey[] } {
  const patch: NotificationCategoriesPatch = {};
  const keys: NotificationCategoryKey[] = [];
  for (const c of getVisibleCategories(supportsTurnCompleted)) {
    const nextVal = presetTarget(preset, c.id);
    if (readCategory(categories, c.id) !== nextVal) {
      patch[c.id] = nextVal;
      keys.push(c.id);
    }
  }
  if (supportsTurnCompleted && patch.needs_you !== undefined) {
    const turnTarget = presetTarget(preset, "turn_completed");
    if (patch.needs_you !== turnTarget && patch.turn_completed === undefined) {
      patch.turn_completed = turnTarget;
      keys.push("turn_completed");
    }
  }
  return { patch, keys };
}

function categoryPatch(id: NotificationCategoryKey, on: boolean): NotificationCategoriesPatch {
  switch (id) {
    case "needs_you":
      return { needs_you: on };
    case "failure":
      return { failure: on };
    case "turn_completed":
      return { turn_completed: on };
    case "factory":
      return { factory: on };
    case "automation":
      return { automation: on };
  }
}

function presetLabelKey(preset: NotificationSummaryPreset): MessageKey {
  switch (preset) {
    case "all":
      return "settings.notifications.summaryAll";
    case "needs_you":
      return "settings.notifications.summaryNeedsYou";
    case "custom":
      return "settings.notifications.summaryCustom";
  }
}

interface PendingCategoryRequest {
  id: number;
  serverGuard: ArchiveConnectionGuard;
  keys: readonly NotificationCategoryKey[];
}

interface CategoryNotice {
  serverGuard: ArchiveConnectionGuard;
  messageKey: MessageKey;
  presetLabelKey?: MessageKey;
  isError: boolean;
  retryPatch: NotificationCategoriesPatch | null;
  retryKeys: readonly NotificationCategoryKey[];
  retryPreset: Exclude<NotificationSummaryPreset, "custom"> | null;
}

function hasActiveErrorNotice(notice: CategoryNotice | null): boolean {
  return notice?.isError === true && !hasSettingsServerSwitched(notice.serverGuard);
}

function mergeCategoryFailure(
  prev: CategoryNotice | null,
  serverGuard: ArchiveConnectionGuard,
  patch: NotificationCategoriesPatch,
  keys: readonly NotificationCategoryKey[],
  preset: Exclude<NotificationSummaryPreset, "custom"> | null,
): CategoryNotice {
  if (prev?.isError && !hasSettingsServerSwitched(prev.serverGuard) && prev.retryPatch !== null) {
    const mergedPatch: NotificationCategoriesPatch = { ...prev.retryPatch, ...patch };
    const mergedKeys = [...new Set<NotificationCategoryKey>([...prev.retryKeys, ...keys])];
    return {
      serverGuard,
      messageKey: "settings.notifications.saveFailedRevert",
      isError: true,
      retryPatch: mergedPatch,
      retryKeys: mergedKeys,
      retryPreset: null,
    };
  }
  return {
    serverGuard,
    messageKey: "settings.notifications.saveFailedRevert",
    isError: true,
    retryPatch: patch,
    retryKeys: keys,
    retryPreset: preset,
  };
}

function matchesConnectionGuard(
  guard: ArchiveConnectionGuard,
  hostInstanceId: string | null,
  connectionPeriod: number,
  accountScope: string | null,
): boolean {
  const hostMatches =
    guard.hostInstanceId !== null
      ? guard.hostInstanceId === hostInstanceId
      : guard.connectionPeriod === connectionPeriod;
  return hostMatches && guard.accountScope === accountScope && !hasSettingsServerSwitched(guard);
}

let nextCategoryReqId = 1;

function subscribePermission(refresh: () => void) {
  window.addEventListener("focus", refresh);
  document.addEventListener("visibilitychange", refresh);
  return () => {
    window.removeEventListener("focus", refresh);
    document.removeEventListener("visibilitychange", refresh);
  };
}

export function NotificationSettings() {
  const { settings, update, updateAsync } = useSettings();
  const snapshotLoaded = useOptionalSnapshotData(() => true, false);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const offline = useConnectionStore((s) => s.disconnected);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const { t } = useI18n();
  const permission = useSyncExternalStore(subscribePermission, platform.notificationPermission);
  const [requestingPermission, setRequestingPermission] = useState(false);
  const [pendingRequests, setPendingRequests] = useState<readonly PendingCategoryRequest[]>([]);
  const [categoryNotice, setCategoryNotice] = useState<CategoryNotice | null>(null);
  const latestReqIdRef = useRef(0);

  const serverConfirmed = snapshotLoaded && !offline;
  const supportsTurnCompleted = isCapabilityAvailable(
    capabilities,
    "notifications.turn_completed_category",
  );
  const visibleCategories = getVisibleCategories(supportsTurnCompleted);
  const categories = settings.notifications.categories;
  const summaryPreset = deriveSummaryPreset(categories, visibleCategories);
  const allChannelsOff =
    !settings.notifications.toasts &&
    !settings.notifications.browser &&
    !settings.notifications.sound;
  const allCategoriesOff = visibleCategories.every((c) => !readCategory(categories, c.id));

  const activePending = pendingRequests.filter((req) =>
    matchesConnectionGuard(req.serverGuard, hostInstanceId, connectionPeriod, accountScope),
  );
  const categoryBusy = !serverConfirmed || activePending.length > 0;
  const activeNotice =
    categoryNotice &&
    matchesConnectionGuard(
      categoryNotice.serverGuard,
      hostInstanceId,
      connectionPeriod,
      accountScope,
    )
      ? categoryNotice
      : null;

  const commitCategories = async (
    patch: NotificationCategoriesPatch,
    keys: readonly NotificationCategoryKey[],
    preset: Exclude<NotificationSummaryPreset, "custom"> | null,
  ) => {
    if (categoryBusy || keys.length === 0) return;
    if (!supportsTurnCompleted && keys.includes("turn_completed")) {
      setCategoryNotice(null);
      return;
    }
    const serverGuard = captureArchiveConnectionGuard();
    const reqId = nextCategoryReqId++;
    latestReqIdRef.current = reqId;
    setCategoryNotice(null);
    setPendingRequests((prev) => [...prev, { id: reqId, serverGuard, keys }]);
    try {
      const nextSettings = await updateAsync({ notifications: { categories: patch } });
      if (hasSettingsServerSwitched(serverGuard)) return;
      const nextCategories = nextSettings.notifications.categories;
      const updatesApplied = keys.every((key) => {
        const expected = patch[key];
        if (expected === undefined) return false;
        if (key === "turn_completed" && nextCategories.turn_completed === undefined) {
          return false;
        }
        return readCategory(nextCategories, key) === expected;
      });
      if (!updatesApplied) {
        setCategoryNotice((prev) =>
          hasActiveErrorNotice(prev) && prev?.retryPatch !== null
            ? prev
            : {
                serverGuard,
                messageKey: "settings.notifications.saveMismatch",
                isError: true,
                retryPatch: null,
                retryKeys: [],
                retryPreset: null,
              },
        );
        return;
      }
      if (reqId !== latestReqIdRef.current) return;
      if (preset !== null) {
        const actualPreset = deriveSummaryPreset(
          nextCategories,
          getVisibleCategories(supportsTurnCompleted),
        );
        if (actualPreset === preset) {
          const messageKey: MessageKey =
            preset === "all"
              ? "settings.notifications.summarySavedAll"
              : supportsTurnCompleted
                ? "settings.notifications.summarySavedNeedsYou5"
                : "settings.notifications.summarySavedNeedsYou4";
          setCategoryNotice((prev) =>
            hasActiveErrorNotice(prev)
              ? prev
              : {
                  serverGuard,
                  messageKey,
                  isError: false,
                  retryPatch: null,
                  retryKeys: [],
                  retryPreset: null,
                },
          );
        } else {
          setCategoryNotice((prev) =>
            hasActiveErrorNotice(prev)
              ? prev
              : {
                  serverGuard,
                  messageKey: "settings.notifications.summarySavedChanged",
                  presetLabelKey: presetLabelKey(actualPreset),
                  isError: false,
                  retryPatch: null,
                  retryKeys: [],
                  retryPreset: null,
                },
          );
        }
      } else {
        setCategoryNotice((prev) => (hasActiveErrorNotice(prev) ? prev : null));
      }
    } catch {
      if (hasSettingsServerSwitched(serverGuard)) return;
      setCategoryNotice((prev) => mergeCategoryFailure(prev, serverGuard, patch, keys, preset));
    } finally {
      setPendingRequests((prev) => prev.filter((req) => req.id !== reqId));
    }
  };

  const applySummaryPreset = (next: NotificationSummaryPreset) => {
    if (categoryBusy) return;
    if (next === "custom") {
      setCategoryNotice({
        serverGuard: captureArchiveConnectionGuard(),
        messageKey: "settings.notifications.summaryCustomHint",
        isError: false,
        retryPatch: null,
        retryKeys: [],
        retryPreset: null,
      });
      return;
    }
    const { patch, keys } = buildPresetPatch(categories, supportsTurnCompleted, next);
    if (keys.length === 0) {
      setCategoryNotice({
        serverGuard: captureArchiveConnectionGuard(),
        messageKey: "settings.notifications.summaryAlreadySame",
        isError: false,
        retryPatch: null,
        retryKeys: [],
        retryPreset: null,
      });
      return;
    }
    void commitCategories(patch, keys, next);
  };

  return (
    <>
      <SettingsSection
        title={t("settings.notifications.title")}
        description={t("settings.notifications.desc")}
      >
        <SettingRow
          label={t("settings.notifications.toasts")}
          help={t("settings.notifications.toastsHelp")}
        >
          <Switch
            aria-label={t("settings.notifications.toasts")}
            checked={settings.notifications.toasts}
            onCheckedChange={(toasts) => update({ notifications: { toasts } })}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.notifications.browser")}
          help={
            permission === "denied"
              ? t("settings.notifications.blocked")
              : t("settings.notifications.tabUnfocused")
          }
        >
          <div className="flex items-center gap-2">
            {permission !== "granted" && permission !== "unsupported" && (
              <Button
                size="sm"
                variant="outline"
                disabled={requestingPermission}
                onClick={async () => {
                  if (requestingPermission) return;
                  setRequestingPermission(true);
                  try {
                    const next = await platform.requestNotificationPermission();
                    if (next === "granted") {
                      update({ notifications: { browser: true } });
                    }
                  } finally {
                    setRequestingPermission(false);
                  }
                }}
              >
                <BellRing /> {t("settings.notifications.allow")}
              </Button>
            )}
            <Switch
              aria-label={t("settings.notifications.browser")}
              checked={settings.notifications.browser}
              disabled={permission === "unsupported"}
              onCheckedChange={(browser) => update({ notifications: { browser } })}
            />
          </div>
        </SettingRow>
        <SettingRow
          label={t("settings.notifications.sound")}
          help={t("settings.notifications.soundHelp")}
        >
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                chime.unlock();
                chime.play();
              }}
            >
              <Volume2 /> {t("settings.notifications.test")}
            </Button>
            <Switch
              aria-label={t("settings.notifications.sound")}
              checked={settings.notifications.sound}
              onCheckedChange={(sound) => update({ notifications: { sound } })}
            />
          </div>
        </SettingRow>
        <SettingRow
          label={t("settings.notifications.sendTest")}
          help={t("settings.notifications.sendTestHelp")}
        >
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              const title = t("settings.notifications.testTitle");
              const body = "Force push to agentflow/fix-checkout-flake";
              deliverNotificationChannel({
                focused: platform.isFocused(),
                toasts: settings.notifications.toasts,
                browser: settings.notifications.browser,
                allowSystemWhenFocused: true,
                sendSystem: () => platform.notify(title, { body }),
                sendInApp: () => {
                  toast(title, { description: body });
                },
              });
            }}
          >
            {t("settings.notifications.test")}
          </Button>
        </SettingRow>
      </SettingsSection>
      {snapshotLoaded ? (
        <>
          <SettingsSection
            title={t("settings.notifications.notifyAbout")}
            description={t("settings.notifications.notifyAboutHelp")}
          >
            {activeNotice?.isError && (
              <div
                role="status"
                aria-live="polite"
                data-testid="notifications-save-error"
                className="flex flex-wrap items-center justify-between gap-[var(--s2u)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s2_5u)] text-[length:var(--t-2xs)] text-failed"
              >
                <span>
                  {t(
                    activeNotice.messageKey,
                    activeNotice.presetLabelKey
                      ? { preset: t(activeNotice.presetLabelKey) }
                      : undefined,
                  )}
                </span>
                {activeNotice.retryPatch &&
                  (supportsTurnCompleted || !activeNotice.retryKeys.includes("turn_completed")) && (
                    <Button
                      size="sm"
                      variant="outline"
                      data-testid="notifications-retry-btn"
                      disabled={categoryBusy}
                      onClick={() => {
                        if (!activeNotice.retryPatch) return;
                        void commitCategories(
                          activeNotice.retryPatch,
                          activeNotice.retryKeys,
                          activeNotice.retryPreset,
                        );
                      }}
                    >
                      {t("settings.notifications.retry")}
                    </Button>
                  )}
              </div>
            )}
            {(allChannelsOff || allCategoriesOff) && (
              <SettingRow
                label={t("settings.notifications.alwaysPendingTitle")}
                help={
                  <span
                    role="status"
                    aria-live="polite"
                    data-testid="notifications-always-pending-note"
                    className="flex items-start gap-[var(--s1_5u)] text-[var(--warn)]"
                  >
                    <AlertTriangle aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
                    <span>{t("settings.notifications.alwaysPendingHelp")}</span>
                  </span>
                }
              />
            )}
            <SettingRow
              label={t("settings.notifications.summaryLabel")}
              help={t("settings.notifications.summaryHelp")}
            >
              <Segmented<NotificationSummaryPreset>
                testId="notifications-summary-segmented"
                value={summaryPreset}
                wrap
                options={[
                  {
                    value: "all",
                    label: t("settings.notifications.summaryAll"),
                    disabled: categoryBusy,
                  },
                  {
                    value: "needs_you",
                    label: t("settings.notifications.summaryNeedsYou"),
                    disabled: categoryBusy,
                  },
                  {
                    value: "custom",
                    label: t("settings.notifications.summaryCustom"),
                    disabled: categoryBusy,
                  },
                ]}
                onChange={applySummaryPreset}
              />
            </SettingRow>
            {visibleCategories.map((c) => (
              <SettingRow key={c.id} label={t(c.labelKey)} help={t(c.helpKey)}>
                <Switch
                  aria-label={t(c.labelKey)}
                  data-testid={`notifications-cat-${c.id}`}
                  checked={readCategory(categories, c.id)}
                  disabled={categoryBusy}
                  onCheckedChange={(on) =>
                    void commitCategories(categoryPatch(c.id, on), [c.id], null)
                  }
                />
              </SettingRow>
            ))}
            {activeNotice && !activeNotice.isError && (
              <p
                role="status"
                aria-live="polite"
                data-testid="notifications-summary-status"
                className="px-[var(--s4u)] py-[var(--s2_5u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                {t(
                  activeNotice.messageKey,
                  activeNotice.presetLabelKey
                    ? { preset: t(activeNotice.presetLabelKey) }
                    : undefined,
                )}
              </p>
            )}
          </SettingsSection>
          <SettingsSection
            testId="notifications-summary-ref"
            title={t("settings.notifications.summaryRefTitle")}
          >
            <SettingRow
              label={t("settings.notifications.summaryAll")}
              help={t(
                supportsTurnCompleted
                  ? "settings.notifications.summaryRefAll5"
                  : "settings.notifications.summaryRefAll4",
              )}
            />
            <SettingRow
              label={t("settings.notifications.summaryNeedsYou")}
              help={t(
                supportsTurnCompleted
                  ? "settings.notifications.summaryRefNeedsYou5"
                  : "settings.notifications.summaryRefNeedsYou4",
              )}
            />
            <SettingRow
              label={t("settings.notifications.summaryCustom")}
              help={t("settings.notifications.summaryRefCustom")}
            />
            <SettingRow
              label={t("settings.notifications.summaryRefAutomationTitle")}
              help={t("settings.notifications.summaryRefAutomationHelp")}
            />
          </SettingsSection>
        </>
      ) : (
        <SettingsSection title={t("settings.notifications.notifyAbout")}>
          <p role="status" className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {t(
              offline
                ? "settings.notifications.waitingConnection"
                : "settings.notifications.loading",
            )}
          </p>
        </SettingsSection>
      )}
    </>
  );
}
