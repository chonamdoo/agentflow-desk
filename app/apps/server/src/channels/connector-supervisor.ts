import type { ExternalConnectorKind } from "@codeden/contracts";
import type { ConnectorSecretVault } from "../security/connector-vault";
import type { ConnectorStore, PersistedConnectorRecord } from "./connector-store";
import type { MessengerHttpTransport } from "./connector-types";
import { DiscordChannelAdapter } from "./discord-adapter";
import { DiscordGatewayRunner } from "./discord-gateway-runner";
import type { ChannelInboundRouter } from "./inbound-router";
import type { ConnectorRuntimeGate } from "./runtime-gate";
import { SlackChannelAdapter } from "./slack-adapter";
import { SlackSocketRunner } from "./slack-socket-runner";
import { TelegramChannelAdapter } from "./telegram-adapter";
import { TelegramPollRunner } from "./telegram-poll-runner";

export interface ManagedRunnerHandle {
  readonly connectorId: string;
  readonly kind: ExternalConnectorKind;
  start(): void;
  stop(): void;
  isRunning(): boolean;
}

export interface ConnectorSupervisorOptions {
  readonly store: ConnectorStore;
  readonly vault: ConnectorSecretVault;
  readonly runtimeGate: ConnectorRuntimeGate;
  readonly inboundRouter: ChannelInboundRouter;
  readonly transport?: MessengerHttpTransport;
  readonly allowLoopbackForTests?: boolean;
  readonly pollIntervalMs?: number;
  readonly onRunnerCreated?: (connectorId: string, kind: ExternalConnectorKind) => void;
  readonly log?: (message: string) => void;
}

export interface PollerRunnerAdapter {
  start(): void;
  stop(): void;
  isRunning(): boolean;
}

export type ExternalPollerFactory = (
  record: PersistedConnectorRecord,
  secrets: Record<string, unknown>,
) => PollerRunnerAdapter | null;

export class ConnectorSupervisor {
  private readonly opts: ConnectorSupervisorOptions;
  private readonly runners = new Map<string, ManagedRunnerHandle>();
  private readonly pollerFactories = new Map<ExternalConnectorKind, ExternalPollerFactory>();
  private started = false;
  private gateWatchTimer: ReturnType<typeof setInterval> | null = null;
  private lastBlocked = false;

  constructor(opts: ConnectorSupervisorOptions) {
    this.opts = opts;
  }

  registerPollerFactory(kind: ExternalConnectorKind, factory: ExternalPollerFactory): void {
    this.pollerFactories.set(kind, factory);
  }

  listActiveRunnerIds(): string[] {
    return [...this.runners.entries()].filter(([, handle]) => handle.isRunning()).map(([id]) => id);
  }

  async reconcile(): Promise<void> {
    if (this.opts.runtimeGate.isBlocked()) {
      this.pauseAllRunners("gate_blocked");
      return;
    }

    const connectors = this.opts.store.listConnectors();
    const activeIds = new Set<string>();
    for (const record of connectors) {
      if (record.state === "disconnected" || record.state === "paused") {
        this.stopRunner(record.id);
        continue;
      }
      activeIds.add(record.id);
      if (this.runners.has(record.id)) {
        const existing = this.runners.get(record.id);
        if (existing && !existing.isRunning()) {
          existing.start();
        }
        continue;
      }
      await this.startRunnerForRecord(record);
    }

    for (const existingId of [...this.runners.keys()]) {
      if (!activeIds.has(existingId)) {
        this.stopRunner(existingId);
      }
    }
  }

  async start(): Promise<void> {
    this.started = true;
    await this.reconcile();
    if (!this.gateWatchTimer) {
      const intervalMs = this.opts.pollIntervalMs ?? 2_000;
      this.gateWatchTimer = setInterval(() => {
        if (!this.started) return;
        const blocked = this.opts.runtimeGate.isBlocked();
        if (blocked && !this.lastBlocked) {
          this.lastBlocked = true;
          this.pauseAllRunners("gate_engaged");
        } else if (!blocked && this.lastBlocked) {
          this.lastBlocked = false;
          void this.reconcile();
        }
      }, intervalMs);
      this.gateWatchTimer.unref?.();
    }
  }

  stop(): void {
    this.started = false;
    if (this.gateWatchTimer) {
      clearInterval(this.gateWatchTimer);
      this.gateWatchTimer = null;
    }
    for (const id of [...this.runners.keys()]) {
      this.stopRunner(id);
    }
  }

  pauseAllRunners(reason = "paused"): void {
    for (const [id, handle] of this.runners.entries()) {
      if (handle.isRunning()) {
        handle.stop();
        this.opts.store.updateState(id, "paused", { lastError: null });
        this.opts.log?.(`channels: paused runner ${id} (${reason})`);
      }
    }
  }

  stopRunner(connectorId: string): void {
    const handle = this.runners.get(connectorId);
    if (!handle) return;
    handle.stop();
    this.runners.delete(connectorId);
  }

