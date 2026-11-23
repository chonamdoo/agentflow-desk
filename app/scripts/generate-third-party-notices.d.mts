export interface NpmLicenseEntry {
  name: string;
  versions: readonly string[];
  license?: string;
  homepage?: string;
  author?: string;
}

export interface CargoPackageEntry {
  name: string;
  version: string;
  license?: string | null;
  license_file?: string | null;
  source: string | null;
  repository?: string | null;
  homepage?: string | null;
  authors?: readonly string[];
}

export function buildThirdPartyNotices(input: {
  codeDenLicense: string;
  agentFlowLicense: string;
  npmLicensesJson: Record<string, readonly NpmLicenseEntry[]>;
  cargoMetadataJson: { packages?: readonly CargoPackageEntry[] };
}): string;

export function collectThirdPartyNotices(opts: { appRoot: string; agentFlowDir?: string }): string;
