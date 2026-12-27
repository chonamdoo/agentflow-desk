use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use af_desk_db::DeskDb;
use http::{Method, StatusCode};
use uuid::Uuid;

use crate::auth::IngressMode;
use crate::batch2_state::Batch2State;
use crate::personal_access::*;
use crate::personal_release::ReleaseGate;
use crate::ssh_attach::SshAttachManager;

fn setup() -> (Arc<DeskDb>, Arc<Batch2State>, PersonalAssistGrant) {
    let mut db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    db.start_personal_drafts();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE personal_assist_feature_state
             SET enabled = 1, clean_shutdown = 0, enabled_deployment = 'deploy-a', enabled_revision = 1
             WHERE singleton = 1",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let db = Arc::new(db);
    let mut state = Batch2State::default();
    state.personal.release = ReleaseGate::from_manifest(
        &crate::personal_release::test_support::synthetic_manifest("deploy-a").to_string(),
    );
    state.personal.enabled.store(true, Ordering::Release);
    let state = Arc::new(state);
    let grant = capture(&db, &state, &IngressMode::Local, LOCAL, None).unwrap();
    (db, state, grant)
}

struct RevocationLockProbe {
    state: Arc<Batch2State>,
    held: Mutex<Option<bool>>,
}

impl std::task::Wake for RevocationLockProbe {
    fn wake(self: Arc<Self>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            state.with_remote_access_lock(|| {
                let _ = tx.send(());
            });
        });
        let held = rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err();
        self.held.lock().unwrap().get_or_insert(held);
    }
}

fn attached(
    db: &Arc<DeskDb>,
    state: &Arc<Batch2State>,
    attach: &SshAttachManager,
) -> (crate::auth::VerifiedAttachSession, PersonalAssistGrant) {
    let issued = attach
        .issue_code(crate::config::HostMode::Normal, None, None)
        .unwrap();
    let exchanged = attach
        .exchange_code(crate::ssh_attach::DeviceExchangeInput {
            code: &issued.code,
            device_label: None,
            instance_id: None,
            origin: Some("http://127.0.0.1:49152"),
            peer_key: None,
        })
        .unwrap();
    let cookie = exchanged.set_cookie.split(';').next().unwrap();
    let token = cookie.split_once('=').unwrap().1;
    let session = attach.verify_cookie_token(token).unwrap();
    let grant = capture(
        db,
        state,
        &IngressMode::SshAttach { attach_port: 49152 },
        &format!("ssh_attach:{}", session.session_id),
        None,
    )
    .unwrap();
    (session, grant)
}

async fn revoke_by_route(
    grant: &PersonalAssistGrant,
    attach: &Arc<SshAttachManager>,
    signed_in: Option<&crate::auth::VerifiedAttachSession>,
    method: Method,
    path: &str,
) -> StatusCode {
    let data_dir = std::env::temp_dir().join(format!("af-attach-revoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let host_state = crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
    let (mode, actor) = match signed_in {
        Some(session) => (
            IngressMode::SshAttach { attach_port: 49152 },
            format!("ssh_attach:{}", session.session_id),
        ),
        None => (IngressMode::Local, LOCAL.to_owned()),
    };
    let ctx = crate::routes_batch2::Batch2Context {
        db: &grant.db,
        state: &grant.b2,
        server_state: None,
        tailscale_serve: None,
        ssh_attach: Some(attach),
        ingress_mode: &mode,
        attach_session: signed_in,
        actor: &actor,
        origin: None,
        peer_ip: None,
        bearer_token: None,
        tailscale_ingress_host: None,
        tailscale_authenticated: false,
        data_dir: &data_dir,
        host_state: &host_state,
        model_discovery: None,
        install_token: "",
        version: "test",
        port: 0,
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        content_type: None,
        body: &[],
    };
    let status = crate::routes_batch2::network_mobile_config::handle(&method, path, &ctx)
        .await
        .unwrap()
        .status();
    std::fs::remove_dir_all(&data_dir).unwrap();
    status
}

fn attach_manager(state: &Batch2State) -> Arc<SshAttachManager> {
    let attach = Arc::new(SshAttachManager::new(true, "test".into(), "test".into()));
    attach.set_listener_handle(
        49152,
        tokio::sync::watch::channel(false).0,
        tokio::spawn(std::future::pending()),
    );
    assert!(state.personal.attach.set(Arc::downgrade(&attach)).is_ok());
    attach
}

#[tokio::test]
async fn personal_access_attach_revocation_routes_end_sessions_under_the_access_lock() {
    use futures_util::Stream;
    let (db, state, _) = setup();
    let attach = attach_manager(&state);
    for route in ["sign-out", "network-device", "mobile-device", "all-devices"] {
        let (session, remote) = attached(&db, &state, &attach);
        let id = &session.session_id;
        let probe = Arc::new(RevocationLockProbe {
            state: Arc::clone(&state),
            held: Mutex::new(None),
        });
        let waker = std::task::Waker::from(Arc::clone(&probe));
        let mut watched = std::pin::pin!(
            attach
                .session_subscription(id)
                .unwrap()
                .guard(futures_util::stream::pending::<()>()),
        );
        assert!(
            watched
                .as_mut()
                .poll_next(&mut std::task::Context::from_waker(&waker))
                .is_pending()
        );
        let (signed_in, method, path) = match route {
            "sign-out" => (Some(&session), Method::POST, "/auth/sign-out".to_owned()),
            "network-device" => (None, Method::DELETE, format!("/network/devices/{id}")),
            "mobile-device" => (None, Method::DELETE, format!("/mobile/devices/{id}")),
            _ => (None, Method::DELETE, "/network/devices".to_owned()),
        };
        assert_eq!(
            revoke_by_route(&remote, &attach, signed_in, method, &path).await,
            StatusCode::OK,
            "{route}"
        );
        assert_eq!(*probe.held.lock().unwrap(), Some(true), "{route}");
        assert!(
            remote.confirm::<()>(|| panic!("late write")).is_err(),
            "{route}"
        );
    }
}

#[tokio::test]
async fn personal_access_sign_out_waits_for_the_confirmed_write_in_progress() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (db, state, _) = setup();
    let attach = attach_manager(&state);
    let (session, remote) = attached(&db, &state, &attach);
    let written = Arc::new(AtomicBool::new(false));
    let (entered, confirmed) = std::sync::mpsc::channel();
    let writer = std::thread::spawn({
        let remote = remote.clone();
        let written = Arc::clone(&written);
        move || {
            remote.confirm(|| {
                entered.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(300));
                written.store(true, Ordering::SeqCst);
                Ok(())
            })
        }
    });
    confirmed.recv().unwrap();
    let status = revoke_by_route(
        &remote,
        &attach,
        Some(&session),
        Method::POST,
        "/auth/sign-out",
    )
    .await;
    assert!(written.load(Ordering::SeqCst));
    assert_eq!(status, StatusCode::OK);
    writer.join().unwrap().unwrap();
    assert!(remote.confirm::<()>(|| panic!("late write")).is_err());
}
