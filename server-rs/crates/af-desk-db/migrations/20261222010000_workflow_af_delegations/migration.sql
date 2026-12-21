CREATE UNIQUE INDEX workflow_handoffs_binding
ON workflow_handoffs(workflow_run_id, step_index, generation, handoff_id);
--> statement-breakpoint
CREATE TABLE workflow_af_delegations (
  workflow_run_id TEXT NOT NULL REFERENCES workflow_runs(workflow_run_id),
  step_index INTEGER NOT NULL CHECK(step_index >= 0),
  generation INTEGER NOT NULL CHECK(generation >= 1),
  definition_sha256 TEXT NOT NULL CHECK(
    length(definition_sha256) = 64 AND
    definition_sha256 NOT GLOB '*[^0-9a-f]*'
  ),
  handoff_id TEXT NOT NULL PRIMARY KEY,
  delegation_id TEXT NOT NULL UNIQUE REFERENCES af_delegations(delegation_id),
  created_at INTEGER NOT NULL CHECK(created_at >= 0),
  updated_at INTEGER NOT NULL CHECK(updated_at >= created_at),
  UNIQUE(workflow_run_id, step_index, generation),
  FOREIGN KEY(workflow_run_id, step_index, generation, handoff_id)
    REFERENCES workflow_handoffs(workflow_run_id, step_index, generation, handoff_id)
);
