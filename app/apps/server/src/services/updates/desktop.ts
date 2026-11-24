import {
  CODEDEN_VERSION,
  type DesktopUpdateCommand,
  type DesktopUpdateState,
  isNewerVersion,
  type ReleaseNotes,
  type UpdateMode,
  type UpdateState,
  type UpdateStatus,
} from "@codeden/contracts";
import { DEFAULT_AFDESK_FLAGS } from "../../afdesk-flags";
import { conflict, errorMessage, featureDisabledError } from "../errors";
import { fetchReleaseNotes, type NotesSources } from "./registry";

/**
 * The desktop app's updater (§17), as the server sees it: the state mirrored from the main
 * process and a way to run commands there. The desktop server host implements it over IPC.
 */
export interface DesktopUpdater {
  state(): DesktopUpdateState;
  onChange(listener: (state: DesktopUpdateState) => void): () => void;
  /** Resolves when the main process finished the command; rejects with its error. */
  run(command: DesktopUpdateCommand): Promise<void>;
}

export interface DesktopUpdateServiceDeps {
  desktop: DesktopUpdater;
  /** `settings.updates.mode`. */
  mode: () => UpdateMode;
  /** `CODEDEN_UPDATE_CHECK=0`: never check (tests, air-gapped machines). */
  checksDisabled?: boolean;
  notes?: NotesSources;
  fetch?: typeof fetch;
  current?: string;
  now?: () => number;
  /** Background check interval (default 6 hours). */
  intervalMs?: number;
  enabled?: boolean;
  log?: (message: string) => void;
}

const SIX_HOURS = 6 * 3600_000;
const MAX_NOTES_CACHE = 32;
export const DESKTOP_RELEASES_URL = "https://github.com/chonamdoo/agentflow-desk/releases/latest";

/**
 * Update checks for the desktop app (§17). Same contract and policy as the npm self-update
 * (`UpdateService`): check on start and every 6 hours unless the mode is `off`, offer the
 * update in `notify` mode, download it in the background in `auto` mode (it installs when
 * the app quits). The work itself (GitHub Releases, download, installer) happens in the
 * desktop main process; this class drives it and maps its state onto `UpdateStatus`, so the
 * existing update banner and About page work unchanged.
 */
export class DesktopUpdateService {
  private timer: NodeJS.Timeout | undefined;
  private restartWhenDownloaded = false;
  /** The last command that failed was a download or install (an "update failed", not a check). */
  private installFailed = false;
  private readonly listeners = new Set<(status: UpdateStatus) => void>();
  private readonly notesCache = new Map<string, Promise<ReleaseNotes>>();
  private readonly stopDesktopEvents: () => void;

  constructor(private readonly deps: DesktopUpdateServiceDeps) {
    this.stopDesktopEvents = deps.desktop.onChange((state) => this.onDesktopState(state));
  }

  private get selfUpdateEnabled(): boolean {
    return this.deps.enabled ?? DEFAULT_AFDESK_FLAGS.selfUpdate;
  }

  private get current(): string {
    return this.deps.current ?? CODEDEN_VERSION;
  }

  get enabled(): boolean {
    return this.selfUpdateEnabled && this.deps.mode() !== "off" && !this.deps.checksDisabled;
  }

  start(): void {
    if (!this.selfUpdateEnabled) return;
    void this.checkAndMaybeDownload();
    this.timer = setInterval(
      () => void this.checkAndMaybeDownload(),
      this.deps.intervalMs ?? SIX_HOURS,
    );
    this.timer.unref();
  }

  stop(): void {
    clearInterval(this.timer);
    this.timer = undefined;
    this.stopDesktopEvents();
    this.notesCache.clear();
  }

