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

export function resolveAfdeskFlags(overrides?: AfdeskFlagOverrides): Readonly<AfdeskFlags> {
  if (!overrides) return DEFAULT_AFDESK_FLAGS;
  return Object.freeze({
    factory: overrides.factory ?? DEFAULT_AFDESK_FLAGS.factory,
    automations: overrides.automations ?? DEFAULT_AFDESK_FLAGS.automations,
    lessonsAutoInject: overrides.lessonsAutoInject ?? DEFAULT_AFDESK_FLAGS.lessonsAutoInject,
    remoteAccess: overrides.remoteAccess ?? DEFAULT_AFDESK_FLAGS.remoteAccess,
    tailscaleMobile: overrides.tailscaleMobile ?? DEFAULT_AFDESK_FLAGS.tailscaleMobile,
    dockerBackend: overrides.dockerBackend ?? DEFAULT_AFDESK_FLAGS.dockerBackend,
    selfUpdate: overrides.selfUpdate ?? DEFAULT_AFDESK_FLAGS.selfUpdate,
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
