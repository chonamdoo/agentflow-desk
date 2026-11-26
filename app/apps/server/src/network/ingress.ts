import type { IngressKind, MobileScope } from "@codeden/contracts";

export type RequestIngress = IngressKind;

export interface AuthenticatedMobileSession {
  readonly id: string;
  readonly scope: MobileScope;
  readonly boundHost?: string;
  readonly boundOrigin?: string;
}

const socketIngress = new WeakMap<object, RequestIngress>();
const requestMobileSession = new WeakMap<object, AuthenticatedMobileSession>();

export function setSocketIngress(socket: object, ingress: RequestIngress): void {
  socketIngress.set(socket, ingress);
}

export function getSocketIngress(socket: object | undefined | null): RequestIngress {
  if (!socket) return "local";
  return socketIngress.get(socket) ?? "local";
}

export function setRequestMobileSession(
  request: object,
  session: AuthenticatedMobileSession,
): void {
  requestMobileSession.set(request, session);
}

export function getRequestMobileSession(
  request: object | undefined | null,
): AuthenticatedMobileSession | undefined {
  if (!request) return undefined;
  return requestMobileSession.get(request);
}