  private async startRunnerForRecord(record: PersistedConnectorRecord): Promise<void> {
    if (!record.vaultRef) return;
    const secrets = await this.opts.vault.getJson<Record<string, unknown>>(record.vaultRef);
    if (!secrets) return;

    const handle = this.buildRunnerHandle(record, secrets);
    if (!handle) return;

    this.runners.set(record.id, handle);
    this.opts.onRunnerCreated?.(record.id, record.kind);
    if (!this.opts.runtimeGate.isBlocked()) {
      handle.start();
    }
  }

  private buildRunnerHandle(
    record: PersistedConnectorRecord,
    secrets: Record<string, unknown>,
  ): ManagedRunnerHandle | null {
    const apiBaseUrl =
      typeof record.configNonsecret.apiBaseUrl === "string"
        ? record.configNonsecret.apiBaseUrl
        : undefined;

    if (record.kind === "slack" && record.transportMode === "socket") {
      const botToken = typeof secrets.botToken === "string" ? secrets.botToken : "";
      const appToken = typeof secrets.appToken === "string" ? secrets.appToken : "";
      const signingSecret =
        typeof secrets.signingSecret === "string" ? secrets.signingSecret : undefined;
      if (!botToken || !appToken) return null;
      const adapter = new SlackChannelAdapter({
        botToken,
        appToken,
        signingSecret,
        mode: "socket",
        apiBaseUrl,
        transport: this.opts.transport,
      });
      const runner = new SlackSocketRunner({
        connectorId: record.id,
        adapter,
        allowLoopbackForTests: this.opts.allowLoopbackForTests,
        onMessage: async (msg) => {
          this.opts.store.recordInbound(record.id);
          await this.opts.inboundRouter.routeInboundMessage({
            connectorId: record.id,
            kind: "slack",
            message: msg,
            allowlist: record.allowlist,
          });
        },
        onStateChange: (state, err) => {
          this.opts.store.updateState(record.id, state, { lastError: err ?? null });
        },
      });
      return { connectorId: record.id, kind: "slack", ...bindRunner(runner) };
    }

    if (record.kind === "telegram" && record.transportMode === "polling") {
      const botToken = typeof secrets.botToken === "string" ? secrets.botToken : "";
      const webhookSecretToken =
        typeof secrets.webhookSecretToken === "string" ? secrets.webhookSecretToken : undefined;
      if (!botToken) return null;
      const initialOffset =
        typeof record.cursor.nextUpdateOffset === "number" ? record.cursor.nextUpdateOffset : 0;
      const adapter = new TelegramChannelAdapter({
        botToken,
        webhookSecretToken,
        mode: "polling",
        apiBaseUrl,
        initialUpdateOffset: initialOffset,
        transport: this.opts.transport,
      });
      const runner = new TelegramPollRunner({
        connectorId: record.id,
        adapter,
        onOffsetAdvanced: (nextOffset) => {
          this.opts.store.updateCursor(record.id, {
            ...record.cursor,
            nextUpdateOffset: nextOffset,
          });
        },
        onMessage: async (msg) => {
          this.opts.store.recordInbound(record.id);
          await this.opts.inboundRouter.routeInboundMessage({
            connectorId: record.id,
            kind: "telegram",
            message: msg,
            allowlist: record.allowlist,
          });
        },
        onStateChange: (state, err) => {
          this.opts.store.updateState(record.id, state, { lastError: err ?? null });
        },
      });
      return { connectorId: record.id, kind: "telegram", ...bindRunner(runner) };
    }

    if (record.kind === "discord" && record.transportMode === "socket") {
      const botToken = typeof secrets.botToken === "string" ? secrets.botToken : "";
      const publicKeyHex =
        typeof secrets.publicKeyHex === "string" ? secrets.publicKeyHex : undefined;
      if (!botToken) return null;
      const adapter = new DiscordChannelAdapter({
        botToken,
        publicKeyHex,
        mode: "socket",
        apiBaseUrl,
        transport: this.opts.transport,
      });
      const runner = new DiscordGatewayRunner({
        connectorId: record.id,
        adapter,
        allowLoopbackForTests: this.opts.allowLoopbackForTests,
        onMessage: async (msg) => {
          this.opts.store.recordInbound(record.id);
          await this.opts.inboundRouter.routeInboundMessage({
            connectorId: record.id,
            kind: "discord",
            message: msg,
            allowlist: record.allowlist,
          });
        },
        onStateChange: (state, err) => {
          this.opts.store.updateState(record.id, state, { lastError: err ?? null });
        },
      });
      return { connectorId: record.id, kind: "discord", ...bindRunner(runner) };
    }

    const customFactory = this.pollerFactories.get(record.kind);
    if (customFactory) {
      const runner = customFactory(record, secrets);
      if (runner) {
        return { connectorId: record.id, kind: record.kind, ...bindRunner(runner) };
      }
    }

    return null;
  }
}

function bindRunner(runner: {
  start(): void;
  stop(): void;
  isRunning(): boolean;
}): Pick<ManagedRunnerHandle, "start" | "stop" | "isRunning"> {
  return {
    start: () => runner.start(),
    stop: () => runner.stop(),
    isRunning: () => runner.isRunning(),
  };
}
