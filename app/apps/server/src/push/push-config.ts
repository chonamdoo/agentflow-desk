/**
 * Push credentials are never stored in settings or in the repository: the server is told where
 * they live through environment variables and reads the files only when it sends. A provider
 * with any missing variable is simply off.
 */
export interface ApnsConfig {
  readonly keyPath: string;
  readonly keyId: string;
  readonly teamId: string;
  readonly topic: string;
  readonly sandbox: boolean;
}

export interface FcmConfig {
  readonly serviceAccountPath: string;
}

export interface PushConfig {
  readonly apns?: ApnsConfig;
  readonly fcm?: FcmConfig;
}

type Env = Readonly<Record<string, string | undefined>>;

export const PUSH_ENV = {
  apnsKeyPath: "AFDESK_APNS_KEY_PATH",
  apnsKeyId: "AFDESK_APNS_KEY_ID",
  apnsTeamId: "AFDESK_APNS_TEAM_ID",
  apnsTopic: "AFDESK_APNS_TOPIC",
  apnsEnv: "AFDESK_APNS_ENV",
  fcmServiceAccountPath: "AFDESK_FCM_SERVICE_ACCOUNT_PATH",
} as const;

function value(env: Env, key: string): string | undefined {
  const raw = env[key]?.trim();
  return raw ? raw : undefined;
}

export function readPushConfig(env: Env = process.env): PushConfig {
  const keyPath = value(env, PUSH_ENV.apnsKeyPath);
  const keyId = value(env, PUSH_ENV.apnsKeyId);
  const teamId = value(env, PUSH_ENV.apnsTeamId);
  const topic = value(env, PUSH_ENV.apnsTopic);
  const serviceAccountPath = value(env, PUSH_ENV.fcmServiceAccountPath);
  return {
    ...(keyPath && keyId && teamId && topic
      ? {
          apns: {
            keyPath,
            keyId,
            teamId,
            topic,
            sandbox: value(env, PUSH_ENV.apnsEnv)?.toLowerCase() === "sandbox",
          },
        }
      : {}),
    ...(serviceAccountPath ? { fcm: { serviceAccountPath } } : {}),
  };
}
