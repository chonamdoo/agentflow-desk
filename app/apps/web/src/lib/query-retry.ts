import { FactoryNotConnectedError } from "./api/factory-api";
import { ApiRequestError } from "./api/http";

export function shouldRetryQuery(count: number, error: Error): boolean {
  if (error instanceof FactoryNotConnectedError) return false;
  if (error instanceof ApiRequestError && error.status >= 400 && error.status < 500) return false;
  return count < 2;
}
