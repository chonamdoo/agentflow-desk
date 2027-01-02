ALTER TABLE workflow_runs ADD COLUMN bot_policy_pins_json TEXT CHECK (bot_policy_pins_json IS NULL OR json_valid(bot_policy_pins_json));
