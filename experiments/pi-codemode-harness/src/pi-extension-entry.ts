import { DeskRoClient } from "./desk-ro-client.ts";
import { loadReadOnlyDeskExtension, type PiExtensionApi } from "./readonly-extension.ts";

/** Default Pi `--extension` entry module binding `AFDESK_RO_URL` and `AFDESK_RO_TOKEN` to the hardened read-only Desk extension. */
export default async function registerReadOnlyDeskExtension(
  pi: PiExtensionApi,
  env: Readonly<Record<string, string | undefined>> = process.env,
): Promise<void> {
  const url = env.AFDESK_RO_URL?.trim();
  const token = env.AFDESK_RO_TOKEN?.trim();
  if (!url) {
    throw new Error("AFDESK_RO_URL must be set to load the hardened read-only Desk extension");
  }
  if (!token) {
    throw new Error("AFDESK_RO_TOKEN must be set to load the hardened read-only Desk extension");
  }
  const client = new DeskRoClient({ url, token });
  const register = await loadReadOnlyDeskExtension(client);
  register(pi);
}
