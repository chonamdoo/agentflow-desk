use desk_protocol::{SecretRequest, SecretRequestStatus};
use gpui::Context;
use serde_json::{Value, json};

use super::thread_composer::{SESSION_ID, session};
use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::secret_request_card::{SecretRequestCard, SecretRequestFailure, SecretRequestGate};
use crate::thread_pane::ThreadPane;

const SOURCES: &[&str] = &["secret_request_view.rs"];
const FOOTER: &str = "24시간 후 자동 만료 · 암호화 저장";
const SAMPLE: &str = "sample-value";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ThreadSecretRequest, SOURCES;
    "waiting", Typical, waiting, || sv(&["스토어 배포 키를 넣어 주세요", "설정 페이지 열기", "API 키", FOOTER, "거절", "보안 저장"]), None;
    "filled-hidden", Typical, filled_hidden, || sv(&["API 키", "결과를 받을 이메일 (선택)", "보안 저장"]), None;
    "filled-shown", Typical, filled_shown, || sv(&["API 키", "보안 저장"]), None;
    "eight-fields", Typical, eight_fields, || sv(&["스토어 API 키", FOOTER, "보안 저장"]), None;
    "open-page", Typical, open_page, || sv(&["설정 페이지를 열까요?", "취소", "열기"]), None;
    "saving", Busy, saving, || sv(&["스토어 배포 키를 넣어 주세요", "저장하는 중…"]), None;
    "not-saved", Typical, not_saved, || sv(&["저장하지 못했어요. 값을 다시 넣어 주세요.", "보안 저장"]), None;
    "saved", Typical, saved, || sv(&["보안 저장됨 · 원문 비공개"]), None;
    "declined", Typical, declined, || sv(&["거절됨"]), None;
    "cancelled", Typical, cancelled, || sv(&["요청 종료됨"]), None;
    "timed-out", Typical, timed_out, || sv(&["시간 초과"]), None;
    "offline", Blocked, offline, || sv(&["연결이 끊겨 비밀 값을 넣을 수 없어요. 다시 연결한 뒤 넣어 주세요."]), None;
    "read-only", Blocked, read_only, || sv(&["이 기기는 보기만 할 수 있어요. 비밀 값은 허용한 기기에서 넣어 주세요."]), None;
    "owner-only", Blocked, owner_only, || sv(&["이 비밀 값은 소유자만 넣을 수 있어요. 소유자의 기기에서 넣어 주세요."]), None;
    "past-record", Blocked, past_record, || sv(&["지난 기록에서 다시 보여 준 요청이에요. 필요하면 AI에게 다시 요청해 달라고 해 주세요."]), None;
    "full-stop", Blocked, full_stop, || sv(&["전체 정지 중에는 비밀 값을 넣을 수 없어요."]), None;
);

type Prepare = fn(&mut SecretRequestCard, &mut Context<SecretRequestCard>);

fn with_card(pane: &mut ThreadPane, cx: &mut Context<ThreadPane>, prepare: Prepare) {
    pane.secret_requests.update(cx, prepare);
}

fn waiting(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| open(card, two_fields(), cx))
    })
}

fn filled_hidden(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            open(card, two_fields(), cx);
            card.fill_for_gallery(&[(SAMPLE, false), ("me@example.com", false)]);
        })
    })
}

fn filled_shown(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            open(card, two_fields(), cx);
            card.fill_for_gallery(&[(SAMPLE, true)]);
        })
    })
}

fn eight_fields(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            let fields = json!([
                { "name": "m1", "label": "스토어 API 키", "placeholder": "발급받은 키" },
                { "name": "m2", "label": "서명 키 비밀번호", "placeholder": "비밀번호" },
                { "name": "m3", "label": "서명 키 별칭", "secret": false, "placeholder": "예: release" },
                { "name": "m4", "label": "오류 보고 토큰", "placeholder": "발급받은 토큰" },
                { "name": "m5", "label": "결제 확인 키", "placeholder": "발급받은 키" },
                { "name": "m6", "label": "팀 ID", "secret": false, "placeholder": "예: TEAM01" },
                { "name": "m7", "label": "알림 웹훅 주소", "optional": true, "placeholder": "https://" },
                { "name": "m8", "label": "키 관리 메모", "secret": false, "optional": true }
            ]);
            open(card, fields, cx);
        })
    })
}

