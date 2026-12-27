use std::path::PathBuf;

use gpui::{AppContext, IntoElement};

use super::{gallery_entries, rt, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::host_onboarding_modal::{
    CloudKind, HostOnboardingModal, HostOnboardingRequest, ProbePhase,
};
use crate::remote_attach::{HostOnboardingProbeOutcome, HostOnboardingProbeStep};

const SOURCES: &[&str] = &["host_onboarding_modal.rs"];
const LONG_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIB0demoPublicKeyForGalleryOnly0123456789abcdefgh nara-demo@very-long-computer-name.local";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(HostOnboardingModal, SOURCES;
    "choose", Typical, choose, || sv(&["이미 있는 컴퓨터 연결", "새 클라우드 만들기", "취소"]), None;
    "address", Empty, address, || sv(&["연결 테스트", "취소", "더 정하기"]), None;
    "testing", Busy, testing, || sv(&["컴퓨터 찾기", "일회용 코드 받기", "연결 열기", "같은 서버인지 확인", "취소"]), None;
    "unknown-host", Typical, unknown_host, || sv(&["이 컴퓨터가 맞나요?", "맞아요", "취소"]), None;
    "fingerprint-changed", Blocked, fingerprint_changed, || sv(&["전에 연결한 컴퓨터와 달라요", "닫기"]), None;
    "key-rejected", LongText, key_rejected, || sv(&["공개 키 복사", "다시 시도", "닫기"]), None;
    "key-missing", Blocked, key_missing, || sv(&["이 Mac에서 공개 키 파일을 찾지 못했어요.", "다시 시도", "닫기"]), None;
    "not-found", Blocked, not_found, || sv(&["컴퓨터를 찾지 못했어요", "다시 시도", "주소 고치기", "닫기"]), None;
    "verified", Typical, verified, || sv(&["저장하고 바꾸기", "저장만"]), None;
    "new-cloud", Dense, new_cloud, || sv(&["PM에게 맡기기", "안내 보기", "취소"]), None;
);

fn choose(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, None)
}

fn address(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, Some((None, ProbePhase::Idle)))
}

fn testing(fx: &mut FixtureCx) -> GalleryView {
    let step = Some(HostOnboardingProbeStep::OpenTunnel);
    modal(fx, Some((None, ProbePhase::Running(step))))
}

fn done(fx: &mut FixtureCx, outcome: HostOnboardingProbeOutcome) -> GalleryView {
    modal(fx, Some((None, ProbePhase::Done(outcome))))
}

fn unknown_host(fx: &mut FixtureCx) -> GalleryView {
    done(
        fx,
        HostOnboardingProbeOutcome::UnknownHost {
            host: "100.64.0.12".to_string(),
            port: 22,
            key_type: "ssh-ed25519".to_string(),
            fingerprint_sha256: "SHA256:demo0123456789demo0123456789demo0123456".to_string(),
            known_hosts_entry: "100.64.0.12 ssh-ed25519 AAAA".to_string(),
        },
    )
}

fn fingerprint_changed(fx: &mut FixtureCx) -> GalleryView {
    done(
        fx,
        HostOnboardingProbeOutcome::FingerprintMismatch {
            host: "100.64.0.12".to_string(),
            port: 22,
            expected_fingerprint: "SHA256:old0123456789old0123456789old0123456789".to_string(),
            observed_fingerprint: "SHA256:new0123456789new0123456789new0123456789".to_string(),
        },
    )
}

fn key_rejected(fx: &mut FixtureCx) -> GalleryView {
    rejected(fx, LONG_KEY)
}

fn key_missing(fx: &mut FixtureCx) -> GalleryView {
    rejected(fx, "")
}

fn rejected(fx: &mut FixtureCx, public_key_line: &str) -> GalleryView {
    done(
        fx,
        HostOnboardingProbeOutcome::KeyRejected {
            public_key_path: PathBuf::from("/demo/.ssh/id_ed25519.pub"),
            public_key_line: public_key_line.to_string(),
        },
    )
}

fn not_found(fx: &mut FixtureCx) -> GalleryView {
    let reason = "ssh: connect to host 100.64.0.12 port 22: Operation timed out";
    done(
        fx,
        HostOnboardingProbeOutcome::Unreachable(reason.to_string()),
    )
}

fn verified(fx: &mut FixtureCx) -> GalleryView {
    done(
        fx,
        HostOnboardingProbeOutcome::Verified {
            host_mode: None,
            server_version: "0.1.0".to_string(),
            can_resume: false,
        },
    )
}

fn new_cloud(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, Some((Some(CloudKind::Gcp), ProbePhase::Idle)))
}

fn modal(fx: &mut FixtureCx, shown: Option<(Option<CloudKind>, ProbePhase)>) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = HostOnboardingModal::new(cx);
        modal.set_theme(theme, cx);
        modal.open(
            HostOnboardingRequest {
                registry_path: None,
                known_hosts: None,
                ssh_bin: PathBuf::from("/nonexistent/ssh"),
                device_label: "gallery".to_string(),
                runtime: rt().handle().clone(),
            },
            cx,
        );
        if let Some((cloud, phase)) = shown {
            modal.preview(cloud, phase);
        }
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
