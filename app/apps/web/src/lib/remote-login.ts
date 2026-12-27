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

function termsKey(): string {
  const host = useConnectionStore.getState().hostInstanceId?.trim() || window.location.host;
  return `${TERMS_KEY_PREFIX}${host}`;
}

export function needsRemoteLoginTerms(hostKind: HostDeploymentKind): boolean {
  if (hostKind !== "cloud_vm") return false;
  const key = termsKey();
  if (acceptedThisPage.has(key)) return false;
  try {
    return window.localStorage.getItem(key) !== "1";
  } catch {
    return true;
  }
}

export function acceptRemoteLoginTerms(): void {
  const key = termsKey();
  try {
    window.localStorage.setItem(key, "1");
  } catch {
    acceptedThisPage.add(key);
  }
}
