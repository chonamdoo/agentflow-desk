use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::BotsDb;
use crate::bot_approvals::{DeniedApproval, deny_bot_approval_on_tx};
use crate::bot_home_skills::{SkillTreeFile, compute_script_execution_binding_sha256};
use crate::bot_policy::GENERAL_APPROVAL_TTL_SEC;
use crate::write_bots::{
    ConsumeBotApprovalInput, CreateBotApprovalBoundInput, approve_bot_approval_only_on_tx,
    insert_bot_approval_on_tx,
};
use af_desk_db_core::DbError;

use af_desk_db_core::SKILL_SCRIPT_ACTION_PREFIX as ACTION_PREFIX;
pub use af_desk_db_core::is_skill_script_action;
const ACTION_CLASS: &str = "write_scoped";
const TOOL_NAME: &str = "skill_script";
const KEPT_UNTIL: &str = "content_or_policy_change";

pub(crate) struct SkillScripts<'a> {
    pub bot_id: &'a str,
    pub run_id: &'a str,
    pub skill_id: &'a str,
    pub tree_sha256: &'a str,
    pub policy_epoch: i64,
    pub files: &'a [&'a SkillTreeFile],
}

pub(crate) struct KeptApproval {
    pub approval_id: String,
    pub approved_at: i64,
}

