"""The docflow error."""


class WorkflowError(ValueError):
    """A refused workflow operation, identified by a code from docflow.codes."""

    def __init__(self, code: str, message: str):
        super().__init__(f"[{code}] {message}")
        self.code = code
        self.message = message
