use std::collections::HashMap;

use desk_protocol::{
    DeskError,
    parity::{MaterialRef, ProjectMaterialItemView},
};

use crate::project_home_starters::ScopedDraftOwnerKey;

pub const CHECKING_NOTICE: &str = "자료를 확인하는 중입니다…";
pub const CHECK_PENDING_SEND_NOTICE: &str =
    "연결된 자료를 확인하는 중이라 아직 보내지 않았어요. 잠시 뒤 다시 보내 주세요.";
const OFFLINE_NOTICE: &str =
    "오프라인 상태라 연결된 자료를 확인할 수 없습니다. 연결 후 다시 시도해 주세요.";
const REQUEST_FAILED_NOTICE: &str =
    "연결된 자료를 확인하지 못했습니다. 초안과 첨부는 그대로 유지되니 잠시 후 다시 시도해 주세요.";

pub fn disconnected() -> String {
    OFFLINE_NOTICE.to_string()
}

pub fn refusal_notice(err: &DeskError) -> Option<&'static str> {
    let code = err.api_error_code().unwrap_or_default();
    Some(match (code.as_str(), err) {
        ("project_forbidden", _) => {
            "현재 권한으로는 이 프로젝트의 자료에 접근할 수 없습니다. 초안과 첨부는 그대로 유지됩니다."
        }
        ("readonly_forbidden", _) => {
            "읽기 전용 권한에서는 자료를 전송에 연결할 수 없습니다. 초안과 첨부는 그대로 유지됩니다."
        }
        ("material_version_mismatch", _) => {
            "자료가 방금 바뀌어 연결된 버전과 다릅니다. 자료를 다시 불러온 뒤 전송해 주세요."
        }
        ("material_recipient_mismatch", _) => {
            "연결된 자료의 프로젝트가 현재 보내려는 대상과 다릅니다. 대상을 맞추거나 자료 연결을 해제해 주세요."
        }
        ("material_request_mismatch", _) => {
            "연결된 자료 유형과 요청 작업이 맞지 않습니다. 요청 내용을 수정하거나 자료 연결을 해제해 주세요."
        }
        ("route_unsupported", _) => {
            "이 전송 경로에서는 연결된 자료 검증을 지원하지 않습니다. 초안과 첨부는 그대로 유지됩니다."
        }
        ("material_permission_denied", _) | (_, DeskError::HttpStatus { status: 403, .. }) => {
            "이 자료는 보안·권한 정책으로 열거나 전송에 연결할 수 없습니다. 초안과 첨부는 그대로 유지됩니다."
        }
        ("material_unavailable", _) | (_, DeskError::HttpStatus { status: 410, .. }) => {
            "연결된 자료가 삭제되었거나 이동되어 찾을 수 없습니다. 자료 연결을 해제한 뒤 다시 보내 주세요."
        }
        ("capability_unavailable", _)
        | (
            _,
            DeskError::HttpStatus {
                status: 404 | 405 | 501,
                ..
            },
        ) => {
            "현재 서버에서는 연결된 자료 검증 기능을 사용할 수 없습니다. 자료 연결을 해제한 뒤 보내 주세요."
        }
        (_, DeskError::Transport(_)) => OFFLINE_NOTICE,
        _ => return None,
    })
}

pub fn check_notice(err: &DeskError) -> String {
    refusal_notice(err)
        .unwrap_or(REQUEST_FAILED_NOTICE)
        .to_string()
}

pub fn wire_ref(item: &ProjectMaterialItemView) -> MaterialRef {
    MaterialRef {
        id: item.material_id.clone(),
        project_id: item.project_id.clone(),
        sha256: item.sha256.clone(),
        kind: item.kind.clone(),
    }
}

pub fn label(item: &ProjectMaterialItemView) -> String {
    let title = item.title.trim();
    let path = item.rel_path.trim();
    if title.is_empty() || title == path {
        path.to_string()
    } else {
        format!("{title} ({path})")
    }
}

