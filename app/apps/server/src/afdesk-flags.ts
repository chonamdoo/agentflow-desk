export interface AfdeskFlags {
  readonly factory: boolean;
  readonly automations: boolean;
  readonly lessonsAutoInject: boolean;
  readonly remoteAccess: boolean;
  readonly tailscaleMobile: boolean;
  readonly dockerBackend: boolean;
  readonly selfUpdate: boolean;
}

export type AfdeskFeature = keyof AfdeskFlags;

export interface AfdeskRoleFlags {
  readonly orchestrator: boolean;
}

export interface AfdeskFlagOverrides extends Partial<AfdeskFlags> {
  readonly orchestratorLegacy?: boolean;
}

export interface FeatureDisabledBody {
  readonly error: "feature_disabled";
  readonly feature: AfdeskFeature;
}

export const AFDESK_TAILSCALE_MOBILE_ENV = "AFDESK_TAILSCALE_MOBILE";

export const DEFAULT_AFDESK_FLAGS: Readonly<AfdeskFlags> = Object.freeze({
  factory: false,
  automations: false,
  lessonsAutoInject: false,
  remoteAccess: false,
  tailscaleMobile: false,
  dockerBackend: false,
  selfUpdate: false,
});

export const DEFAULT_AFDESK_ROLE_FLAGS: Readonly<AfdeskRoleFlags> = Object.freeze({
  orchestrator: true,
});

function parseEnvBooleanFlag(raw: string | undefined): boolean | undefined {
  if (raw === undefined) return undefined;
  const normalized = raw.trim().toLowerCase();
  if (normalized === "1" || normalized === "true") return true;
  if (normalized === "0" || normalized === "false") return false;
  return undefined;
}

export function readAfdeskEnvFlags(
  env: Readonly<Record<string, string | undefined>> = process.env,
): AfdeskFlagOverrides {
  const tailscaleMobile = parseEnvBooleanFlag(env[AFDESK_TAILSCALE_MOBILE_ENV]);
  return tailscaleMobile === undefined ? {} : { tailscaleMobile };
}

export function resolveCliTailscaleMobile(
  argv: readonly string[],
  env: Readonly<Record<string, string | undefined>> = process.env,
): boolean | undefined {
  if (argv.includes("--tailscale-mobile")) return true;
  if (argv.includes("--no-tailscale-mobile")) return false;
  return readAfdeskEnvFlags(env).tailscaleMobile;
}

export function resolveAfdeskFlags(
  overrides?: AfdeskFlagOverrides,
  env: Readonly<Record<string, string | undefined>> = process.env,
): Readonly<AfdeskFlags> {
  const envFlags = readAfdeskEnvFlags(env);
  if (!overrides && envFlags.tailscaleMobile === undefined) return DEFAULT_AFDESK_FLAGS;
  return Object.freeze({
    factory: overrides?.factory ?? DEFAULT_AFDESK_FLAGS.factory,
    automations: overrides?.automations ?? DEFAULT_AFDESK_FLAGS.automations,
    lessonsAutoInject: overrides?.lessonsAutoInject ?? DEFAULT_AFDESK_FLAGS.lessonsAutoInject,
    remoteAccess: overrides?.remoteAccess ?? DEFAULT_AFDESK_FLAGS.remoteAccess,
    tailscaleMobile:
      overrides?.tailscaleMobile ??
      envFlags.tailscaleMobile ??
      DEFAULT_AFDESK_FLAGS.tailscaleMobile,
    dockerBackend: overrides?.dockerBackend ?? DEFAULT_AFDESK_FLAGS.dockerBackend,
    selfUpdate: overrides?.selfUpdate ?? DEFAULT_AFDESK_FLAGS.selfUpdate,
  });
}

export function resolveAfdeskRoleFlags(overrides?: AfdeskFlagOverrides): Readonly<AfdeskRoleFlags> {
  if (overrides?.orchestratorLegacy !== true) {
    return DEFAULT_AFDESK_ROLE_FLAGS;
  }
  return Object.freeze({
    orchestrator: false,
  });
}

export function isAfdeskFeatureEnabled(
  flags: Readonly<AfdeskFlags> | undefined,
  feature: AfdeskFeature,
): boolean {
  return (flags ?? DEFAULT_AFDESK_FLAGS)[feature];
}

export function isAfdeskOrchestratorEnabled(
  roleFlags: Readonly<AfdeskRoleFlags> | undefined,
): boolean {
  return (roleFlags ?? DEFAULT_AFDESK_ROLE_FLAGS).orchestrator;
}

export function disabledFeatureBody(feature: AfdeskFeature): FeatureDisabledBody {
  return { error: "feature_disabled", feature };
}
