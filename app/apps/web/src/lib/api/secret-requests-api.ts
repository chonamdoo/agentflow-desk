import {
  AnswerSecretRequestResponse,
  type SecretRequestAnswer,
  SecretRequestListResponse,
  type SecretRequestRecord,
} from "@codeden/contracts";
import { ApiRequestError, type Fetcher } from "./http";

export interface SecretRequestsApi {
  list(sessionId: string, signal?: AbortSignal): Promise<SecretRequestRecord[]>;
  answer(
    sessionId: string,
    requestId: string,
    answer: SecretRequestAnswer,
  ): Promise<AnswerSecretRequestResponse>;
}

const enc = encodeURIComponent;

export function httpSecretRequestsApi(http: Fetcher): SecretRequestsApi {
  return {
    list: async (sessionId, signal) => {
      try {
        const { secretRequests } = await http.get(
          `/sessions/${enc(sessionId)}/secret-requests`,
          (value) => SecretRequestListResponse.parse(value),
          signal ? { signal } : undefined,
        );
        return secretRequests;
      } catch (error) {
        if (error instanceof ApiRequestError && error.status === 404) return [];
        throw error;
      }
    },
    answer: (sessionId, requestId, answer) =>
      http.post(
        `/sessions/${enc(sessionId)}/secret-requests/${enc(requestId)}/answer`,
        { answer },
        (value) => AnswerSecretRequestResponse.parse(value),
      ),
  };
}

export function mockSecretRequestsApi(): SecretRequestsApi {
  return {
    async list() {
      return [];
    },
    async answer() {
      throw new ApiRequestError(404, "not_found", "Secret request not found.");
    },
  };
}