pub fn draft_prompt(item: &ProjectMaterialItemView) -> String {
    let title = item.title.trim();
    let path = item.rel_path.trim();
    if title.is_empty() || title == path {
        format!("\"{path}\" 자료를 바탕으로 다음 작업을 정리해 주세요.")
    } else {
        format!("\"{title}\" ({path}) 자료를 바탕으로 다음 작업을 정리해 주세요.")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialCheck {
    pub project_id: String,
    pub material_id: String,
    pub serial: u64,
}

#[derive(Debug, Default)]
pub struct MaterialLinks {
    linked: HashMap<ScopedDraftOwnerKey, ProjectMaterialItemView>,
    sent: HashMap<ScopedDraftOwnerKey, ProjectMaterialItemView>,
    pending: HashMap<ScopedDraftOwnerKey, u64>,
    errors: HashMap<ScopedDraftOwnerKey, String>,
    serial: u64,
}

impl MaterialLinks {
    pub fn begin_check(
        &mut self,
        owner: ScopedDraftOwnerKey,
        project_id: String,
        material_id: String,
    ) -> Option<MaterialCheck> {
        if self.pending.contains_key(&owner) {
            return None;
        }
        self.serial += 1;
        self.errors.remove(&owner);
        self.pending.insert(owner, self.serial);
        Some(MaterialCheck {
            project_id,
            material_id,
            serial: self.serial,
        })
    }

    pub fn settle_check(
        &mut self,
        serial: u64,
        result: Result<ProjectMaterialItemView, String>,
    ) -> Option<ScopedDraftOwnerKey> {
        let owner = self
            .pending
            .iter()
            .find_map(|(owner, id)| (*id == serial).then(|| owner.clone()))?;
        self.pending.remove(&owner);
        match result {
            Ok(item) => {
                self.linked.insert(owner.clone(), item);
                Some(owner)
            }
            Err(message) => {
                self.errors.insert(owner, message);
                None
            }
        }
    }

    pub fn release(&mut self) {
        self.pending.clear();
    }

    pub fn remove(&mut self, owner: &ScopedDraftOwnerKey) {
        self.linked.remove(owner);
        self.sent.remove(owner);
        self.errors.remove(owner);
        self.pending.remove(owner);
    }

    pub fn take_for_send(
        &mut self,
        owner: &ScopedDraftOwnerKey,
    ) -> Option<ProjectMaterialItemView> {
        self.errors.remove(owner);
        let item = self.linked.remove(owner);
        match &item {
            Some(item) => {
                self.sent.insert(owner.clone(), item.clone());
            }
            None => {
                self.sent.remove(owner);
            }
        }
        item
    }

    pub fn take_for_retry(
        &mut self,
        owner: &ScopedDraftOwnerKey,
    ) -> Option<ProjectMaterialItemView> {
        if !self.linked.contains_key(owner)
            && let Some(item) = self.sent.get(owner)
        {
            self.linked.insert(owner.clone(), item.clone());
        }
        self.take_for_send(owner)
    }

    pub fn restore(&mut self, owner: &ScopedDraftOwnerKey, item: ProjectMaterialItemView) {
        self.linked.entry(owner.clone()).or_insert(item);
    }

    pub fn linked(&self, owner: &ScopedDraftOwnerKey) -> Option<&ProjectMaterialItemView> {
        self.linked.get(owner)
    }

    pub fn error(&self, owner: &ScopedDraftOwnerKey) -> Option<&str> {
        self.errors.get(owner).map(String::as_str)
    }

    pub fn is_checking(&self, owner: &ScopedDraftOwnerKey) -> bool {
        self.pending.contains_key(owner)
    }
}

#[cfg(test)]
pub(crate) fn sample_material(sha: &str) -> ProjectMaterialItemView {
    ProjectMaterialItemView {
        material_id: "mat-1".into(),
        project_id: "proj-1".into(),
        rel_path: "docs/plan.md".into(),
        title: "행사 계획".into(),
        kind: "document".into(),
        size_bytes: 10,
        sha256: sha.into(),
        excerpt: String::new(),
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_home_starters::{DraftConnectionScope, DraftTargetKey};
    use std::sync::Arc;

    fn owner(bot: &str) -> ScopedDraftOwnerKey {
        ScopedDraftOwnerKey::new(
            DraftConnectionScope::Bound(Arc::from("server#acct:a")),
            None,
            DraftTargetKey::Bot(bot.into()),
        )
    }

    fn linked(bot: &str) -> MaterialLinks {
        let mut links = MaterialLinks::default();
        let check = links
            .begin_check(owner(bot), "proj-1".into(), "mat-1".into())
            .expect("check");
        assert_eq!(
            links.settle_check(check.serial, Ok(sample_material("a"))),
            Some(owner(bot))
        );
        links
    }

    #[test]
    fn the_link_goes_out_once_and_comes_back_after_a_refusal() {
        let mut links = linked("bot-1");
        assert!(links.take_for_send(&owner("bot-2")).is_none());
        let sent = links.take_for_send(&owner("bot-1")).expect("linked");
        assert!(links.linked(&owner("bot-1")).is_none());
        links.restore(&owner("bot-1"), sent);
        assert_eq!(
            links.linked(&owner("bot-1")).map(|i| i.sha256.as_str()),
            Some("a")
        );
    }

    #[test]
    fn retry_keeps_the_material_until_the_user_unlinks_it() {
        let mut links = linked("bot-1");
        links.take_for_send(&owner("bot-1"));
        assert!(links.take_for_retry(&owner("bot-1")).is_some());
        links.remove(&owner("bot-1"));
        assert!(links.take_for_retry(&owner("bot-1")).is_none());

        let mut links = linked("bot-1");
        links.take_for_send(&owner("bot-1"));
        assert!(links.take_for_send(&owner("bot-1")).is_none());
        assert!(
            links.take_for_retry(&owner("bot-1")).is_none(),
            "a later plain message must not bring the old material back"
        );
    }

    #[test]
    fn a_late_or_refused_check_does_not_link() {
        let mut links = MaterialLinks::default();
        let check = links
            .begin_check(owner("bot-1"), "proj-1".into(), "mat-1".into())
            .expect("check");
        assert!(links.is_checking(&owner("bot-1")));
        assert!(
            links
                .begin_check(owner("bot-1"), "proj-1".into(), "mat-1".into())
                .is_none()
        );
        links.release();
        assert!(
            links
                .settle_check(check.serial, Ok(sample_material("a")))
                .is_none()
        );
        assert!(links.linked(&owner("bot-1")).is_none());

        let check = links
            .begin_check(owner("bot-1"), "proj-1".into(), "mat-1".into())
            .expect("second check");
        assert!(links.settle_check(1, Ok(sample_material("a"))).is_none());
        assert!(links.is_checking(&owner("bot-1")));
        assert!(
            links
                .settle_check(check.serial, Err("거절".into()))
                .is_none()
        );
        assert_eq!(links.error(&owner("bot-1")), Some("거절"));
        assert!(links.linked(&owner("bot-1")).is_none());
    }

    #[test]
    fn two_bots_check_their_materials_at_the_same_time() {
        let mut links = MaterialLinks::default();
        let check = |links: &mut MaterialLinks, bot: &str| {
            links.begin_check(owner(bot), "proj-1".into(), "mat-1".into())
        };
        let first = check(&mut links, "bot-1").expect("first bot");
        let second = check(&mut links, "bot-2").expect("second bot");
        assert_eq!(
            links.settle_check(second.serial, Ok(sample_material("b"))),
            Some(owner("bot-2"))
        );
        assert!(links.is_checking(&owner("bot-1")));
        assert_eq!(
            links.settle_check(first.serial, Ok(sample_material("a"))),
            Some(owner("bot-1"))
        );
        let sha = |bot: &str| links.linked(&owner(bot)).map(|item| item.sha256.clone());
        assert_eq!(sha("bot-1").as_deref(), Some("a"));
        assert_eq!(sha("bot-2").as_deref(), Some("b"));
    }

    #[test]
    fn server_refusals_have_their_own_advice() {
        let http = |status, code: &str| DeskError::HttpStatus {
            status,
            message: format!(r#"{{"error":{{"code":"{code}"}}}}"#),
        };
        let notice = |status, code| refusal_notice(&http(status, code)).unwrap_or_default();
        assert!(notice(409, "material_version_mismatch").contains("다시 불러온"));
        assert!(notice(409, "material_recipient_mismatch").contains("대상"));
        assert!(notice(410, "material_unavailable").contains("삭제"));
        assert!(notice(503, "capability_unavailable").contains("사용할 수 없습니다"));
        assert!(notice(404, "not_found").contains("사용할 수 없습니다"));
        assert_eq!(refusal_notice(&http(500, "internal")), None);
        assert_eq!(check_notice(&http(500, "internal")), REQUEST_FAILED_NOTICE);
    }
}
