import type { HostDeploymentKind } from "@codeden/contracts";
import { useConnectionStore } from "@/stores/connection";

const TERMS_KEY_PREFIX = "nara.remote-login-terms.";
const acceptedThisPage = new Set<string>();

export function isLoginSessionSupported(
  loginSessionSupported: boolean | undefined,
  hostKind: HostDeploymentKind,
): boolean {
  return loginSessionSupported ?? hostKind !== "cloud_vm";
}

function termsKey(): { readonly key: string; readonly persistent: boolean } {
  const hostId = useConnectionStore.getState().hostInstanceId?.trim();
  const pageHost = typeof window !== "undefined" ? window.location.host : "local";
  return { key: `${TERMS_KEY_PREFIX}${hostId || pageHost}`, persistent: Boolean(hostId) };
}

export function needsRemoteLoginTerms(hostKind: HostDeploymentKind): boolean {
  if (hostKind !== "cloud_vm") return false;
  const { key, persistent } = termsKey();
  if (acceptedThisPage.has(key)) return false;
  if (!persistent) return true;
  try {
    return window.localStorage.getItem(key) !== "1";
  } catch {
    return true;
  }
}

export function acceptRemoteLoginTerms(): void {
  const { key, persistent } = termsKey();
  acceptedThisPage.add(key);
  if (!persistent) return;
  try {
    window.localStorage.setItem(key, "1");
  } catch {
    return;
  }
}
