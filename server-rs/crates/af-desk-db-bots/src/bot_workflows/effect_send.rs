use super::*;

pub(super) fn validate(steps: &[Value], idx: usize) -> Result<(), DbError> {
    let step = &steps[idx];
    let obj = step.as_object().ok_or_else(|| bd("effect_send"))?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "kind"
                | "stepName"
                | "effectKind"
                | "connectionId"
                | "targetRef"
                | "targetStateKey"
                | "contentStateKey"
                | "approvalStateKey"
                | "outputKey"
        )
    }) || !matches!(jstr(step, "effectKind"), "mail.send" | "channel.send")
        || obj.contains_key("targetRef") == obj.contains_key("targetStateKey")
    {
        return Err(bd("effect_send fields"));
    }
    req_str(
        obj,
        if obj.contains_key("targetRef") {
            "targetRef"
        } else {
            "targetStateKey"
        },
        512,
    )?;
    let Some(ask) = steps[..idx]
        .iter()
        .rposition(|s| !matches!(jstr(s, "kind"), "check" | "extract"))
    else {
        return Err(bd("effect_send requires ask_owner"));
    };
    if steps[ask]["kind"] != "ask_owner"
        || steps[ask]["outputKey"] != step["approvalStateKey"]
        || steps[ask + 1..idx]
            .iter()
            .any(|s| s["outputKey"] == step["approvalStateKey"])
        || steps[..ask].iter().any(|s| {
            s["kind"] == "decide_rule"
                && ["thenNextIndex", "elseNextIndex"]
                    .iter()
                    .any(|k| s[k].as_u64().is_some_and(|n| n > ask as u64))
        })
        || ["contentStateKey", "targetStateKey"]
            .iter()
            .filter_map(|k| step[k].as_str())
            .any(|key| {
                matches!(key, "lastHandoffOutput" | "botRunId")
                    || steps[ask + 1..idx]
                        .iter()
                        .filter(|s| s["outputKey"] == key)
                        .count()
                        > 1
            })
        || step["contentStateKey"] == step["approvalStateKey"]
        || step["targetStateKey"] == step["approvalStateKey"]
    {
        return Err(bd("effect_send requires a bound ask_owner"));
    }
    Ok(())
}

pub fn paired_send(steps: &[Value], ask: usize) -> Option<usize> {
    if steps[ask]["kind"] != "ask_owner" {
        return None;
    }
    let idx = (ask + 1..steps.len())
        .find(|&i| !matches!(jstr(&steps[i], "kind"), "check" | "extract"))?;
    (steps[idx]["kind"] == "effect_send").then_some(idx)
}

pub fn send_binding(step: &Value, idx: usize, state: &Map<String, Value>) -> Option<Value> {
    let body = state.get(jstr(step, "contentStateKey"))?.as_str()?;
    let target = match step.get("targetStateKey") {
        Some(key) => state.get(key.as_str()?)?.as_str()?,
        None => step["targetRef"].as_str()?,
    };
    if body.trim().is_empty() || target.trim().is_empty() || target.len() > 512 {
        return None;
    }
    Some(
        json!({"stepIndex":idx,"effectKind":step["effectKind"],"connectionId":step["connectionId"],"contentStateKey":step["contentStateKey"],"contentSha256":sha256_lower_hex(body.as_bytes()),"targetRef":target}),
    )
}

pub fn matches_approval(
    binding: &Value,
    step: &Value,
    idx: usize,
    state: &Map<String, Value>,
) -> bool {
    send_binding(step, idx, state).as_ref() == Some(binding)
        && state
            .get(jstr(step, "approvalStateKey"))
            .is_some_and(|v| v["approved"] == true && v["send"] == *binding)
}

