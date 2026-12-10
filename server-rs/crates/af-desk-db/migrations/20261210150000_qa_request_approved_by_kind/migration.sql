ALTER TABLE `qa_requests` ADD COLUMN `approved_by_kind` text CHECK(`approved_by_kind` IS NULL OR `approved_by_kind` IN ('desktop_owner', 'mobile_standard', 'ssh_attach'));
