"""Tunables of the outbox. Numbers the worker and queue depend on live here."""

BATCH_SIZE = 10
MAX_SUBJECT_LENGTH = 200
MAX_RECIPIENTS = 50
RETRY_BASE_SECONDS = 30
RETRY_FACTOR = 2
MAX_ATTEMPTS = 5
