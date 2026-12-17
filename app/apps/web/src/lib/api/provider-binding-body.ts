import { isDirectApiHarness } from "@codeden/contracts/bots";
import type { UpsertProviderBindingBody } from "./client";

export function providerBindingRequestBody(
  bindingId: string,
  body: UpsertProviderBindingBody,
): Record<string, unknown> {
  const common = {
    bindingId,
    harness: body.harness,
    model: body.model,
    authMode: body.authMode,
    ...(body.accountId !== undefined ? { accountId: body.accountId } : {}),
  };
  if (isDirectApiHarness(body.harness)) {
    return common;
  }
  return {
    ...common,
    vaultRef: body.vaultRef ?? null,
    endpoint: body.endpoint ?? null,
    ...(body.adapter !== undefined ? { adapter: body.adapter } : {}),
  };
}
