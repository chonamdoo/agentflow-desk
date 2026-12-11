UPDATE mcp_marketplace_installs
SET risk_tier = 'mutating_requires_approval', updated_at = CAST(unixepoch('subsec') * 1000 AS INTEGER)
WHERE risk_tier = 'read_only'
  AND NOT coalesce(
    catalog_id = 'postgres'
    AND transport = 'stdio'
    AND json_extract(spec_without_secrets_json, '$.type') = 'stdio'
    AND json_extract(spec_without_secrets_json, '$.command') = 'npx'
    AND json_array_length(spec_without_secrets_json, '$.args') = 3
    AND json_extract(spec_without_secrets_json, '$.args[0]') = '-y'
    AND json_extract(spec_without_secrets_json, '$.args[1]') = '@modelcontextprotocol/server-postgres@2025.1.14'
    AND (json_extract(spec_without_secrets_json, '$.args[2]') GLOB 'postgres://*'
         OR json_extract(spec_without_secrets_json, '$.args[2]') GLOB 'postgresql://*')
    AND json_remove(spec_without_secrets_json, '$.type', '$.command', '$.args') = '{}'
    AND json_remove(vault_refs_json, '$.DATABASE_URL') = '{}',
    0
  );
