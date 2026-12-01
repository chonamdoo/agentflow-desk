import { z } from "zod";

export const CHANNEL_PROVIDERS = [
  "telegram",
  "whatsapp",
  "slack",
  "discord",
  "matrix",
  "webhook",
] as const;

export type ChannelProvider = (typeof CHANNEL_PROVIDERS)[number];

export const CHANNEL_ALLOWED_SCOPES = [
  "board:read",
  "request:start",
  "action:approve",
  "run:abort",
] as const;

export type ChannelScope = (typeof CHANNEL_ALLOWED_SCOPES)[number];

export const CHANNEL_FORBIDDEN_SCOPES = [
  "host:shell",
  "vault:reveal",
  "project:config",
  "local_files:read",
  "local_files:write",
  "computer:use",
  "af:ledger_write",
  "admin:wildcard",
] as const;

export type ChannelGatewayStatus = 400 | 401 | 403 | 404 | 409 | 429;

export class ChannelGatewayError extends Error {
  constructor(
    readonly status: ChannelGatewayStatus,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "ChannelGatewayError";
  }
}

export const ChannelProviderSchema = z.enum(CHANNEL_PROVIDERS);
export const ChannelScopeSchema = z.enum(CHANNEL_ALLOWED_SCOPES);

export const SENDER_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._@-]{0,127}$/;
export const PROJECT_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;

export interface PairedChannelRecord {
  readonly id: string;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly provenance: `channel:${ChannelProvider}`;
  readonly scopes: readonly ChannelScope[];
  readonly allowedProjects?: readonly string[];
  readonly isOwner: boolean;
  readonly tokenHash: string;
  readonly createdAt: string;
  readonly expiresAt: string;
  readonly revokedAt: string | null;
}

export type PublicPairedChannelRecord = Omit<PairedChannelRecord, "tokenHash">;
