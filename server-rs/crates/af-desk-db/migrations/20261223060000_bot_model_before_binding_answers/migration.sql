INSERT INTO `desk_flags` (`key`, `value`, `updated_at`)
SELECT 'bot_provider_pref:' || b.`bot_id`, '{"harness":"codex","model":null,"accountId":null}', 1797984000000
FROM `bots` b
INNER JOIN `provider_bindings` pb ON pb.`binding_id` = b.`binding_id`
LEFT JOIN `desk_flags` own ON own.`key` = 'bot_provider_pref:' || b.`bot_id`
LEFT JOIN `desk_flags` older ON older.`key` = 'bot_pref:' || b.`bot_id`
WHERE pb.`harness` NOT IN ('anthropic-messages', 'openai-responses', 'google-generate-content')
  AND CASE
    WHEN COALESCE(own.`value`, older.`value`) IS NULL THEN 1
    WHEN NOT json_valid(COALESCE(own.`value`, older.`value`)) THEN 0
    WHEN json_type(COALESCE(own.`value`, older.`value`)) != 'object' THEN 0
    ELSE NOT EXISTS (
      SELECT 1 FROM json_each(COALESCE(own.`value`, older.`value`)) field
      WHERE field.`key` IN ('harness', 'model', 'accountId')
        AND field.`type` != 'null'
        AND NOT (field.`type` = 'text' AND trim(field.`value`, char(9, 10, 13, 32)) = '')
    )
  END
ON CONFLICT(`key`) DO UPDATE SET `value` = excluded.`value`, `updated_at` = excluded.`updated_at`;
