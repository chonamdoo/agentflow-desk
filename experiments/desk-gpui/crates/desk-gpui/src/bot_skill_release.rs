use desk_protocol::{InstallBotSkillReleaseRequest, InstallBotSkillReleaseResponse};

use crate::composer::ComposerBuffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotSkillReleaseField {
    Id,
    Version,
    Sha256,
}

#[derive(Default)]
pub struct BotSkillReleaseFormState {
    pub open: bool,
    pub busy: bool,
    pub focused: Option<BotSkillReleaseField>,
    pub id_input: ComposerBuffer,
    pub version_input: ComposerBuffer,
    pub sha_input: ComposerBuffer,
    pub feedback_bot_id: Option<String>,
    pub feedback: Option<(bool, String)>,
}

impl BotSkillReleaseFormState {
    pub fn active_buffer(&self) -> Option<&ComposerBuffer> {
        match self.focused? {
            BotSkillReleaseField::Id => Some(&self.id_input),
            BotSkillReleaseField::Version => Some(&self.version_input),
            BotSkillReleaseField::Sha256 => Some(&self.sha_input),
        }
    }

    pub fn active_buffer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.focused? {
            BotSkillReleaseField::Id => Some(&mut self.id_input),
            BotSkillReleaseField::Version => Some(&mut self.version_input),
            BotSkillReleaseField::Sha256 => Some(&mut self.sha_input),
        }
    }

    pub fn clear_focus(&mut self) {
        self.focused = None;
    }

    pub fn build_request(&self) -> Result<InstallBotSkillReleaseRequest, &'static str> {
        let req = InstallBotSkillReleaseRequest {
            id: self.id_input.text().trim().to_string(),
            version: self.version_input.text().trim().to_string(),
            expected_tree_sha256: self.sha_input.text().trim().to_ascii_lowercase(),
        };
        req.validate()?;
        Ok(req)
    }

    pub fn apply_result(
        &mut self,
        bot_id: &str,
        result: Result<InstallBotSkillReleaseResponse, String>,
    ) {
        self.busy = false;
        self.feedback_bot_id = Some(bot_id.to_string());
        match result {
            Ok(installed) => {
                self.id_input = ComposerBuffer::new();
                self.version_input = ComposerBuffer::new();
                self.sha_input = ComposerBuffer::new();
                let id = if installed.skill_id.trim().is_empty() {
                    "skill"
                } else {
                    installed.skill_id.as_str()
                };
                self.feedback = Some((
                    false,
                    format!("검증된 릴리스 설치 완료: {id} v{}", installed.version),
                ));
            }
            Err(err) => {
                self.feedback = Some((true, format!("릴리스 설치 실패: {err}")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_fail_closed_before_submit() {
        let mut form = BotSkillReleaseFormState::default();
        assert!(form.build_request().is_err());

        form.id_input.replace_text_in_range(None, "qa-summary");
        form.version_input.replace_text_in_range(None, "1.0.0");
        form.sha_input.replace_text_in_range(None, "bad");
        assert!(form.build_request().is_err());

        form.sha_input = ComposerBuffer::new();
        form.sha_input.replace_text_in_range(None, &"A".repeat(64));
        let req = form.build_request().expect("valid request");
        assert_eq!(req.id, "qa-summary");
        assert_eq!(req.expected_tree_sha256, "a".repeat(64));
    }
}