impl SkillScripts<'_> {
    fn action_id(&self) -> String {
        format!("{ACTION_PREFIX}{}", self.skill_id)
    }

    fn payload_sha256(&self) -> String {
        let scripts: Vec<(String, String)> = self
            .files
            .iter()
            .map(|file| (file.rel_path.clone(), file.sha256.clone()))
            .collect();
        compute_script_execution_binding_sha256(
            self.bot_id,
            self.skill_id,
            self.tree_sha256,
            &scripts,
        )
    }

    pub(crate) fn kept_approval_on_tx(
        &self,
        tx: &Connection,
        approval_id: Option<&str>,
    ) -> Result<Option<KeptApproval>, DbError> {
        Ok(tx
            .query_row(
                "SELECT approval_id, approved_at FROM bot_approvals \
                 WHERE bot_id = ?1 AND action_id = ?2 AND action_class = ?3 \
                 AND payload_sha256 = ?4 AND policy_epoch = ?5 AND status = 'approved' \
                 AND approved_at IS NOT NULL AND approved_by IS NOT NULL AND consumed_at IS NULL \
                 AND (channel IS NULL OR lower(channel) != 'email') \
                 AND (?6 IS NULL OR approval_id = ?6) \
                 ORDER BY approved_at DESC LIMIT 1",
                params![
                    self.bot_id,
                    self.action_id(),
                    ACTION_CLASS,
                    self.payload_sha256(),
                    self.policy_epoch,
                    approval_id
                ],
                |r| {
                    Ok(KeptApproval {
                        approval_id: r.get(0)?,
                        approved_at: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn pending_approval_on_tx(
        &self,
        tx: &Connection,
        now: i64,
    ) -> Result<Option<Value>, DbError> {
        let Some(mut approval) = self.pending_request_on_tx(tx, now)? else {
            return Ok(None);
        };
        approval["skillScript"] = self.details_on_tx(tx)?;
        Ok(Some(approval))
    }

    pub(crate) fn request_approval_on_tx(
        &self,
        tx: &Connection,
        now: i64,
    ) -> Result<Value, DbError> {
        if self.denied_for_run_on_tx(tx)? {
            return Err(DbError::Forbidden {
                code: "script_approval_denied",
                message: format!(
                    "Scripts of skill {} were denied for run {}",
                    self.skill_id, self.run_id
                ),
            });
        }
        let details = self.details_on_tx(tx)?;
        let mut approval = match self.pending_request_on_tx(tx, now)? {
            Some(pending) => {
                self.join_request_on_tx(tx, &pending, now)?;
                pending
            }
            None => self.create_request_on_tx(tx, &details, now)?,
        };
        approval["skillScript"] = details;
        Ok(approval)
    }

    fn denied_for_run_on_tx(&self, tx: &Connection) -> Result<bool, DbError> {
        Ok(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_approvals a \
             JOIN bot_pending_actions p ON p.approval_id = a.approval_id \
             JOIN json_each(p.args_json, '$.askedByRuns') asked \
             WHERE a.bot_id = ?1 AND asked.value = ?2 AND a.action_id = ?3 \
             AND a.payload_sha256 = ?4 AND a.policy_epoch = ?5 AND a.status = 'denied')",
            params![
                self.bot_id,
                self.run_id,
                self.action_id(),
                self.payload_sha256(),
                self.policy_epoch
            ],
            |r| r.get(0),
        )?)
    }

    fn pending_request_on_tx(&self, tx: &Connection, now: i64) -> Result<Option<Value>, DbError> {
        let action_id = self.action_id();
        let payload_sha256 = self.payload_sha256();
        Ok(tx
            .query_row(
                "SELECT approval_id, run_id, expires_at FROM bot_approvals \
                 WHERE bot_id = ?1 AND action_id = ?2 AND action_class = ?3 \
                 AND payload_sha256 = ?4 AND policy_epoch = ?5 AND status = 'pending' \
                 AND expires_at > ?6 ORDER BY created_at DESC LIMIT 1",
                params![
                    self.bot_id,
                    action_id,
                    ACTION_CLASS,
                    payload_sha256,
                    self.policy_epoch,
                    now
                ],
                |r| {
                    Ok(json!({
                        "approvalId": r.get::<_, String>(0)?,
                        "botId": self.bot_id,
                        "runId": r.get::<_, String>(1)?,
                        "actionId": action_id,
                        "actionClass": ACTION_CLASS,
                        "reversible": false,
                        "tainted": true,
                        "payloadSha256": payload_sha256,
                        "policyEpoch": self.policy_epoch,
                        "status": "pending",
                        "expiresAt": r.get::<_, i64>(2)?
                    }))
                },
            )
            .optional()?)
    }

    fn join_request_on_tx(
        &self,
        tx: &Connection,
        pending: &Value,
        now: i64,
    ) -> Result<(), DbError> {
        tx.execute(
            "UPDATE bot_pending_actions \
             SET args_json = json_insert(args_json, '$.askedByRuns[#]', ?2), updated_at = ?3 \
             WHERE approval_id = ?1 AND NOT EXISTS(\
                 SELECT 1 FROM json_each(args_json, '$.askedByRuns') WHERE value = ?2)",
            params![pending["approvalId"].as_str(), self.run_id, now],
        )?;
        Ok(())
    }

    fn create_request_on_tx(
        &self,
        tx: &Connection,
        details: &Value,
        now: i64,
    ) -> Result<Value, DbError> {
        let approval = insert_bot_approval_on_tx(
            tx,
            &CreateBotApprovalBoundInput {
                bot_id: self.bot_id,
                run_id: self.run_id,
                action_id: &self.action_id(),
                action_class: ACTION_CLASS,
                reversible: false,
                tainted: true,
                payload_sha256: &self.payload_sha256(),
                ttl_sec: GENERAL_APPROVAL_TTL_SEC,
                channel: None,
            },
            now,
        )?;
        let approval_id = approval["approvalId"].as_str().unwrap_or_default();
        tx.execute(
            "INSERT INTO bot_pending_actions \
             (action_id, approval_id, bot_id, run_id, conversation_id, tool_name, action_class, \
              target_kind, target_value, args_json, payload_sha256, policy_epoch, status, \
              created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, 'run', ?7, ?8, ?9, ?10, 'waiting', ?11, ?11)",
            params![
                format!("pa_{approval_id}"),
                approval_id,
                self.bot_id,
                self.run_id,
                TOOL_NAME,
                ACTION_CLASS,
                details["skillName"].as_str().unwrap_or(self.skill_id),
                serde_json::to_string(&json!({
                    "skillScript": details,
                    "askedByRuns": [self.run_id]
                }))?,
                self.payload_sha256(),
                self.policy_epoch,
                now
            ],
        )?;
        Ok(approval)
    }

    fn details_on_tx(&self, tx: &Connection) -> Result<Value, DbError> {
        let name: Option<String> = tx
            .query_row(
                "SELECT name FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                params![self.bot_id, self.skill_id],
                |r| r.get(0),
            )
            .optional()?;
        let files: Vec<Value> = self
            .files
            .iter()
            .map(|file| {
                json!({ "relPath": file.rel_path, "sha256": file.sha256, "bytes": file.bytes })
            })
            .collect();
        Ok(json!({
            "skillId": self.skill_id,
            "skillName": name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| self.skill_id.to_string()),
            "treeSha256": self.tree_sha256,
            "files": files,
            "keptUntil": KEPT_UNTIL
        }))
    }
}

pub(crate) fn card_details(action_id: &str, args: Option<&Value>) -> Option<Value> {
    if !is_skill_script_action(action_id) {
        return None;
    }
    args?.get("skillScript").cloned()
}

pub(crate) fn decide_on_tx(
    tx: &Connection,
    input: &ConsumeBotApprovalInput<'_>,
    now: i64,
    reject_personal_action: crate::RejectPersonalActionFn,
) -> Result<Value, DbError> {
    struct Row {
        bot_id: String,
        run_id: String,
        action_id: String,
        payload_sha256: String,
        policy_epoch: i64,
        status: String,
        live_epoch: i64,
    }
    let aid = input.approval_id;
    let row = tx.query_row(
        "SELECT a.bot_id, a.run_id, a.action_id, a.payload_sha256, a.policy_epoch, a.status, \
                b.policy_epoch \
         FROM bot_approvals a JOIN bots b ON b.bot_id = a.bot_id WHERE a.approval_id = ?1",
        [aid],
        |r| {
            Ok(Row {
                bot_id: r.get(0)?,
                run_id: r.get(1)?,
                action_id: r.get(2)?,
                payload_sha256: r.get(3)?,
                policy_epoch: r.get(4)?,
                status: r.get(5)?,
                live_epoch: r.get(6)?,
            })
        },
    )?;
    let bound = input.run_id.is_none_or(|run| run == row.run_id)
        && input.step_id.is_none_or(|step| step == row.action_id)
        && input
            .expected_payload_sha256
            .is_none_or(|sha| sha == row.payload_sha256)
        && input
            .expected_policy_epoch
            .is_none_or(|epoch| epoch == row.policy_epoch)
        && row.policy_epoch == row.live_epoch;
    if !bound {
        return Err(DbError::Conflict {
            code: "approval_already_consumed_or_mismatched",
            message: format!("Approval {aid} does not match the request or the live bot policy"),
        });
    }
    if input.decision == "deny" {
        if row.status != "pending" {
            return Err(DbError::Conflict {
                code: "approval_already_consumed",
                message: format!("Approval {aid} cannot be denied (status={})", row.status),
            });
        }
        deny_bot_approval_on_tx(
            tx,
            &DeniedApproval {
                approval_id: aid,
                bot_id: &row.bot_id,
                run_id: &row.run_id,
                action_id: &row.action_id,
                actor: input.actor,
                reason: None,
            },
            now,
            reject_personal_action,
        )?;
    } else if row.status != "approved" {
        return approve_bot_approval_only_on_tx(tx, &row.bot_id, aid, input.actor, now, false);
    }
    Ok(json!({
        "ok": true,
        "approvalId": aid,
        "botId": row.bot_id,
        "runId": row.run_id,
        "actionId": row.action_id,
        "status": if input.decision == "deny" { "denied" } else { "approved" }
    }))
}

impl BotsDb<'_> {
    pub fn skill_script_approval_bot_id(
        &self,
        approval_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT bot_id, action_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                    [approval_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            Ok(row
                .filter(|(_, action_id)| is_skill_script_action(action_id))
                .map(|(bot_id, _)| bot_id))
        })
    }
}
