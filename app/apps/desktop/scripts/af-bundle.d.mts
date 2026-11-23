export interface VerifiedVendorAfBundle {
  platformKey: string;
  exePath: string;
  exeName: string;
  linkName: string;
  sha256: string;
}

export interface StagedBundledAf {
  binDir: string;
  afDest: string;
  afxDest: string;
  sha256: string;
}

export function vendorPlatformKey(platform: string, arch: string): string;

export function vendorBinNames(platform: string): { exeName: string; linkName: string };

export function resolveVendorAfDir(desktopRoot: string): string;

export function parseSha256Sums(content: string): Map<string, string>;

export function verifyVendorAfBundle(opts: {
  vendorDir: string;
  platform: string;
  arch: string;
}): VerifiedVendorAfBundle;

export function stageBundledAf(opts: {
  resourcesDir: string;
  vendorDir: string;
  platform: string;
  arch: string;
}): StagedBundledAf;
