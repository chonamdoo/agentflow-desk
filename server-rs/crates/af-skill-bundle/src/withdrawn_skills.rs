#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WithdrawnSkillNotice {
    pub id: &'static str,
    pub reason: &'static str,
    pub replacement: &'static str,
}

pub const WITHDRAWN_SKILLS: &[WithdrawnSkillNotice] = &[
    WithdrawnSkillNotice {
        id: "grilling",
        reason: "Withdrawn after evaluation showed no measurable improvement over no skill (2027-01-01 owner decision).",
        replacement: "Ask the agent directly to clarify open design decisions before drafting a PRD or implementation plan.",
    },
    WithdrawnSkillNotice {
        id: "plan-reviewer",
        reason: "Withdrawn because its referenced workflow step was removed and only a generic checklist remained.",
        replacement: "Review the plan directly against repository contracts and issue acceptance criteria.",
    },
];

pub fn withdrawn_skill_notice(skill_id: &str) -> Option<&'static WithdrawnSkillNotice> {
    WITHDRAWN_SKILLS.iter().find(|entry| entry.id == skill_id)
}

pub fn format_withdrawn_skill_error(subject: &str, skill_id: &str) -> Option<String> {
    let notice = withdrawn_skill_notice(skill_id)?;
    Some(format!(
        "{subject} '{skill_id}' is withdrawn: {} Replacement: {}",
        notice.reason, notice.replacement
    ))
}

pub fn format_withdrawn_skill_reason_detail(skill_id: &str) -> Option<String> {
    let notice = withdrawn_skill_notice(skill_id)?;
    Some(format!(
        "{} replacement: {}",
        notice.reason, notice.replacement
    ))
}
