export interface AfdeskFlags {
  readonly factory: boolean;
  readonly automations: boolean;
  readonly lessonsAutoInject: boolean;
  readonly remoteAccess: boolean;
  readonly tailscaleMobile: boolean;
  readonly headlessHost: boolean;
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

export const AFDESK_FACTORY_ENV = "AFDESK_FACTORY";
export const AFDESK_LESSONS_AUTO_INJECT_ENV = "AFDESK_LESSONS_AUTO_INJECT";
export const AFDESK_TAILSCALE_MOBILE_ENV = "AFDESK_TAILSCALE_MOBILE";
export const AFDESK_HEADLESS_HOST_ENV = "AFDESK_HEADLESS_HOST";
export const AFDESK_AUTOMATIONS_ENV = "AFDESK_AUTOMATIONS";

export const DEFAULT_AFDESK_FLAGS: Readonly<AfdeskFlags> = Object.freeze({
  factory: false,
  automations: false,
  lessonsAutoInject: false,
  remoteAccess: false,
  tailscaleMobile: false,
  headlessHost: false,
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
  const factory = parseEnvBooleanFlag(env[AFDESK_FACTORY_ENV]);
  const automations = parseEnvBooleanFlag(env[AFDESK_AUTOMATIONS_ENV]);
  const lessonsAutoInject = parseEnvBooleanFlag(env[AFDESK_LESSONS_AUTO_INJECT_ENV]);
  const tailscaleMobile = parseEnvBooleanFlag(env[AFDESK_TAILSCALE_MOBILE_ENV]);
  const headlessHost = parseEnvBooleanFlag(env[AFDESK_HEADLESS_HOST_ENV]);
  return {
    ...(factory === undefined ? {} : { factory }),
    ...(automations === undefined ? {} : { automations }),
    ...(lessonsAutoInject === undefined ? {} : { lessonsAutoInject }),
    ...(tailscaleMobile === undefined ? {} : { tailscaleMobile }),
    ...(headlessHost === undefined ? {} : { headlessHost }),
  };
}

export function resolveCliTailscaleMobile(
  argv: readonly string[],
  env: Readonly<Record<string, string | undefined>> = process.env,
): boolean | undefined {
  if (argv.includes("--tailscale-mobile")) return true;
  if (argv.includes("--no-tailscale-mobile")) return false;
  return readAfdeskEnvFlags(env).tailscaleMobile;
}

export function resolveCliHeadlessHost(
  argv: readonly string[],
  env: Readonly<Record<string, string | undefined>> = process.env,
): boolean | undefined {
  if (argv.includes("--headless-host")) return true;
  if (argv.includes("--no-headless-host")) return false;
  return readAfdeskEnvFlags(env).headlessHost;
}

export function resolveAfdeskFlags(
  overrides?: AfdeskFlagOverrides,
  env: Readonly<Record<string, string | undefined>> = process.env,
): Readonly<AfdeskFlags> {
  const envFlags = readAfdeskEnvFlags(env);
  if (
    !overrides &&
    envFlags.factory === undefined &&
    envFlags.automations === undefined &&
    envFlags.lessonsAutoInject === undefined &&
    envFlags.tailscaleMobile === undefined &&
    envFlags.headlessHost === undefined
  ) {
    return DEFAULT_AFDESK_FLAGS;
  }
  return Object.freeze({
    factory: overrides?.factory ?? envFlags.factory ?? DEFAULT_AFDESK_FLAGS.factory,
    automations: overrides?.automations ?? envFlags.automations ?? DEFAULT_AFDESK_FLAGS.automations,
    lessonsAutoInject:
      overrides?.lessonsAutoInject ??
      envFlags.lessonsAutoInject ??
      DEFAULT_AFDESK_FLAGS.lessonsAutoInject,
    remoteAccess: overrides?.remoteAccess ?? DEFAULT_AFDESK_FLAGS.remoteAccess,
    tailscaleMobile:
      overrides?.tailscaleMobile ??
      envFlags.tailscaleMobile ??
      DEFAULT_AFDESK_FLAGS.tailscaleMobile,
    headlessHost:
      overrides?.headlessHost ?? envFlags.headlessHost ?? DEFAULT_AFDESK_FLAGS.headlessHost,
    dockerBackend: overrides?.dockerBackend ?? DEFAULT_AFDESK_FLAGS.dockerBackend,
    selfUpdate: overrides?.selfUpdate ?? DEFAULT_AFDESK_FLAGS.selfUpdate,
  });
}

export interface LiveFactorySettingsReader {
  readonly factory: {
    readonly enabled: boolean;
    readonly lessonsAutoInject: boolean;
  };
}

export function createLiveAfdeskFlags(
  overrides: AfdeskFlagOverrides | undefined,
  readSettings: () => LiveFactorySettingsReader,
  env: Readonly<Record<string, string | undefined>> = process.env,
): Readonly<AfdeskFlags> {
  const envFlags = readAfdeskEnvFlags(env);
  const staticFlags = resolveAfdeskFlags(overrides, env);
  return Object.freeze({
    get factory(): boolean {
      return overrides?.factory ?? envFlags.factory ?? Boolean(readSettings().factory.enabled);
    },
    automations: staticFlags.automations,
    get lessonsAutoInject(): boolean {
      if (overrides?.lessonsAutoInject !== undefined) return overrides.lessonsAutoInject;
      if (envFlags.lessonsAutoInject !== undefined) return envFlags.lessonsAutoInject;
      const factory = readSettings().factory;
      return Boolean(factory.enabled && factory.lessonsAutoInject);
    },
    remoteAccess: staticFlags.remoteAccess,
    tailscaleMobile: staticFlags.tailscaleMobile,
    headlessHost: staticFlags.headlessHost,
    dockerBackend: staticFlags.dockerBackend,
    selfUpdate: staticFlags.selfUpdate,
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

export function isAfdeskBOff(
  env: Readonly<Record<string, string | undefined>> = process.env,
): boolean {
  return env.AFDESK_B_OFF?.trim() === "1";
}
