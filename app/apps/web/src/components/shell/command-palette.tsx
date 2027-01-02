import { isFactoryMode, type Session, type UiLanguage } from "@codeden/contracts";
import { useNavigate, useParams } from "@tanstack/react-router";
import {
  Activity,
  AlertCircle,
  ArrowRightLeft,
  Cpu,
  FolderPlus,
  GitFork,
  Keyboard,
  Languages,
  Layers,
  MessageSquare,
  MessageSquarePlus,
  MonitorPlay,
  Moon,
  PanelLeft,
  PanelRight,
  Rocket,
  ScanSearch,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
  Square,
  TextSearch,
  Workflow,
} from "lucide-react";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { Hotkey } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { useSettings } from "@/components/settings/settings-ui";
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { canMakeAutomation, useSessionActions } from "@/lib/session-actions";
import { isWorkSession } from "@/lib/session-filter";
import { formatCombo, type ShortcutId, shortcut } from "@/lib/shortcuts";
import { useToggleRightPanel } from "@/lib/side-chat";
import { useLayoutStore } from "@/stores/layout";
import { toggleSidebarRespectingMirror } from "@/stores/live-surface";
import { useThemeStore } from "@/stores/theme";
import { useUiStore } from "@/stores/ui";
import { useBotsStatus } from "./bots-status";
import { PaletteTranscripts, paletteFilter } from "./palette-transcripts";
import { usePaletteWindow, useRankedRows, windowGroupProps } from "./palette-window";
import { ProjectTile } from "./sidebar/project-group";

const SETTINGS = [
  "general",
  "providers",
  "autonomy",
  "voice",
  "images",
  "utility",
  "notifications",
  "shortcuts",
  "about",
] as const;

const GO_TO_CHUNK = 26;
const SESSION_CHUNK = 50;

type RowProps = {
  icon: ReactNode;
  label: string;
  hint?: string;
  badge?: string;
  keys?: ShortcutId;
  onSelect: () => void;
  value?: string;
  disabled?: boolean;
  testId?: string;
};

function Row({ icon, label, hint, badge, keys, onSelect, value, disabled, testId }: RowProps) {
  return (
    <CommandItem
      onSelect={onSelect}
      value={value ?? label}
      disabled={disabled}
      data-testid={testId}
      className="gap-2.5 rounded-[var(--r-md,9px)] py-2"
    >
      <span className="flex size-4 items-center justify-center text-muted-foreground [&_svg]:size-4">
        {icon}
      </span>
      <span className="min-w-0 truncate font-medium">{label}</span>
      {hint && <span className="min-w-0 truncate text-xs text-muted-foreground">{hint}</span>}
      {badge && (
        <span className="shrink-0 rounded-full border border-border bg-[var(--s2,var(--muted))] px-1.5 py-px font-mono text-3xs text-muted-foreground">
          {badge}
        </span>
      )}
      <span className="flex-1" />
      {keys && <Hotkey keys={formatCombo(shortcut(keys).combo)} />}
    </CommandItem>
  );
}

/**
 * Fork the session on screen (§9), when its provider can fork. Disabled, with the reason,
 * while a turn runs or before it has a conversation.
 */
function ForkCurrentSession({ session, close }: { session: Session; close: () => void }) {
  const actions = useSessionActions(session);
  const { t } = useI18n();
  if (!actions.canFork) return null;
  return (
    <Row
      icon={<GitFork />}
      label={t("palette.forkSession")}
      hint={actions.forkBlocked ?? session.title ?? session.purpose}
      value="fork this session new worktree branch"
      disabled={actions.forkBlocked !== null}
      onSelect={() => {
        actions.fork();
        close();
      }}
    />
  );
}

/**
 * Hand off the session on screen (§9): open the handoff dialog to continue it in a new session,
 * on any provider. Disabled, with the reason, while a turn runs or before it has done anything.
 */
function HandoffCurrentSession({ session, close }: { session: Session; close: () => void }) {
  const actions = useSessionActions(session);
  const { t } = useI18n();
  if (!actions.canHandoff) return null;
  return (
    <Row
      icon={<ArrowRightLeft />}
      label={t("palette.handoffSession")}
      hint={
        actions.handoffBlocked ??
        t(actions.handoffForkSupported ? "palette.handoffHint" : "palette.handoffInThreadHint")
      }
      value="hand off this session handoff continue another provider switch"
      disabled={actions.handoffBlocked !== null}
      onSelect={() => {
        close();
        actions.handoff();
      }}
    />
  );
}

