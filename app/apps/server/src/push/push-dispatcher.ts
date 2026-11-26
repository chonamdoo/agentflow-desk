import type { DatabaseSync } from "node:sqlite";
import type { BotRealtimeEvent } from "@codeden/contracts";
import type { BotRealtimeBroadcaster } from "../realtime/bot-events";
import { ApnsSender } from "./apns-sender";
import { FcmSender } from "./fcm-sender";
import type { PushConfig } from "./push-config";
import { buildApprovalPush } from "./push-message";
import type { PushSender } from "./push-sender";
import type { PushPlatform, PushTokenStore } from "./push-store";

export interface PushDispatcherOptions {
  readonly db: DatabaseSync;
  readonly store: PushTokenStore;
  readonly senders: readonly PushSender[];
  /** Ids of paired mobile sessions that are still valid; tokens of revoked devices are skipped. */
  readonly liveDeviceIds: () => ReadonlySet<string>;
  readonly log?: (message: string) => void;
}

type ApprovalCreated = Extract<BotRealtimeEvent, { type: "bot.approval_created" }>;

/**
 * Sends one fixed-format push per new approval to every paired device that registered a token.
 * Sub-agent (ephemeral) bots are left out of the stream. A failing provider is logged without
 * the token or body and never affects the approval itself.
 */
export class PushDispatcher {
  constructor(private readonly opts: PushDispatcherOptions) {}

  enabledPlatforms(): Readonly<Record<PushPlatform, boolean>> {
    return {
      apns: this.opts.senders.some((sender) => sender.platform === "apns"),
      fcm: this.opts.senders.some((sender) => sender.platform === "fcm"),
    };
  }

  attach(broadcaster: BotRealtimeBroadcaster): () => void {
    return broadcaster.subscribe((event) => {
      if (event.type !== "bot.approval_created") return;
      void this.notifyApproval(event).catch((error: unknown) => {
        this.opts.log?.(`push dispatch failed: ${error instanceof Error ? error.name : "error"}`);
      });
    });
  }

  async notifyApproval(event: ApprovalCreated): Promise<number> {
    const bot = this.opts.db
      .prepare("SELECT display_name, kind FROM bots WHERE bot_id = ?")
      .get(event.payload.botId) as { display_name: string; kind: string } | undefined;
    if (!bot || bot.kind === "ephemeral") return 0;
    const live = this.opts.liveDeviceIds();
    const targets = this.opts.store.list().filter((entry) => live.has(entry.deviceId));
    if (targets.length === 0) return 0;
    const push = buildApprovalPush({
      botName: bot.display_name,
      actionClass: event.payload.actionClass,
      cardId: `apr:${event.payload.approvalId}`,
    });
    let sent = 0;
    for (const target of targets) {
      const sender = this.opts.senders.find((candidate) => candidate.platform === target.platform);
      if (!sender) continue;
      try {
        const outcome = await sender.send(target.token, push);
        if (outcome === "sent") sent += 1;
        else if (outcome === "invalid_token") this.opts.store.removeToken(target.token);
        else this.opts.log?.(`push ${target.platform} send failed`);
      } catch (error) {
        this.opts.log?.(
          `push ${target.platform} send error: ${error instanceof Error ? error.name : "error"}`,
        );
      }
    }
    return sent;
  }
}

/** Senders for the providers the environment configured; empty when push is not set up. */
export function createPushSenders(config: PushConfig): PushSender[] {
  return [
    ...(config.apns ? [new ApnsSender(config.apns)] : []),
    ...(config.fcm ? [new FcmSender(config.fcm)] : []),
  ];
}
