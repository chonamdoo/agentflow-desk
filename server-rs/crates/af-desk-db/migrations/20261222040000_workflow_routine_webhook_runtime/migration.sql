CREATE TABLE workflow_model_handoff_claims (
  claim_id TEXT PRIMARY KEY CHECK (length(trim(claim_id)) > 0),
  workflow_run_id TEXT NOT NULL REFERENCES workflow_runs(workflow_run_id),
  step_index INTEGER NOT NULL CHECK (step_index >= 0),
  generation INTEGER NOT NULL CHECK (generation >= 1),
  handoff_id TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK (kind IN ('ai', 'review')),
  definition_sha256 TEXT NOT NULL CHECK (
    length(definition_sha256) = 64 AND
    definition_sha256 NOT GLOB '*[^0-9a-f]*'
  ),
  state_sha256_at_claim TEXT NOT NULL CHECK (
    length(state_sha256_at_claim) = 64 AND
    state_sha256_at_claim NOT GLOB '*[^0-9a-f]*'
  ),
  policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
  owner_approval_id TEXT CHECK (
    owner_approval_id IS NULL OR length(trim(owner_approval_id)) > 0
  ),
  lease_owner TEXT NOT NULL CHECK (length(trim(lease_owner)) > 0),
  lease_expires_at INTEGER NOT NULL CHECK (lease_expires_at > claimed_at),
  status TEXT NOT NULL CHECK (status IN ('claimed', 'succeeded', 'needs_you', 'failed')),
  verdict TEXT CHECK (verdict IS NULL OR verdict IN ('pass', 'changes_requested', 'blocked')),
  result_json TEXT CHECK (result_json IS NULL OR json_valid(result_json)),
  error_code TEXT CHECK (error_code IS NULL OR length(trim(error_code)) > 0),
  claimed_at INTEGER NOT NULL CHECK (claimed_at >= 0),
  completed_at INTEGER CHECK (completed_at IS NULL OR completed_at >= claimed_at),
  updated_at INTEGER NOT NULL CHECK (updated_at >= claimed_at),
  UNIQUE (workflow_run_id, step_index, generation),
  FOREIGN KEY (workflow_run_id, step_index, generation, handoff_id)
    REFERENCES workflow_handoffs(workflow_run_id, step_index, generation, handoff_id),
  CHECK (kind != 'review' OR (owner_approval_id IS NOT NULL AND length(trim(owner_approval_id)) > 0)),
  CHECK ((status = 'claimed') = (completed_at IS NULL)),
  CHECK (kind != 'review' OR status != 'succeeded' OR verdict = 'pass'),
  CHECK (kind != 'review' OR verdict IS NULL OR status IN ('succeeded', 'needs_you'))
);
--> statement-breakpoint
CREATE INDEX idx_workflow_model_handoff_claims_status_lease
ON workflow_model_handoff_claims(status, lease_expires_at, claimed_at);
--> statement-breakpoint
CREATE TABLE workflow_trigger_firings (
  workflow_id TEXT NOT NULL CHECK (length(trim(workflow_id)) > 0),
  workflow_version INTEGER NOT NULL CHECK (workflow_version >= 1),
  trigger_kind TEXT NOT NULL CHECK (trigger_kind IN ('manual', 'schedule', 'event', 'watch')),
  dedup_key TEXT NOT NULL CHECK (length(trim(dedup_key)) > 0),
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  origin_workflow_run_id TEXT CHECK (
    origin_workflow_run_id IS NULL OR length(trim(origin_workflow_run_id)) > 0
  ),
  claimed_workflow_run_id TEXT CHECK (
    claimed_workflow_run_id IS NULL OR length(trim(claimed_workflow_run_id)) > 0
  ),
  status TEXT NOT NULL CHECK (status IN ('claimed', 'dispatched', 'rejected_loop')),
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
  PRIMARY KEY (workflow_id, workflow_version, trigger_kind, dedup_key)
);
--> statement-breakpoint
CREATE INDEX idx_workflow_trigger_firings_bot_created
ON workflow_trigger_firings(bot_id, created_at DESC);
--> statement-breakpoint
CREATE TABLE routine_wake_cursors (
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  routine_id TEXT NOT NULL CHECK (length(trim(routine_id)) > 0),
  schedule_version INTEGER NOT NULL CHECK (schedule_version >= 1),
  evaluated_through_ms INTEGER NOT NULL CHECK (evaluated_through_ms >= 0),
  last_claimed_slot_ms INTEGER CHECK (
    last_claimed_slot_ms IS NULL OR last_claimed_slot_ms >= 0
  ),
  pending_slot_ms INTEGER CHECK (
    pending_slot_ms IS NULL OR pending_slot_ms >= 0
  ),
  claimed_run_id TEXT CHECK (
    claimed_run_id IS NULL OR length(trim(claimed_run_id)) > 0
  ),
  status TEXT NOT NULL CHECK (status IN ('idle', 'claimed', 'deferred_quiet', 'disabled')),
  updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
  PRIMARY KEY (bot_id, routine_id),
  CHECK (last_claimed_slot_ms IS NULL OR last_claimed_slot_ms <= evaluated_through_ms),
  CHECK (status != 'claimed' OR (last_claimed_slot_ms IS NOT NULL AND claimed_run_id IS NOT NULL)),
  CHECK (status != 'deferred_quiet' OR pending_slot_ms IS NOT NULL)
);
--> statement-breakpoint
CREATE TABLE webhook_bot_wake_jobs (
  delivery_key TEXT PRIMARY KEY CHECK (length(trim(delivery_key)) > 0),
  connector_id TEXT NOT NULL CHECK (length(trim(connector_id)) > 0),
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  payload_json TEXT NOT NULL CHECK (json_valid(payload_json)),
  taint_level INTEGER NOT NULL DEFAULT 1 CHECK (taint_level = 1),
  authority_ceiling INTEGER NOT NULL DEFAULT 1 CHECK (authority_ceiling >= 0 AND authority_ceiling <= 1),
  status TEXT NOT NULL CHECK (status IN ('pending', 'claimed', 'completed', 'failed')),
  lease_owner TEXT CHECK (lease_owner IS NULL OR length(trim(lease_owner)) > 0),
  error_code TEXT CHECK (error_code IS NULL OR length(trim(error_code)) > 0),
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  claimed_at INTEGER CHECK (claimed_at IS NULL OR claimed_at >= created_at),
  completed_at INTEGER CHECK (
    completed_at IS NULL OR (claimed_at IS NOT NULL AND completed_at >= claimed_at)
  ),
  CHECK ((status = 'pending') = (claimed_at IS NULL)),
  CHECK ((status IN ('completed', 'failed')) = (completed_at IS NOT NULL)),
  CHECK ((status = 'pending') = (lease_owner IS NULL))
);
--> statement-breakpoint
CREATE INDEX idx_webhook_bot_wake_jobs_status_created
ON webhook_bot_wake_jobs(status, created_at, delivery_key);