  onChange(listener: (status: UpdateStatus) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  async status(opts: { refresh?: boolean } = {}): Promise<UpdateStatus> {
    if (this.enabled) {
      const { checkedAt, phase } = this.deps.desktop.state();
      const last = checkedAt ? Date.parse(checkedAt) : null;
      const stale = last === null || this.now() - last > SIX_HOURS;
      if ((opts.refresh || stale) && isQuiet(phase)) await this.check();
    }
    return this.snapshot();
  }

  snapshot(): UpdateStatus {
    const d = this.deps.desktop.state();
    const enabled = this.enabled;
    const selfUpdate = this.selfUpdateEnabled;
    const latest = selfUpdate ? d.latest : null;
    const latestIsNewer = latest !== null && isNewerVersion(latest, this.current);
    let state: UpdateState = "idle";
    let progress: string | null = null;
    if (selfUpdate) {
      if (d.phase === "downloading") {
        state = "installing";
        progress = d.percent === null ? "Downloading" : `Downloading ${Math.floor(d.percent)}%`;
      } else if (d.phase === "downloaded") state = "installed";
      else if (d.phase === "installing") state = "restarting";
      else if (d.phase === "error" && this.installFailed) state = "failed";
    }
    const checkError = selfUpdate && d.phase === "error" && !this.installFailed ? d.error : null;
    return {
      current: this.current,
      latest,
      updateAvailable: enabled && latestIsNewer && d.unsupported === null,
      enabled,
      mode: selfUpdate ? this.deps.mode() : "off",
      checkedAt: selfUpdate ? d.checkedAt : null,
      error: enabled ? (d.unsupported ?? checkError) : null,
      command: DESKTOP_RELEASES_URL,
      source: "desktop",
      state,
      target: state === "idle" ? null : latest,
      progress,
      installError: state === "failed" ? (d.error ?? "The update could not be downloaded") : null,
      canRestart: selfUpdate && d.unsupported === null,
      restartCommand: "Quit AgentFlow Desk from the tray and open it again",
      installed: [],
      rollbackTo: null,
      canRollback: false,
      warning: null,
    };
  }

  /**
   * Download the latest release and, unless `restart` is false, install it and restart the
   * app once downloaded. Returns at once; progress follows through `onChange`.
   */
  install(opts: { version?: string; restart?: boolean } = {}): UpdateStatus {
    if (!this.selfUpdateEnabled) {
      throw featureDisabledError("selfUpdate", "Self-update is disabled");
    }
    const d = this.deps.desktop.state();
    if (d.unsupported) throw conflict(d.unsupported, "updates_unsupported");
    if (opts.version && d.latest && opts.version !== d.latest) {
      throw conflict(
        `The desktop app installs the latest release (${d.latest}); download older versions from GitHub.`,
        "version_unavailable",
      );
    }
    if (d.phase === "downloading" || d.phase === "installing") return this.snapshot();
    const restart = opts.restart !== false;
    if (d.phase === "downloaded") {
      if (restart) this.runCommand("install");
      return this.snapshot();
    }
    this.restartWhenDownloaded = restart;
    this.runCommand("download");
    return this.snapshot();
  }

  /** Install the downloaded update and restart the app. */
  restartNow(): UpdateStatus {
    if (!this.selfUpdateEnabled) {
      throw featureDisabledError("selfUpdate", "Self-update is disabled");
    }
    if (this.deps.desktop.state().phase !== "downloaded") {
      throw conflict("No downloaded update is waiting for a restart", "nothing_to_restart");
    }
    this.runCommand("install");
    return this.snapshot();
  }

  rollback(): UpdateStatus {
    if (!this.selfUpdateEnabled) {
      throw featureDisabledError("selfUpdate", "Self-update is disabled");
    }
    throw conflict(
      "The desktop app can't roll back by itself; install an older release from GitHub.",
      "nothing_to_roll_back",
    );
  }

  notes(version: string): Promise<ReleaseNotes> {
    const existing = this.notesCache.get(version);
    if (existing) {
      this.notesCache.delete(version);
      this.notesCache.set(version, existing);
      return existing;
    }
    const cached = fetchReleaseNotes(version, this.deps.notes, this.deps.fetch);
    cached.catch(() => {
      if (this.notesCache.get(version) === cached) this.notesCache.delete(version);
    });
    this.notesCache.set(version, cached);
    while (this.notesCache.size > MAX_NOTES_CACHE) {
      const oldest = this.notesCache.keys().next().value;
      if (oldest === undefined) break;
      this.notesCache.delete(oldest);
    }
    return cached;
  }

  private async checkAndMaybeDownload(): Promise<void> {
    if (!this.enabled || !isQuiet(this.deps.desktop.state().phase)) return;
    await this.check();
    const d = this.deps.desktop.state();
    if (this.deps.mode() === "auto" && d.phase === "available" && d.unsupported === null) {
      this.deps.log?.(`updates: downloading ${d.latest} in the background (auto mode)`);
      this.restartWhenDownloaded = false;
      this.runCommand("download");
    }
  }

  private async check(): Promise<void> {
    try {
      await this.deps.desktop.run("check");
      this.installFailed = false;
    } catch (error) {
      this.deps.log?.(`updates: check failed: ${errorMessage(error)}`);
    }
    this.emit();
  }

  private runCommand(command: DesktopUpdateCommand): void {
    this.installFailed = false;
    void this.deps.desktop.run(command).catch((error: unknown) => {
      this.installFailed = true;
      this.restartWhenDownloaded = false;
      this.deps.log?.(`updates: ${command} failed: ${errorMessage(error)}`);
      this.emit();
    });
  }

  private onDesktopState(state: DesktopUpdateState): void {
    if (state.phase === "downloaded" && this.restartWhenDownloaded) {
      this.restartWhenDownloaded = false;
      this.runCommand("install");
    }
    this.emit();
  }

  private emit(): void {
    if (this.listeners.size === 0) return;
    const status = this.snapshot();
    for (const listener of this.listeners) listener(status);
  }

  private now(): number {
    return this.deps.now?.() ?? Date.now();
  }
}

/** No check, download or install is in flight. */
function isQuiet(phase: DesktopUpdateState["phase"]): boolean {
  return phase === "idle" || phase === "available" || phase === "error";
}