fn open_page(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            open(card, two_fields(), cx);
            card.ask_to_open_for_gallery();
        })
    })
}

fn saving(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            open(card, two_fields(), cx);
            card.fill_for_gallery(&[(SAMPLE, false)]);
            card.begin_for_gallery()
                .unwrap_or_else(|| panic!("the card did not start to save"));
        })
    })
}

fn finish(
    card: &mut SecretRequestCard,
    result: Result<SecretRequestStatus, SecretRequestFailure>,
    cx: &mut Context<SecretRequestCard>,
) {
    open(card, two_fields(), cx);
    card.fill_for_gallery(&[(SAMPLE, false)]);
    let ticket = card
        .begin_for_gallery()
        .unwrap_or_else(|| panic!("the card did not start to save"));
    card.answered(&ticket, result, cx);
}

fn not_saved(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            finish(card, Err(SecretRequestFailure::NotSaved), cx);
        })
    })
}

fn saved(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            finish(card, Ok(SecretRequestStatus::Saved), cx);
        })
    })
}

fn declined(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| settle(card, "declined", cx))
    })
}

fn cancelled(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| settle(card, "cancelled", cx))
    })
}

fn timed_out(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| settle(card, "timed_out", cx))
    })
}

fn offline(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            open(card, two_fields(), cx);
            card.clear_for_disconnect(cx);
        })
    })
}

fn read_only(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            lock(
                card,
                SecretRequestGate {
                    read_only: true,
                    ..online()
                },
                cx,
            );
        })
    })
}

fn owner_only(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            finish(card, Err(SecretRequestFailure::OwnerOnly), cx);
        })
    })
}

fn past_record(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            lock(
                card,
                SecretRequestGate {
                    archived: true,
                    ..online()
                },
                cx,
            );
        })
    })
}

fn full_stop(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        with_card(pane, cx, |card, cx| {
            lock(
                card,
                SecretRequestGate {
                    full_stop: true,
                    ..online()
                },
                cx,
            );
        })
    })
}

fn online() -> SecretRequestGate {
    SecretRequestGate {
        connected: true,
        visible: true,
        ..SecretRequestGate::default()
    }
}

fn open(card: &mut SecretRequestCard, fields: Value, cx: &mut Context<SecretRequestCard>) {
    let load = card
        .sync(Some(SESSION_ID), 1, online(), None, cx)
        .unwrap_or_else(|| panic!("the card did not ask for the secret requests"));
    card.loaded(&load, Ok(vec![request("pending", fields)]), cx);
}

fn settle(card: &mut SecretRequestCard, status: &str, cx: &mut Context<SecretRequestCard>) {
    open(card, two_fields(), cx);
    let load = card
        .reload_for(SESSION_ID)
        .unwrap_or_else(|| panic!("the card did not read the secret requests again"));
    card.loaded(&load, Ok(vec![request(status, two_fields())]), cx);
}

fn lock(
    card: &mut SecretRequestCard,
    gate: SecretRequestGate,
    cx: &mut Context<SecretRequestCard>,
) {
    open(card, two_fields(), cx);
    card.sync(Some(SESSION_ID), 1, gate, None, cx);
}

fn two_fields() -> Value {
    json!([
        { "name": "key", "label": "API 키", "placeholder": "발급받은 키" },
        {
            "name": "mail",
            "label": "결과를 받을 이메일",
            "secret": false,
            "optional": true,
            "placeholder": "예: me@example.com"
        }
    ])
}

fn request(status: &str, fields: Value) -> SecretRequest {
    let row = json!({
        "requestId": "secret-demo",
        "sessionId": SESSION_ID,
        "turnId": "turn-demo",
        "label": "스토어 배포 키를 넣어 주세요",
        "reason": "5% 배포를 실행하려면 스토어 계정의 API 키가 필요해요.",
        "url": "https://store.example.com/settings/api-keys",
        "fields": fields,
        "status": status,
        "templateId": "af.secret.request"
    });
    serde_json::from_value(row)
        .unwrap_or_else(|error| panic!("the server secret request no longer reads: {error}"))
}