/**
 * Review the session on screen with another agent (§9): open the review dialog for a read-only
 * second opinion on its changes. Disabled, with the reason, while a turn runs or before it has
 * done anything; not offered for a review itself.
 */
function ReviewCurrentSession({ session, close }: { session: Session; close: () => void }) {
  const actions = useSessionActions(session);
  const { t } = useI18n();
  if (!actions.canReview) return null;
  return (
    <Row
      icon={<ScanSearch />}
      label={t("palette.reviewSession")}
      hint={actions.reviewBlocked ?? t("palette.reviewHint")}
      value="review this session another agent second opinion code review read-only"
      disabled={actions.reviewBlocked !== null}
      onSelect={() => {
        close();
        actions.review();
      }}
    />
  );
}

function isFocusableReturnTarget(el: HTMLElement | null): el is HTMLElement {
  if (!el?.isConnected) return false;
  if (el === document.body || el === document.documentElement) return false;
  if ("disabled" in el && (el as HTMLButtonElement).disabled) return false;
  if (el.getAttribute("aria-disabled") === "true") return false;
  if (el.closest("[inert], [aria-hidden='true']")) return false;
  return true;
}

/** Ctrl K: jump to any session or project, find what was said in a transcript, or run an action. */
export function CommandPalette() {
  const open = useUiStore((s) => s.paletteOpen);
  const setOpen = useUiStore((s) => s.setPaletteOpen);
  const clearPaletteReturnFocus = useUiStore((s) => s.clearPaletteReturnFocus);
  const { t } = useI18n();
  const skipReturnFocusRef = useRef(false);
  const [search, setSearch] = useState("");
  // Each opening starts from an empty search.
  useEffect(() => {
    if (open) {
      skipReturnFocusRef.current = false;
    } else {
      setSearch("");
    }
  }, [open]);

  const closeForAction = () => {
    skipReturnFocusRef.current = true;
    setOpen(false);
  };
  const handleCloseAutoFocus = (event: Event) => {
    const skip = skipReturnFocusRef.current;
    skipReturnFocusRef.current = false;
    const target = useUiStore.getState().paletteReturnFocus;
    clearPaletteReturnFocus();
    if (skip) return;
    if (isFocusableReturnTarget(target)) {
      event.preventDefault();
      target.focus({ preventScroll: true });
    }
  };

  return (
    <CommandDialog
      open={open}
      onOpenChange={(nextOpen) => setOpen(nextOpen)}
      onCloseAutoFocus={handleCloseAutoFocus}
      title={t("palette.title")}
      className="border-[var(--line-2)] bg-popover shadow-[var(--lift-3)] sm:max-w-xl"
    >
      <CommandPaletteContent
        closeForAction={closeForAction}
        search={search}
        onSearchChange={setSearch}
      />
    </CommandDialog>
  );
}

