"""Review-only real Temporal delivery experiment; no ActionRef implementation.

The first successful subprocess return is followed by a synthetic retryable
exception. This emulates failure to report success, not packet-level ACK loss.
All command arguments and artifacts are test-owned, never real credentials.
"""
import argparse
import asyncio
from concurrent.futures import ThreadPoolExecutor
from datetime import timedelta
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

from temporalio import activity, workflow
from temporalio.client import Client
from temporalio.common import RetryPolicy
from temporalio.exceptions import ApplicationError
from temporalio.worker import Worker


@activity.defn
def invoke_af(config: dict) -> dict:
    info = activity.info()
    output = Path(config["output"])
    attempt = info.attempt
    ledger = Path(config["ledger"])

    def snapshot(label):
        data = ledger.read_bytes()
        (output / f"attempt-{attempt}-{label}.jsonl").write_bytes(data)
        return {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}

    before = snapshot("before")
    env = config["env"]
    started = time.monotonic()
    process = subprocess.run(config["command"], cwd=config["cwd"], env=env,
                             capture_output=True, text=True, timeout=60)
    after = snapshot("after")
    record = {"attempt": attempt, "activity_id": info.activity_id,
              "workflow_id": info.workflow_id, "workflow_run_id": info.workflow_run_id,
              "logical_command_id": config["logical_command_id"],
              "command": config["command"], "returncode": process.returncode,
              "stdout": process.stdout, "stderr": process.stderr,
              "before": before, "after": after,
              "elapsed_seconds": time.monotonic() - started}
    (output / f"attempt-{attempt}.json").write_text(json.dumps(record, indent=2))
    if process.returncode != 0:
        raise ApplicationError("af subprocess did not return success", non_retryable=True)
    if attempt == 1 and config.get("lose_first_response", True):
        if config.get("after_first_command"):
            intervening = subprocess.run(config["after_first_command"], cwd=config["cwd"],
                                         env=env, capture_output=True, text=True, timeout=60)
            (output / "intervening-command.json").write_text(json.dumps({
                "command": config["after_first_command"], "returncode": intervening.returncode,
                "stdout": intervening.stdout, "stderr": intervening.stderr}, indent=2))
            if intervening.returncode != 0:
                raise ApplicationError("intervening command failed", non_retryable=True)
        raise ApplicationError("synthetic loss of successful af completion response",
                               type="SimulatedCompletionResponseLost")
    return record


@workflow.defn(sandboxed=False)
class SingleCommand:
    @workflow.run
    async def run(self, config: dict) -> dict:
        return await workflow.execute_activity(
            invoke_af, config, start_to_close_timeout=timedelta(seconds=90),
            retry_policy=RetryPolicy(initial_interval=timedelta(seconds=1),
                                     maximum_interval=timedelta(seconds=1), maximum_attempts=2))


async def run(config):
    output = Path(config["output"])
    output.mkdir(parents=True, exist_ok=False)
    (output / "configuration.json").write_text(json.dumps(config, indent=2))
    client = await Client.connect(config.get("address", "127.0.0.1:17233"))
    queue = "issue74-review-" + config["logical_command_id"]
    with ThreadPoolExecutor(max_workers=2) as executor:
        async with Worker(client, task_queue=queue, workflows=[SingleCommand],
                          activities=[invoke_af], activity_executor=executor):
            handle = await client.start_workflow(SingleCommand.run, config,
                                                 id=config["logical_command_id"], task_queue=queue)
            try:
                result = await handle.result()
                (output / "result.json").write_text(json.dumps(result, indent=2))
            finally:
                history = await handle.fetch_history()
                (output / "history.json").write_text(history.to_json())


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("config", type=Path)
    args = parser.parse_args()
    asyncio.run(run(json.loads(args.config.read_text())))
