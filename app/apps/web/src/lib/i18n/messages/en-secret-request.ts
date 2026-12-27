export const enSecretRequest = {
  "secretRequest.aria": "Secret value request",
  "secretRequest.genericTitle": "AI asked for a secret value",
  "secretRequest.openSetup": "Open the setup page",
  "secretRequest.openTitle": "Open the setup page?",
  "secretRequest.openBody": "Opens {url} in your browser.",
  "secretRequest.open": "Open",
  "secretRequest.cancel": "Cancel",
  "secretRequest.optional": "(optional)",
  "secretRequest.show": "Show {label}",
  "secretRequest.expiry": "Expires after 24 hours · Stored encrypted",
  "secretRequest.save": "Save securely",
  "secretRequest.decline": "Decline",
  "secretRequest.status.saved": "Saved securely · Value hidden",
  "secretRequest.status.declined": "Declined",
  "secretRequest.status.cancelled": "Request ended",
  "secretRequest.status.timed_out": "Timed out",
  "secretRequest.lock.owner":
    "Only the owner can enter this secret value. Enter it on the owner's device.",
  "secretRequest.lock.readonly":
    "This device can only view. Enter the secret value on a device that is allowed to.",
  "secretRequest.lock.replayed":
    "This request is shown from past history. If you still need it, ask the AI to request it again.",
  "secretRequest.error.notFound": "This request no longer exists.",
  "secretRequest.error.alreadyAnswered": "This request was already answered.",
  "secretRequest.error.agentStopped":
    "The AI stopped, so the request ended. If you still need it, ask the AI to request it again.",
  "secretRequest.error.expired":
    "The request ran out of time. If you still need it, ask the AI to request it again.",
  "secretRequest.error.invalid": "Check the value, then enter it again. What you typed was erased.",
  "secretRequest.error.storeFailed": "Couldn't save. What you typed was erased, so enter it again.",
  "secretRequest.error.network":
    "Couldn't confirm the answer because the connection dropped. What you typed was erased.",
  "secretRequest.error.load": "Couldn't load the secret value requests",
  "secretRequest.error.loadHint": "An AI may be waiting for your answer.",
  "secretRequest.setting.label": "Allow entering secret values from phones",
  "secretRequest.setting.help":
    "When an AI asks for a secret value in a chat, a connected phone can enter it too. Read-only phones can't.",
} as const;
