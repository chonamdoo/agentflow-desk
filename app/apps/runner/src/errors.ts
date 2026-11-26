import type { ErrorKind } from "@codeden/contracts";

export class CommandError extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly kind?: ErrorKind,
    readonly retryAt?: string,
  ) {
    super(message);
    this.name = "CommandError";
  }
}