pub(super) fn reserve(
    c: &Connection,
    rs: &RunState,
    hid: &str,
    goal: &str,
    output: &Value,
    now: i64,
) -> Result<(), DbError> {
    let goal: Value = serde_json::from_str(goal)?;
    let bound = &goal["send"];
    if !bound.is_object() || output["send"] != *bound {
        return Ok(());
    }
    let payload: Option<String> = c
        .query_row(
            "SELECT payload_json FROM personal_action_approvals
         WHERE action_id=?1 AND approval_id=?2 AND effect_id=?3 AND canonical_payload_sha256=?4 AND permission_version=?5
         AND bot_id=?6 AND action_kind=?7 AND connection_id=?8 AND expires_at>?9 AND approved_at IS NOT NULL
         AND state='pending_approval' AND payload_json IS NOT NULL",
            params![
                jstr(output, "actionId"),
                jstr(output, "approvalId"),
                jstr(output, "effectId"),
                jstr(output, "canonicalPayloadSha256"),
                output["permissionVersion"].as_i64(),
                rs.bot_id,
                jstr(bound, "effectKind"),
                jstr(bound, "connectionId"),
                now
            ],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = payload else { return Ok(()) };
    let payload: Value = serde_json::from_str(&raw)?;
    let body = match jstr(bound, "effectKind") {
        "mail.send"
            if payload["to"] == json!([bound["targetRef"]]) && payload["cc"] == json!([]) =>
        {
            jstr(&payload, "body")
        }
        "channel.send" if payload["channelId"] == bound["targetRef"] => jstr(&payload, "text"),
        _ => return Ok(()),
    };
    if sha256_lower_hex(body.as_bytes()) != bound["contentSha256"] {
        return Ok(());
    }
    c.execute(
        "INSERT INTO workflow_send_approvals(run_id,step_index,handoff_id,action_id,approval_id,effect_id,binding_json)
        VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT DO NOTHING",
        params![rs.run_id, bound["stepIndex"].as_i64(), hid, jstr(output, "actionId"), jstr(output, "approvalId"), jstr(output, "effectId"), bound.to_string()],
    )?;
    Ok(())
}

pub(super) fn prepare(c: &Connection, rs: &RunState, step: &Value) -> Result<bool, DbError> {
    let raw: Option<String> = c
        .query_row(
            "SELECT binding_json FROM workflow_send_approvals
         WHERE run_id=?1 AND step_index=?2 AND state_seq IS NULL AND closed=0",
            params![rs.run_id, rs.cur as i64],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else { return Ok(false) };
    if !matches_approval(&serde_json::from_str(&raw)?, step, rs.cur, &rs.state) {
        return Ok(false);
    }
    let state_hash = sha256_lower_hex(serde_json::to_string(&rs.state)?.as_bytes());
    c.execute(
        "UPDATE workflow_send_approvals SET state_seq=?3,state_sha256=?4
         WHERE run_id=?1 AND step_index=?2",
        params![rs.run_id, rs.cur as i64, rs.seq + 1, state_hash],
    )?;
    Ok(true)
}

pub struct WorkflowSend {
    pub action_id: String,
    pub approval_id: String,
    pub effect_id: String,
    pub canonical_payload_sha256: String,
    pub permission_version: i64,
    pub lease_id: String,
}

impl BotsDb<'_> {
    pub fn take_workflow_send(
        &self,
        rid: &str,
        hid: &str,
    ) -> Result<Option<WorkflowSend>, DbError> {
        self.with_conn(|c| {
            with_write_tx(c, |tx| {
                let lease = format!("wf_send_{}", new_uuid());
                if tx.execute(
                    "UPDATE workflow_send_approvals SET lease_id=?3
                     WHERE run_id=?1 AND handoff_id=?2 AND state_seq IS NOT NULL AND lease_id IS NULL AND closed=0",
                    params![rid, hid, lease],
                )? != 1 {
                    return Ok(None);
                }
                check_estop(tx)?;
                check_run_policy_pins(tx, rid)?;
                Ok(tx
                    .query_row(
                        "SELECT p.action_id,p.approval_id,p.effect_id,p.canonical_payload_sha256,p.permission_version
                 FROM personal_action_approvals p JOIN workflow_send_approvals w USING(action_id,effect_id,approval_id)
                 WHERE w.lease_id=?1",
                        [&lease],
                        |r| {
                            Ok(WorkflowSend {
                                action_id: r.get(0)?,
                                approval_id: r.get(1)?,
                                effect_id: r.get(2)?,
                                canonical_payload_sha256: r.get(3)?,
                                permission_version: r.get(4)?,
                                lease_id: lease.clone(),
                            })
                        },
                    )
                    .optional()?)
            })
        })
    }

    pub fn finish_workflow_send(&self, rid: &str, lease: &str) -> Result<Value, DbError> {
        let files = self.file_step_scope();
        self.with_conn(|c| {
            with_write_tx(c, |tx| {
                let now = now_millis();
                let (run, mut rs) = RunState::load(tx, rid)?;
                if run["status"] != "NEEDS_YOU"
                    || tx.execute(
                        "UPDATE workflow_send_approvals SET closed=1
               WHERE run_id=?1 AND step_index=?2 AND state_seq=?3 AND lease_id=?4 AND closed=0 AND state_sha256=?5",
                        params![rid, rs.cur as i64, rs.seq, lease, jstr(&run, "stateSha256")],
                    )? != 1
                {
                    return Ok(());
                }
                let (effect, status): (String, String) = tx.query_row(
                    "SELECT w.effect_id,COALESCE(p.state,'unknown') FROM workflow_send_approvals w
                LEFT JOIN personal_action_approvals p ON p.effect_id=w.effect_id AND p.lease_id=w.lease_id WHERE w.lease_id=?1",
                    [lease],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let steps = load_pinned_workflow_steps_on_conn(tx, &run, &rs)?;
                let step = &steps[rs.cur];
                let input = compute_step_input_sha256(rs.cur, "effect_send", step, &rs.state);
                let ok = status == "succeeded";
                let mut receipt = json!({"effectId":effect,"status":status,"stepName":step["stepName"],"outputKey":step["outputKey"]});
                if !ok {
                    receipt["errorCode"] = json!(if status == "outcome_uncertain" { "outcome_uncertain" } else { "effect_send_failed" });
                }
                rs.rec(tx, rs.cur, "effect_send", if ok { "succeeded" } else { "failed" }, &input, &receipt, (0, now, now))?;
                if ok {
                    check_estop(tx)?;
                    check_run_policy_pins(tx, rid)?;
                    rs.state.insert(jstr(step, "outputKey").into(), receipt);
                    rs.save(tx, "RUNNING", rs.comp + 1, rs.cur + 1, now)?;
                    execute_steps(tx, files.as_ref(), rid, &steps, now, true)?;
                }
                Ok(())
            })
        })?;
        self.list_workflow_steps(rid)
    }
}
