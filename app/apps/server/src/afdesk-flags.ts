export interface AfdeskFlags {
  readonly factory: boolean;
  readonly automations: boolean;
  readonly lessonsAutoInject: boolean;
  readonly remoteAccess: boolean;
  readonly dockerBackend: boolean;
  readonly selfUpdate: boolean;
}

export type AfdeskFeature = keyof AfdeskFlags;

export type AfdeskFlagOverrides = Partial<AfdeskFlags>;

export interface FeatureDisabledBody {
  readonly error: "feature_disabled";
  readonly feature: AfdeskFeature;
}

export const DEFAULT_AFDESK_FLAGS: Readonly<AfdeskFlags> = Object.freeze({
  factory: false,
  automations: false,
  lessonsAutoInject: false,
  remoteAccess: false,
  dockerBackend: false,
  selfUpdate: false,
});

export function resolveAfdeskFlags(overrides?: AfdeskFlagOverrides): Readonly<AfdeskFlags> {
  if (!overrides) return DEFAULT_AFDESK_FLAGS;
  return Object.freeze({
    ...DEFAULT_AFDESK_FLAGS,
    ...overrides,
  });
}

export function isAfdeskFeatureEnabled(
  flags: Readonly<AfdeskFlags> | undefined,
  feature: AfdeskFeature,
): boolean {
  return (flags ?? DEFAULT_AFDESK_FLAGS)[feature];
}

export function disabledFeatureBody(feature: AfdeskFeature): FeatureDisabledBody {
  return { error: "feature_disabled", feature };
}
