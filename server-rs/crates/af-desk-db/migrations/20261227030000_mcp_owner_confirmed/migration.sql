ALTER TABLE mcp_marketplace_installs ADD COLUMN owner_confirmed INTEGER NOT NULL DEFAULT 0 CHECK (owner_confirmed IN (0, 1));