function CommandPaletteContent({
  closeForAction,
  search,
  onSearchChange,
}: {
  closeForAction: () => void;
  search: string;
  onSearchChange: (search: string) => void;
}) {
  const { data } = useSnapshot();
  const botsStatus = useBotsStatus();
  const estopActive = botsStatus.data?.estop === true;
  const estopUnavailable = botsStatus.isError;
  const utilityModelAvailable = isCapabilityAvailable(data?.capabilities, "settings.utility_model");
  const visibleSettings = utilityModelAvailable
    ? SETTINGS
    : SETTINGS.filter((section) => section !== "utility");
  const navigate = useNavigate();
  const layout = useLayoutStore();
  const togglePanel = useToggleRightPanel();
  const toggleTheme = useThemeStore((s) => s.toggle);
  const { lang, t } = useI18n();
  const { update } = useSettings();
  // The session page that's open, if any: "Make an automation from this session…" and "Fork this
  // session" act on it.
  const { sessionId } = useParams({ strict: false }) as { sessionId?: string };
  const current = sessionId ? data?.sessions.find((s) => s.id === sessionId) : undefined;
  const automationSource = current && canMakeAutomation(current) ? current : undefined;

  const run = (fn: () => void) => () => {
    closeForAction();
    fn();
  };
  const switchLanguage = () => {
    const next: UiLanguage = lang === "en" ? "ko" : "en";
    update({ appearance: { language: next } });
  };
  const projectNames = useMemo(
    () => new Map(data?.projects.map((p) => [p.id, p.name])),
    [data?.projects],
  );
  const workSessions = useMemo(
    () =>
      (data?.sessions ?? []).filter(isWorkSession).map((session) => {
        const project = session.projectId ? projectNames.get(session.projectId) : undefined;
        const label = session.title ?? session.purpose;
        return {
          id: session.id,
          session,
          project,
          label,
          value: `${label} ${session.workKey} ${project ?? ""}${session.archivedAt ? " archived" : ""}`,
        };
      }),
    [data?.sessions, projectNames],
  );
  const oldestWaiting = data?.inbox
    .filter((item) => item.status === "open")
    .slice()
    .sort((a, b) => Date.parse(a.createdAt) - Date.parse(b.createdAt))[0];

  const goToRows: (RowProps & { id: string })[] = [
    {
      id: "inbox",
      icon: <ShieldCheck />,
      label: t("nav.inbox"),
      keys: "inbox",
      onSelect: run(() => navigate({ to: "/inbox" })),
    },
    {
      id: "bots",
      icon: <Cpu />,
      label: t("nav.bots"),
      hint: t("palette.botsHint"),
      value: "bots workspace needs you approvals estop",
      onSelect: run(() => navigate({ to: "/bots" })),
    },
    {
      id: "studios",
      icon: <Layers />,
      label: t("nav.studios"),
      value: "studios backup verify bot command recipes vault",
      onSelect: run(() => navigate({ to: "/studios" })),
    },
    {
      id: "health-studio",
      icon: <Activity />,
      label: t("nav.healthStudio"),
      value: "health studio bot skill oncall repro hill climb",
      onSelect: run(() => navigate({ to: "/health-studio" })),
    },
    {
      id: "channels",
      icon: <MessageSquare />,
      label: t("nav.channels"),
      hint: t("palette.channelsHint"),
      value: "channels telegram slack discord whatsapp webhooks pairings",
      onSelect: run(() => navigate({ to: "/channels" })),
    },
    {
      id: "search",
      icon: <TextSearch />,
      label: t("palette.searchTranscripts"),
      hint: t("palette.searchTranscriptsHint"),
      value: "search transcripts find messages commands",
      onSelect: run(() => navigate({ to: "/search" })),
    },
    ...(data?.projects ?? []).map((p) => ({
      id: `project:${p.id}`,
      icon: <ProjectTile project={p} />,
      label: p.name,
      hint: t("palette.projectHome"),
      onSelect: run(() => navigate({ to: "/projects/$projectId", params: { projectId: p.id } })),
    })),
    ...(data?.projects ?? [])
      .filter((p) => isFactoryMode(p.autonomyMode))
      .map((p) => ({
        id: `factory-view:${p.id}`,
        icon: <MonitorPlay />,
        label: t("palette.factoryView", { name: p.name }),
        hint: t("palette.factoryViewHint"),
        value: `factory view ${p.name} pipeline full screen`,
        onSelect: run(() =>
          navigate({ to: "/projects/$projectId/factory/view", params: { projectId: p.id } }),
        ),
      })),
  ];
  const list = useRef<HTMLElement>(null);
  const goTo = useRankedRows(goToRows, search, GO_TO_CHUNK, list);
  const sessions = useRankedRows(workSessions, search, SESSION_CHUNK, list);
  const { listRef, fillView, onKeyDown } = usePaletteWindow(list, { goTo, sessions });

  return (
    <Command filter={paletteFilter} onKeyDown={onKeyDown}>
      <CommandInput
        placeholder={t("palette.placeholder")}
        value={search}
        onValueChange={(next) => {
          onSearchChange(next);
          queueMicrotask(fillView);
        }}
      />
      <CommandList ref={listRef} onScroll={fillView} className="max-h-[min(440px,60dvh)]">
        <CommandEmpty>{t("palette.empty")}</CommandEmpty>
        {oldestWaiting && (
          <CommandGroup heading={t("palette.groupNeedsYou")}>
            <Row
              testId="palette-next-waiting"
              icon={<AlertCircle className="text-[var(--needs,var(--status-waiting))]" />}
              label={t("palette.nextWaiting")}
              hint={`${oldestWaiting.title} · ${ago(oldestWaiting.createdAt, lang)}`}
              value={`next item needing attention waiting inbox ${oldestWaiting.title}`}
              keys="inbox"
              onSelect={run(() => navigate({ to: "/inbox", search: { item: oldestWaiting.id } }))}
            />
          </CommandGroup>
        )}
        <CommandGroup heading={t("palette.groupGoTo")} {...windowGroupProps("goTo", goTo.rest)}>
          {goTo.mounted.map(({ id, ...row }) => (
            <Row key={id} {...row} />
          ))}
        </CommandGroup>
        <CommandGroup
          heading={t("palette.groupSessions")}
          {...windowGroupProps("sessions", sessions.rest)}
        >
          {sessions.mounted.map(({ id, session, project, label, value }) => (
            <Row
              key={id}
              value={value}
              icon={<StatusDot status={session.status} />}
              label={label}
              hint={project}
              badge={session.archivedAt ? t("palette.archived") : undefined}
              onSelect={run(() =>
                navigate({ to: "/sessions/$sessionId", params: { sessionId: id } }),
              )}
            />
          ))}
        </CommandGroup>
        <PaletteTranscripts search={search} close={closeForAction} />
        <CommandSeparator />
        <CommandGroup heading={t("palette.groupActions")}>
          {current && <ForkCurrentSession session={current} close={closeForAction} />}
          {current && <HandoffCurrentSession session={current} close={closeForAction} />}
          {current && <ReviewCurrentSession session={current} close={closeForAction} />}
          {automationSource?.projectId && (
            <Row
              icon={<Workflow />}
              label={t("palette.makeAutomation")}
              hint={automationSource.title ?? automationSource.purpose}
              onSelect={run(
                () =>
                  automationSource.projectId &&
                  navigate({
                    to: "/projects/$projectId/automations/new",
                    params: { projectId: automationSource.projectId },
                    search: { session: automationSource.id },
                  }),
              )}
            />
          )}
          <Row
            icon={<MessageSquarePlus />}
            label={t("palette.newSession")}
            onSelect={run(
              () =>
                data?.projects[0] &&
                navigate({
                  to: "/projects/$projectId/new",
                  params: { projectId: data.projects[0].id },
                }),
            )}
          />
          {estopActive || estopUnavailable ? (
            <Row
              testId="palette-global-estop"
              icon={<Square className="fill-current text-[var(--failed,var(--status-failed))]" />}
              label={t(estopActive ? "ambient.releaseEstop" : "stopAll.statusFailed")}
              hint={t(estopActive ? "stopAll.activeTitle" : "stopAll.retry")}
              value="global estop emergency stop release retry halt all bots"
              onSelect={run(() => useUiStore.getState().setStopAllOpen(true))}
            />
          ) : null}
          <Row
            icon={<FolderPlus />}
            label={t("palette.addProject")}
            onSelect={run(() => useUiStore.getState().setAddProjectOpen(true))}
          />
          <Row
            icon={<PanelLeft />}
            label={t("palette.toggleSidebar")}
            keys="sidebar"
            onSelect={run(() => toggleSidebarRespectingMirror(layout.toggleSidebar))}
          />
          <Row
            icon={<PanelRight />}
            label={t("palette.toggleRightPanel")}
            keys="rightPanel"
            onSelect={run(() => togglePanel())}
          />
          <Row
            icon={<Moon />}
            label={t("palette.toggleTheme")}
            keys="theme"
            onSelect={run(toggleTheme)}
          />
          <Row
            testId="palette-switch-language"
            icon={<Languages />}
            label={t("palette.switchLanguage")}
            value="switch language english korean 한국어 언어 locale i18n"
            onSelect={run(switchLanguage)}
          />
          <Row
            icon={<Keyboard />}
            label={t("palette.shortcuts")}
            keys="help"
            onSelect={run(() => useUiStore.getState().setShortcutsOpen(true))}
          />
          <Row
            icon={<SlidersHorizontal />}
            label={t("palette.agentConfig")}
            hint={t("palette.agentConfigHint")}
            onSelect={run(() => navigate({ to: "/agents" }))}
          />
          <Row
            icon={<Rocket />}
            label={t("palette.firstRunSetup")}
            onSelect={run(() => navigate({ to: "/setup" }))}
          />
        </CommandGroup>
        <CommandGroup heading={t("palette.groupSettings")}>
          {visibleSettings.map((section) => (
            <Row
              key={section}
              icon={<Settings />}
              label={t("palette.settingsPrefix", {
                section:
                  lang === "en"
                    ? `${section[0]?.toUpperCase()}${section.slice(1)}`
                    : t(`settings.nav.${section}`),
              })}
              onSelect={run(() => navigate({ to: "/settings/$section", params: { section } }))}
            />
          ))}
        </CommandGroup>
      </CommandList>
    </Command>
  );
}
