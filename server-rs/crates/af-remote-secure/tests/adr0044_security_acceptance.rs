use af_protocol::{
    ChunkedEvidenceHeader, ControlPlaneDirectoryEntry, DeviceEnrollmentApproval,
    DeviceEnrollmentRequest, FixedMacExecutor, HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES,
    HYBRID_EVIDENCE_MAX_FILE_BYTES, HYBRID_EVIDENCE_MAX_JOB_BYTES, HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
    HYBRID_EVIDENCE_MIN_FREE_BYTES, HYBRID_PROTOCOL_VERSION, HYBRID_QA_IS_AF_RUN_DONE,
    HostKeyRotationCertificate, HostMode, HostOnlineStatus, HybridWorkerError, KeyProtectionLevel,
    OuterRelayRecord, OwnerApprovedPlan, REMOTE_CHALLENGE_LEN, REMOTE_PROTOCOL_VERSION,
    REMOTE_QR_INVITE_MAX_TTL_MS, REMOTE_RESUMPTION_TICKET_TTL_SECS, REMOTE_ROUTE_ID_LEN,
    REMOTE_SCOPE_MOBILE_READONLY, REMOTE_SESSION_ID_LEN, RedactedArray, RedactedBytes,
    RemoteAuthOkPayload, RemoteAuthPayload, RemoteFrameKind, RemoteResumeOkPayload,
    RemoteResumePayload, RemoteRole, SignedGitBundleManifest, SignedWorkerCapabilities,
    WorkerCapabilityTag, WorkerNodeRole, WorkerTaskLease, enforce_role_key_isolation,
    git_bundle_manifest_signing_transcript, owner_approved_plan_signing_transcript,
    parse_qa_completion_payload_strict, worker_capabilities_signing_transcript,
    worker_task_lease_signing_transcript,
};
use af_remote_secure::{
    AgUiCursor, AuthExpectation, BusinessWriteKind, CONTINUITY_REKEY_AFTER_BYTES,
    CONTINUITY_REKEY_AFTER_MS, CandidateStageRequest, ClientContinuityEngine, ComputerCursor,
    ContinuityError, ContinuityPolicy, CursorScope, DEFAULT_LAN_STABILITY_DWELL_MS,
    DeviceAllowlist, DeviceApprovalRegistry, DeviceTrustState, DisconnectCause,
    DpopExpectedRequest, DpopProofClaims, DpopVerifier, DualSignatureError, EventCursorStore,
    EventStreamCursor, EvidenceIntegrityError, HostEnrollmentGrant, HostKeyPinStore,
    HostKeyRotationRole, HostPin, IdentityKeypair, LogicalSessionState,
    MAX_CONSUMED_HANDSHAKE_HASHES, NoiseInitiator, NoiseResponder, NoiseStaticKeypair,
    PairedDeviceRecord, PhysicalTransport, QaWorkerIdentityPosture, QaWorkerPostureError,
    QrInviteStore, RekeyPolicy, RekeyReason, RekeyState, ResumeOkExpectation,
    ResumptionTicketIssuer, ResumptionTicketKey, ResyncReason, RetentionWindow, SecureError,
    SecureTransport, SequenceTracker, SessionChannelState, TicketIssueRequest, TicketScope,
    VerifiedAuthOk, VerifiedResumeOk, auth_signing_transcript, compute_ath, create_dpop_proof,
    device_enrollment_approval_transcript, device_enrollment_proof_transcript,
    enforce_qa_worker_isolation, host_key_fingerprint, host_key_rotation_transcript,
    is_class_b_disabled_values, resume_signing_transcript, verify_dual_signed_plan_and_lease,
    verify_evidence_chunk_integrity,
};

struct AcceptanceRig {
    host_id: String,
    host_key_epoch: u64,
    host_identity: IdentityKeypair,
    host_noise: NoiseStaticKeypair,
    device_id: String,
    device_identity: IdentityKeypair,
    device_noise: NoiseStaticKeypair,
    allowlist: DeviceAllowlist,
    pin_store: HostKeyPinStore,
    issuer: ResumptionTicketIssuer,
}

struct AuthOkParams<'a> {
    host_key_epoch: u64,
    host_identity: &'a IdentityKeypair,
    host_noise: &'a NoiseStaticKeypair,
    session_id: [u8; REMOTE_SESSION_ID_LEN],
    generation: u64,
    role: RemoteRole,
    allowed_project_ids: Vec<String>,
    project_scope_restricted: bool,
    resumption_ticket: Option<af_protocol::RemoteResumptionTicketEnvelope>,
    now_ms: u64,
}

impl AcceptanceRig {
    fn new() -> Self {
        let host_id = "host-seoul-primary".to_owned();
        let host_key_epoch = 1;
        let host_identity = IdentityKeypair::generate().unwrap();
        let host_noise = NoiseStaticKeypair::generate().unwrap();
        let device_id = "dev-ios-owner".to_owned();
        let device_identity = IdentityKeypair::generate().unwrap();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let mut allowlist = DeviceAllowlist::new();
        allowlist
            .register(PairedDeviceRecord {
                device_id: device_id.clone(),
                device_key_epoch: 1,
                permission_epoch: 1,
                identity_public_key: device_identity.public_key(),
                noise_static_public_key: *device_noise.public_key(),
                role: RemoteRole::MobileStandard,
                allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
                revoked: false,
            })
            .unwrap();
        let pin = HostPin::new(
            host_id.clone(),
            host_key_epoch,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut pin_store = HostKeyPinStore::new();
        pin_store.pin_initial(pin).unwrap();
        let issuer = ResumptionTicketIssuer::new(
            host_id.clone(),
            ResumptionTicketKey::generate().unwrap(),
            REMOTE_RESUMPTION_TICKET_TTL_SECS,
        )
        .unwrap();
        Self {
            host_id,
            host_key_epoch,
            host_identity,
            host_noise,
            device_id,
            device_identity,
            device_noise,
            allowlist,
            pin_store,
            issuer,
        }
    }

    fn host_pin(&self) -> HostPin {
        self.pin_store.get(&self.host_id).unwrap().clone()
    }

    fn default_scope(&self) -> CursorScope {
        CursorScope::new(1, RemoteRole::MobileStandard, ["proj-alpha", "proj-beta"])
    }

    fn new_engine(&self, policy: ContinuityPolicy, now_ms: u64) -> ClientContinuityEngine {
        ClientContinuityEngine::new(
            self.host_id.clone(),
            self.device_id.clone(),
            policy,
            self.pin_store.clone(),
            DeviceTrustState::Trusted {
                device_key_epoch: 1,
                permission_epoch: 1,
            },
            self.default_scope(),
            now_ms,
        )
        .unwrap()
    }

    fn perform_noise_ik_auth_with_scope(
        &self,
        params: AuthOkParams<'_>,
    ) -> (SecureTransport, SecureTransport, VerifiedAuthOk) {
        let AuthOkParams {
            host_key_epoch,
            host_identity,
            host_noise,
            session_id,
            generation,
            role,
            allowed_project_ids,
            project_scope_restricted,
            resumption_ticket,
            now_ms,
        } = params;
        let now_secs = now_ms / 1_000;
        let policy = RekeyPolicy::default();
        let host_pin = HostPin::new(
            self.host_id.clone(),
            host_key_epoch,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut initiator = NoiseInitiator::new(&self.device_noise, host_pin).unwrap();
        let msg1 = initiator.write_msg1().unwrap();
        let responder =
            NoiseResponder::new(host_noise, self.host_id.clone(), host_key_epoch).unwrap();
        let (verified_responder, peer) = responder.read_msg1(&msg1, &self.allowlist).unwrap();
        let (msg2, server_unauth, server_hash) = verified_responder
            .write_msg2(session_id, 1, now_secs, policy)
            .unwrap();
        let (client_unauth, client_hash) = initiator
            .read_msg2(&msg2, session_id, 1, now_secs, policy)
            .unwrap();
        assert_eq!(client_hash, server_hash);

        let challenge = [0x5au8; REMOTE_CHALLENGE_LEN];
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch,
            device_id: self.device_id.clone(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(client_hash),
            connection_id: format!("conn-{generation}"),
            session_generation: generation,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 5_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(self.device_identity.sign(&transcript).unwrap().to_vec());
        let mut server = server_unauth
            .complete_auth(
                &auth,
                &AuthExpectation {
                    host_id: &self.host_id,
                    host_key_epoch,
                    connection_id: &format!("conn-{generation}"),
                    session_generation: generation,
                    challenge: &challenge,
                    peer_device: &peer.device,
                    now_ms,
                },
            )
            .unwrap();
        let auth_ok = RemoteAuthOkPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch,
            device_id: self.device_id.clone(),
            device_key_epoch: 1,
            role,
            allowed_project_ids,
            project_scope_restricted,
            connection_generation: generation,
            server_seq: 0,
            resumption_ticket,
        };
        let auth_ok_wire = server
            .encrypt_frame(
                RemoteFrameKind::AuthOk,
                0,
                0,
                &auth_ok.encode().unwrap(),
                now_secs,
            )
            .unwrap();
        let (client, verified_auth_ok) = client_unauth
            .complete_initiator_auth_ok(
                &auth_ok_wire,
                &self.host_id,
                host_key_epoch,
                &self.device_id,
                1,
            )
            .unwrap();
        assert_eq!(
            client.handshake_proof().unwrap().handshake_hash(),
            &client_hash
        );
        assert_eq!(verified_auth_ok.handshake_hash(), &client_hash);
        assert_eq!(verified_auth_ok.connection_generation(), generation);
        (client, server, verified_auth_ok)
    }

    fn perform_noise_ik_auth_with_host(
        &self,
        host_key_epoch: u64,
        host_identity: &IdentityKeypair,
        host_noise: &NoiseStaticKeypair,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        generation: u64,
        now_ms: u64,
    ) -> (SecureTransport, SecureTransport, VerifiedAuthOk) {
        self.perform_noise_ik_auth_with_scope(AuthOkParams {
            host_key_epoch,
            host_identity,
            host_noise,
            session_id,
            generation,
            role: RemoteRole::MobileStandard,
            allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
            project_scope_restricted: true,
            resumption_ticket: None,
            now_ms,
        })
    }

    fn perform_noise_ik_auth(
        &self,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        generation: u64,
        now_ms: u64,
    ) -> (SecureTransport, SecureTransport, VerifiedAuthOk) {
        self.perform_noise_ik_auth_with_host(
            self.host_key_epoch,
            &self.host_identity,
            &self.host_noise,
            session_id,
            generation,
            now_ms,
        )
    }

    fn perform_noise_ik_proof(
        &self,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        generation: u64,
        now_ms: u64,
    ) -> (SecureTransport, VerifiedAuthOk) {
        let (client, _server, verified_auth_ok) =
            self.perform_noise_ik_auth(session_id, generation, now_ms);
        (client, verified_auth_ok)
    }

    fn exchange_verified_resume_ok(
        &mut self,
        engine: &mut ClientContinuityEngine,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        connection_generation: u64,
        resync_required: bool,
        override_next_ticket: Option<af_protocol::RemoteResumptionTicketEnvelope>,
        now_ms: u64,
    ) -> (SecureTransport, VerifiedResumeOk) {
        let now_secs = now_ms / 1_000;
        let (resume_init, msg1) = engine
            .begin_resume_handshake(HostMode::Normal, &self.device_noise, now_ms)
            .unwrap();
        let resp = NoiseResponder::new(&self.host_noise, self.host_id.clone(), self.host_key_epoch)
            .unwrap();
        let (vresp, peer) = resp.read_msg1(&msg1, &self.allowlist).unwrap();
        let (msg2, server_unauth, s_hash) = vresp
            .write_msg2(session_id, 1, now_secs, RekeyPolicy::default())
            .unwrap();
        let (mut client_unauth, c_hash) = resume_init
            .read_msg2(&msg2, session_id, 1, now_secs, RekeyPolicy::default())
            .unwrap();
        assert_eq!(c_hash, s_hash);
        let resume_payload = engine
            .build_resume_payload(
                HostMode::Normal,
                &self.device_identity,
                client_unauth.handshake_proof().unwrap(),
                1,
                1,
                now_ms,
            )
            .unwrap();
        let resume_wire = client_unauth
            .encrypt_control_frame(
                RemoteFrameKind::Resume,
                &resume_payload.encode().unwrap(),
                now_secs,
            )
            .unwrap();
        let (mut resumed_server, _, consumed_ticket) = server_unauth
            .complete_resume(
                &resume_wire,
                &self.host_id,
                self.host_key_epoch,
                &peer.device,
                &mut self.issuer,
                now_ms,
            )
            .unwrap();
        let next_ticket = override_next_ticket.unwrap_or_else(|| {
            self.issue_ticket(
                consumed_ticket.client_seq,
                consumed_ticket.server_seq,
                now_ms,
            )
        });
        let resume_ok = RemoteResumeOkPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            connection_generation,
            acked_client_seq: consumed_ticket.client_seq,
            server_seq: consumed_ticket.server_seq,
            resync_required,
            next_ticket,
        };
        let resume_ok_wire = resumed_server
            .encrypt_frame(
                RemoteFrameKind::ResumeOk,
                0,
                0,
                &resume_ok.encode().unwrap(),
                now_secs,
            )
            .unwrap();
        client_unauth
            .complete_initiator_resume_ok(
                &resume_ok_wire,
                &ResumeOkExpectation {
                    host_id: &self.host_id,
                    host_key_epoch: self.host_key_epoch,
                    device_id: &self.device_id,
                    device_key_epoch: 1,
                    permission_epoch: 1,
                    role: RemoteRole::MobileStandard,
                },
            )
            .unwrap()
    }

    fn issue_ticket(
        &self,
        client_seq: u64,
        server_seq: u64,
        now_ms: u64,
    ) -> af_protocol::RemoteResumptionTicketEnvelope {
        self.issuer
            .issue_ticket(TicketIssueRequest {
                device_id: &self.device_id,
                host_key_epoch: self.host_key_epoch,
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
                client_seq,
                server_seq,
                now_ms,
            })
            .unwrap()
    }

    fn seed_device_registry(&self, now_ms: u64) -> DeviceApprovalRegistry {
        let mut registry =
            DeviceApprovalRegistry::new(self.host_id.clone(), self.host_key_epoch).unwrap();
        registry
            .seed_approved_device(af_protocol::ApprovedDeviceRecord {
                device_id: self.device_id.clone(),
                device_key_epoch: 1,
                device_identity_pubkey: RedactedArray(
                    *self.device_identity.public_key().as_bytes(),
                ),
                device_noise_pubkey: RedactedArray(*self.device_noise.public_key()),
                key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
                permission_scope: "mobile:standard".to_owned(),
                can_approve_enrollments: true,
                allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
                project_scope_restricted: true,
                approved_by: "qr:bootstrap".to_owned(),
                approved_at_ms: now_ms,
                expires_at_ms: None,
                revoked_at_ms: None,
            })
            .unwrap();
        registry
    }
}

fn sha256_hex(fill: u8) -> String {
    let mut out = String::with_capacity(64);
    for _ in 0..32 {
        out.push_str(&format!("{fill:02x}"));
    }
    out
}

fn commit_hex(fill: u8) -> String {
    let mut out = String::with_capacity(40);
    for _ in 0..20 {
        out.push_str(&format!("{fill:02x}"));
    }
    out
}

struct EnrollmentInput<'a> {
    host_id: &'a str,
    host_key_epoch: u64,
    device_id: &'a str,
    device_identity: &'a IdentityKeypair,
    device_noise: &'a NoiseStaticKeypair,
    protection: KeyProtectionLevel,
    issued_at_ms: u64,
    approval: DeviceEnrollmentApproval,
}

fn build_enrollment_req(input: EnrollmentInput<'_>) -> DeviceEnrollmentRequest {
    let mut req = DeviceEnrollmentRequest {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: input.host_id.to_owned(),
        host_key_epoch: input.host_key_epoch,
        device_id: input.device_id.to_owned(),
        device_identity_pubkey: RedactedArray(*input.device_identity.public_key().as_bytes()),
        device_noise_pubkey: RedactedArray(*input.device_noise.public_key()),
        key_protection_level: input.protection,
        requested_scope: None,
        requested_project_ids: vec!["proj-alpha".to_owned()],
        issued_at_ms: input.issued_at_ms,
        proof_signature: RedactedBytes(vec![0u8; 64]),
        approval: input.approval,
    };
    let transcript = device_enrollment_proof_transcript(&req).unwrap();
    req.proof_signature = RedactedBytes(input.device_identity.sign(&transcript).unwrap().to_vec());
    req
}

fn inject_json_field(encoded: &[u8], field_json: &str) -> Vec<u8> {
    let text = std::str::from_utf8(encoded).unwrap();
    let body = text.strip_suffix('}').unwrap();
    format!("{body},{field_json}}}").into_bytes()
}

fn make_rotation_cert(
    host_id: &str,
    prev_epoch: u64,
    new_epoch: u64,
    old_identity: &IdentityKeypair,
    new_identity: &IdentityKeypair,
    new_noise: &NoiseStaticKeypair,
    issued_at_ms: u64,
) -> HostKeyRotationCertificate {
    let mut cert = HostKeyRotationCertificate {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: host_id.to_owned(),
        prev_host_key_epoch: prev_epoch,
        new_host_key_epoch: new_epoch,
        new_host_identity_pubkey: RedactedArray(*new_identity.public_key().as_bytes()),
        new_host_noise_pubkey: RedactedArray(*new_noise.public_key()),
        issued_at_ms,
        old_key_signature: RedactedBytes(vec![0u8; 64]),
        new_key_signature: RedactedBytes(vec![0u8; 64]),
    };
    let old_tx = host_key_rotation_transcript(
        &cert,
        &old_identity.public_key(),
        HostKeyRotationRole::OldKey,
    )
    .unwrap();
    let new_tx = host_key_rotation_transcript(
        &cert,
        &old_identity.public_key(),
        HostKeyRotationRole::NewKey,
    )
    .unwrap();
    cert.old_key_signature = RedactedBytes(old_identity.sign(&old_tx).unwrap().to_vec());
    cert.new_key_signature = RedactedBytes(new_identity.sign(&new_tx).unwrap().to_vec());
    cert
}

#[test]
fn criterion_01_relay_compromise_sees_only_opaque_ciphertext() {
    let rig = AcceptanceRig::new();
    let (mut client, mut server, _) = rig.perform_noise_ik_auth([0x11u8; 16], 1, 10_000);
    let sensitive_payload =
        br#"{"path":"/api/sessions/sess-secret/messages","token":"sk-live-secret-999","prompt":"deploy prod db key"}"#;
    let ciphertext = client
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 1, sensitive_payload, 10)
        .unwrap();
    let outer = OuterRelayRecord {
        route_id: [0xabu8; REMOTE_ROUTE_ID_LEN],
        ciphertext,
    };
    let outer_bytes = outer.encode().unwrap();
    for leak in [
        b"/api/sessions".as_slice(),
        b"sk-live-secret-999".as_slice(),
        b"deploy prod db key".as_slice(),
        b"sess-secret".as_slice(),
    ] {
        assert!(!outer_bytes.windows(leak.len()).any(|w| w == leak));
    }

    let decoded_outer = OuterRelayRecord::decode(&outer_bytes).unwrap();
    let decrypted = server
        .decrypt_frame(decoded_outer.ciphertext.as_slice())
        .unwrap();
    assert_eq!(decrypted.payload, sensitive_payload);

    let mut tampered = outer_bytes.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    let tampered_outer = OuterRelayRecord::decode(&tampered).unwrap();
    assert!(matches!(
        server.decrypt_frame(tampered_outer.ciphertext.as_slice()),
        Err(SecureError::DecryptFailed)
    ));
}

#[test]
fn criterion_02_compromised_oidc_directory_cannot_enroll_device_or_worker() {
    let rig = AcceptanceRig::new();
    let mut invites = QrInviteStore::new(
        rig.host_id.clone(),
        rig.host_key_epoch,
        rig.host_identity.public_key(),
        *rig.host_noise.public_key(),
        REMOTE_QR_INVITE_MAX_TTL_MS,
    )
    .unwrap();
    let mut registry =
        DeviceApprovalRegistry::new(rig.host_id.clone(), rig.host_key_epoch).unwrap();

    let attacker_id = IdentityKeypair::generate().unwrap();
    let attacker_noise = NoiseStaticKeypair::generate().unwrap();
    let forged_req = build_enrollment_req(EnrollmentInput {
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_id: "dev-rogue-worker",
        device_identity: &attacker_id,
        device_noise: &attacker_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: "qr-forged-by-oidc".to_owned(),
            invite_secret: RedactedBytes(vec![0x77u8; 32]),
        },
    });
    assert!(matches!(
        registry.enroll_device(
            &forged_req,
            Some(&mut invites),
            &HostEnrollmentGrant::default(),
            2_000,
            None,
        ),
        Err(SecureError::InviteInvalid)
    ));

    let fake_approver_req = build_enrollment_req(EnrollmentInput {
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_id: "dev-rogue-approved",
        device_identity: &attacker_id,
        device_noise: &attacker_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "oidc-login-server".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0x33u8; 64]),
        },
    });
    assert!(matches!(
        registry.enroll_device(
            &fake_approver_req,
            Some(&mut invites),
            &HostEnrollmentGrant::default(),
            2_000,
            None,
        ),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    assert!(registry.get("dev-rogue-worker").is_none());
    assert!(registry.get("dev-rogue-approved").is_none());
}

#[test]
fn criterion_03_compromised_oidc_and_relay_together_cannot_access_without_device_key() {
    let rig = AcceptanceRig::new();
    let attacker_noise = NoiseStaticKeypair::generate().unwrap();
    let attacker_dpop = IdentityKeypair::generate().unwrap();
    let access_token = "oidc-compromised-access-token";
    let ath = compute_ath(access_token);
    let proof = create_dpop_proof(
        &attacker_dpop,
        &DpopProofClaims {
            jti: "dpop-jti-attacker-1",
            htm: "POST",
            htu: "https://control.example.kr/v1/relay-admission",
            iat: 100,
            ath: Some(&ath),
        },
    )
    .unwrap();
    let mut verifier = DpopVerifier::new(60, 30);
    let attacker_pub = attacker_dpop.public_key();
    let _verified = verifier
        .verify_proof(
            &proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu: "https://control.example.kr/v1/relay-admission",
                now_secs: 100,
                expected_access_token: Some(access_token),
                expected_pubkey: Some(&attacker_pub),
            },
        )
        .unwrap();

    let mut attacker_init = NoiseInitiator::new(&attacker_noise, rig.host_pin()).unwrap();
    let msg1 = attacker_init.write_msg1().unwrap();
    let responder =
        NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    assert!(matches!(
        responder.read_msg1(&msg1, &rig.allowlist),
        Err(SecureError::UnauthorizedPeerKey)
    ));

    let (_client_unauth, server_unauth, handshake_hash) = {
        let mut init = NoiseInitiator::new(&rig.device_noise, rig.host_pin()).unwrap();
        let m1 = init.write_msg1().unwrap();
        let resp =
            NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
        let (vresp, _) = resp.read_msg1(&m1, &rig.allowlist).unwrap();
        let (m2, s_unauth, s_hash) = vresp
            .write_msg2([0x22u8; 16], 1, 100, RekeyPolicy::default())
            .unwrap();
        let (c_unauth, c_hash) = init
            .read_msg2(&m2, [0x22u8; 16], 1, 100, RekeyPolicy::default())
            .unwrap();
        assert_eq!(c_hash, s_hash);
        (c_unauth, s_unauth, s_hash)
    };
    let challenge = [0x99u8; REMOTE_CHALLENGE_LEN];
    let mut forged_auth = RemoteAuthPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: rig.host_id.clone(),
        host_key_epoch: rig.host_key_epoch,
        device_id: rig.device_id.clone(),
        device_key_epoch: 1,
        noise_handshake_hash: RedactedArray(handshake_hash),
        connection_id: "conn-hijack".to_owned(),
        session_generation: 1,
        challenge: RedactedArray(challenge),
        expires_at_ms: 120_000,
        signature: RedactedBytes(Vec::new()),
    };
    let transcript = auth_signing_transcript(&forged_auth).unwrap();
    forged_auth.signature = RedactedBytes(attacker_dpop.sign(&transcript).unwrap().to_vec());
    let peer_record = rig.allowlist.get(&rig.device_id).unwrap().clone();
    assert!(matches!(
        server_unauth.complete_auth(
            &forged_auth,
            &AuthExpectation {
                host_id: &rig.host_id,
                host_key_epoch: rig.host_key_epoch,
                connection_id: "conn-hijack",
                session_generation: 1,
                challenge: &challenge,
                peer_device: &peer_record,
                now_ms: 100_000,
            },
        ),
        Err(SecureError::SignatureInvalid)
    ));
}

#[test]
fn criterion_04_fake_identical_ssid_and_host_key_swap_fail_closed() {
    let rig = AcceptanceRig::new();
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    let rogue_identity = IdentityKeypair::generate().unwrap();
    let rogue_noise = NoiseStaticKeypair::generate().unwrap();

    let swapped_entry = ControlPlaneDirectoryEntry {
        host_id: rig.host_id.clone(),
        host_key_epoch: rig.host_key_epoch,
        relay_endpoint: "wss://relay.seoul.example.kr/v1".to_owned(),
        key_fingerprint: host_key_fingerprint(
            &rogue_identity.public_key(),
            rogue_noise.public_key(),
        ),
        online_status: HostOnlineStatus::Online,
        last_seen_at_ms: Some(1_500),
    };
    assert!(matches!(
        rig.pin_store.verify_directory_entry(&swapped_entry),
        Err(SecureError::HostKeyMismatch)
    ));

    let rogue_pin = HostPin::new(
        rig.host_id.clone(),
        rig.host_key_epoch,
        rogue_identity.public_key(),
        *rogue_noise.public_key(),
    )
    .unwrap();
    let mut rogue_init = NoiseInitiator::new(&rig.device_noise, rogue_pin).unwrap();
    let rogue_msg1 = rogue_init.write_msg1().unwrap();
    let rogue_resp =
        NoiseResponder::new(&rogue_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    let (rogue_vresp, _) = rogue_resp.read_msg1(&rogue_msg1, &rig.allowlist).unwrap();
    let (rogue_msg2, _, _) = rogue_vresp
        .write_msg2([0x44u8; 16], 1, 1, RekeyPolicy::default())
        .unwrap();
    let (rogue_client_unauth, _) = rogue_init
        .read_msg2(&rogue_msg2, [0x44u8; 16], 1, 1, RekeyPolicy::default())
        .unwrap();
    let rogue_proof = rogue_client_unauth.handshake_proof().unwrap();

    let err = engine.stage_verified_candidate(
        HostMode::Normal,
        CandidateStageRequest {
            path_id: "lan-evil-twin",
            transport: PhysicalTransport::LanDirect,
            claimed_ssid: Some("Home-5G-Trusted"),
            device_key_epoch: 1,
            handshake_proof: rogue_proof,
            observed_at_ms: 1_000,
            now_ms: 1_000,
        },
    );
    assert!(matches!(
        err,
        Err(ContinuityError::Secure(SecureError::HostKeyMismatch))
    ));
    assert_eq!(engine.active_transport(), None);
    assert_eq!(engine.select_best_ready_path(10_000), None);

    let downgrade_pin = HostPin::new(
        rig.host_id.clone(),
        0,
        rig.host_identity.public_key(),
        *rig.host_noise.public_key(),
    )
    .unwrap();
    let mut down_init = NoiseInitiator::new(&rig.device_noise, downgrade_pin).unwrap();
    let down_msg1 = down_init.write_msg1().unwrap();
    let down_resp = NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), 0).unwrap();
    let (down_vresp, _) = down_resp.read_msg1(&down_msg1, &rig.allowlist).unwrap();
    let (down_msg2, _, _) = down_vresp
        .write_msg2([0x45u8; 16], 1, 1, RekeyPolicy::default())
        .unwrap();
    let (down_client_unauth, _) = down_init
        .read_msg2(&down_msg2, [0x45u8; 16], 1, 1, RekeyPolicy::default())
        .unwrap();
    let downgrade_err = engine.stage_verified_candidate(
        HostMode::Normal,
        CandidateStageRequest {
            path_id: "lan-downgrade",
            transport: PhysicalTransport::LanDirect,
            claimed_ssid: Some("Home-5G-Trusted"),
            device_key_epoch: 1,
            handshake_proof: down_client_unauth.handshake_proof().unwrap(),
            observed_at_ms: 1_000,
            now_ms: 1_000,
        },
    );
    assert!(matches!(
        downgrade_err,
        Err(ContinuityError::Secure(SecureError::HostEpochDowngrade))
    ));

    let new_host_identity = IdentityKeypair::generate().unwrap();
    let new_host_noise = NoiseStaticKeypair::generate().unwrap();
    let mut cert = make_rotation_cert(
        &rig.host_id,
        1,
        2,
        &rig.host_identity,
        &new_host_identity,
        &new_host_noise,
        2_000,
    );
    let saved_old_sig = cert.old_key_signature.clone();
    cert.old_key_signature = RedactedBytes(vec![0u8; 64]);
    assert!(matches!(
        engine.apply_host_key_rotation(&cert),
        Err(ContinuityError::Secure(
            SecureError::HostKeyRotationInvalid("old_signature_invalid")
        ))
    ));
    cert.old_key_signature = saved_old_sig;
    let rotated_pin = engine.apply_host_key_rotation(&cert).unwrap();
    assert_eq!(rotated_pin.host_key_epoch, 2);
}

#[test]
fn criterion_05_stolen_resume_ticket_alone_fails_without_device_key() {
    let mut rig = AcceptanceRig::new();
    let stolen_ticket = rig.issue_ticket(10, 20, 1_000);
    let attacker_noise = NoiseStaticKeypair::generate().unwrap();
    let attacker_identity = IdentityKeypair::generate().unwrap();

    let mut attacker_init = NoiseInitiator::new(&attacker_noise, rig.host_pin()).unwrap();
    let msg1 = attacker_init.write_msg1().unwrap();
    let responder =
        NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    assert!(matches!(
        responder.read_msg1(&msg1, &rig.allowlist),
        Err(SecureError::UnauthorizedPeerKey)
    ));

    let mut dev_init = NoiseInitiator::new(&rig.device_noise, rig.host_pin()).unwrap();
    let dev_msg1 = dev_init.write_msg1().unwrap();
    let dev_resp =
        NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    let (verified_resp, peer) = dev_resp.read_msg1(&dev_msg1, &rig.allowlist).unwrap();
    let (msg2, server_unauth, server_hash) = verified_resp
        .write_msg2([0x33u8; 16], 1, 2, RekeyPolicy::default())
        .unwrap();
    let (mut client_unauth, client_hash) = dev_init
        .read_msg2(&msg2, [0x33u8; 16], 1, 2, RekeyPolicy::default())
        .unwrap();
    assert_eq!(client_hash, server_hash);

    let mut forged_resume = RemoteResumePayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: rig.host_id.clone(),
        host_key_epoch: rig.host_key_epoch,
        device_id: rig.device_id.clone(),
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::MobileStandard,
        ticket: stolen_ticket.clone(),
        last_client_seq: 10,
        last_server_seq: 20,
        noise_handshake_hash: RedactedArray(client_hash),
        signature: RedactedBytes(Vec::new()),
    };
    let tx = resume_signing_transcript(&forged_resume).unwrap();
    forged_resume.signature = RedactedBytes(attacker_identity.sign(&tx).unwrap().to_vec());
    let resume_wire = client_unauth
        .encrypt_control_frame(RemoteFrameKind::Resume, &forged_resume.encode().unwrap(), 2)
        .unwrap();
    assert!(matches!(
        server_unauth.complete_resume(
            &resume_wire,
            &rig.host_id,
            rig.host_key_epoch,
            &peer.device,
            &mut rig.issuer,
            2_000,
        ),
        Err(SecureError::SignatureInvalid)
    ));

    let scope = TicketScope {
        device_id: &rig.device_id,
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::MobileStandard,
    };
    rig.issuer
        .consume_ticket(&stolen_ticket, &scope, 2_000)
        .unwrap();
    assert!(matches!(
        rig.issuer.consume_ticket(&stolen_ticket, &scope, 2_500),
        Err(SecureError::TicketReplayed)
    ));
}

#[test]
fn criterion_06_old_ciphertext_replay_and_superseded_generation_rejected() {
    let rig = AcceptanceRig::new();
    let (mut client_g1, mut server_g1, auth_ok_g1) =
        rig.perform_noise_ik_auth([0x51u8; 16], 1, 1_000);
    let (client_g2, mut server_g2, auth_ok_g2) = rig.perform_noise_ik_auth([0x52u8; 16], 2, 2_000);

    let wire_g1 = client_g1
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 1, b"write-gen-1", 1)
        .unwrap();
    assert!(matches!(
        server_g2.decrypt_frame(&wire_g1),
        Err(SecureError::DecryptFailed)
    ));
    assert_eq!(
        server_g1.decrypt_frame(&wire_g1).unwrap().payload,
        b"write-gen-1"
    );
    assert!(matches!(
        server_g1.decrypt_frame(&wire_g1),
        Err(SecureError::DecryptFailed)
    ));
    assert!(server_g1.is_closed());
    let mut seq_tracker = SequenceTracker::new();
    seq_tracker.accept(1).unwrap();
    assert!(matches!(
        seq_tracker.accept(1),
        Err(SecureError::ReplayDetected)
    ));

    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    let cut1 = engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &auth_ok_g1,
            1_000,
        )
        .unwrap();
    assert_eq!(cut1.new_generation, 1);

    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "p2p-2",
                transport: PhysicalTransport::DomesticP2p,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: client_g2.handshake_proof().unwrap(),
                observed_at_ms: 2_000,
                now_ms: 2_000,
            },
        )
        .unwrap();
    let cut2 = engine
        .cutover_to_candidate(HostMode::Normal, "p2p-2", &auth_ok_g2, 2_000)
        .unwrap();
    assert_eq!(cut2.previous_generation, 1);
    assert_eq!(cut2.new_generation, 2);

    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-stale-gen"),
            false,
            2_100,
        ),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-fresh-gen"),
            false,
            2_100,
        )
        .unwrap();
}

#[test]
fn criterion_07_device_revoked_tears_down_all_channels_while_transport_lost_preserves_work() {
    let mut rig = AcceptanceRig::new();
    let mut registry = rig.seed_device_registry(1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    let (mut client_t, mut server_t, auth_ok_t) = rig.perform_noise_ik_auth([0x61u8; 16], 1, 1_000);

    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-active",
            PhysicalTransport::SeoulRelay,
            &auth_ok_t,
            1_000,
        )
        .unwrap();
    let ticket = rig.issue_ticket(4, 9, 1_000);
    engine.store_resume_ticket(ticket, 1_000).unwrap();
    engine
        .commit_applied_cursor(1, EventStreamCursor::WsFromSeq(9), true)
        .unwrap();
    engine
        .set_channel_states(SessionChannelState {
            e2ee_open: true,
            ws_open: true,
            sse_open: true,
            live_surface_open: true,
        })
        .unwrap();

    let lost = engine.record_disconnect(DisconnectCause::TransportLost, 2_000);
    assert!(lost.preserve_device_trust);
    assert!(lost.preserve_server_work);
    assert!(!lost.call_disconnect_and_hold);
    assert!(!lost.call_af_abort);
    assert!(lost.fast_reconnect_allowed);
    assert!(!lost.resume_tickets_wiped);
    assert!(!lost.cursors_wiped);
    assert!(engine.has_resume_ticket());
    assert_eq!(engine.cursors().ws_from_seq(), Some(9));
    assert!(matches!(
        engine.session_state(),
        LogicalSessionState::Reconnecting { last_generation: 1 }
    ));

    let (resume_init, msg1) = engine
        .begin_resume_handshake(HostMode::Normal, &rig.device_noise, 3_000)
        .unwrap();
    assert!(!engine.is_authenticated_business_write_allowed());
    assert!(engine.is_0rtt_business_write_forbidden());
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-0rtt"),
            false,
            3_000,
        ),
        Err(ContinuityError::ZeroRttWriteForbidden(
            BusinessWriteKind::SendMessage
        ))
    ));

    let resp =
        NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    let (vresp, peer) = resp.read_msg1(&msg1, &rig.allowlist).unwrap();
    let (msg2, server_unauth, s_hash) = vresp
        .write_msg2([0x62u8; 16], 1, 3, RekeyPolicy::default())
        .unwrap();
    let (mut client_unauth, c_hash) = resume_init
        .read_msg2(&msg2, [0x62u8; 16], 1, 3, RekeyPolicy::default())
        .unwrap();
    assert_eq!(c_hash, s_hash);
    let resume_payload = engine
        .build_resume_payload(
            HostMode::Normal,
            &rig.device_identity,
            client_unauth.handshake_proof().unwrap(),
            4,
            9,
            3_000,
        )
        .unwrap();
    let resume_wire = client_unauth
        .encrypt_control_frame(
            RemoteFrameKind::Resume,
            &resume_payload.encode().unwrap(),
            3,
        )
        .unwrap();
    let (mut resumed_server, _, _) = server_unauth
        .complete_resume(
            &resume_wire,
            &rig.host_id,
            rig.host_key_epoch,
            &peer.device,
            &mut rig.issuer,
            3_000,
        )
        .unwrap();
    let next_ticket = rig.issue_ticket(4, 9, 3_000);
    let resume_ok = RemoteResumeOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        connection_generation: 2,
        acked_client_seq: 4,
        server_seq: 9,
        resync_required: false,
        next_ticket,
    };
    let resume_ok_wire = resumed_server
        .encrypt_frame(
            RemoteFrameKind::ResumeOk,
            0,
            0,
            &resume_ok.encode().unwrap(),
            3,
        )
        .unwrap();
    let (mut resumed_client, verified_resume_ok) = client_unauth
        .complete_initiator_resume_ok(
            &resume_ok_wire,
            &ResumeOkExpectation {
                host_id: &rig.host_id,
                host_key_epoch: rig.host_key_epoch,
                device_id: &rig.device_id,
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
            },
        )
        .unwrap();
    let resumed_cut = engine
        .complete_resume_cutover(
            HostMode::Normal,
            "relay-reconnected",
            PhysicalTransport::SeoulRelay,
            resumed_client.handshake_proof().unwrap(),
            &verified_resume_ok,
            3_000,
        )
        .unwrap();
    assert_eq!(resumed_cut.previous_generation, 1);
    assert_eq!(resumed_cut.new_generation, 2);

    let active_frame = client_t
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 1, b"before-revoke-active", 3)
        .unwrap();
    let resumed_frame = resumed_client
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 2, b"before-revoke-resumed", 3)
        .unwrap();

    let revoked = engine.record_disconnect_and_close(
        DisconnectCause::DeviceRevoked,
        4_000,
        &mut [&mut client_t, &mut resumed_client],
    );
    let revocation_event = registry
        .revoke_device_with(&rig.device_id, 4_000, |_| {
            server_t.close();
            resumed_server.close();
        })
        .unwrap();
    let new_epoch = rig.allowlist.revoke_device(&rig.device_id).unwrap();
    assert!(new_epoch > 1);
    assert_eq!(revocation_event.new_device_key_epoch, 2);
    assert!(!revoked.preserve_device_trust);
    assert!(!revoked.preserve_server_work);
    assert!(revoked.call_disconnect_and_hold);
    assert!(!revoked.call_af_abort);
    assert!(!revoked.fast_reconnect_allowed);
    assert!(revoked.resume_tickets_wiped);
    assert!(revoked.cursors_wiped);
    assert!(engine.channels().all_closed());
    assert!(!engine.has_resume_ticket());
    assert_eq!(engine.cursors().ws_from_seq(), None);
    assert_eq!(engine.session_state(), LogicalSessionState::Terminated);
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-after-revoke"),
            false,
            4_001,
        ),
        Err(ContinuityError::Secure(SecureError::DeviceRevoked))
    ));
    assert!(matches!(
        client_t.encrypt_frame(RemoteFrameKind::HttpOpen, 0, 3, b"after-revoke", 4),
        Err(SecureError::SessionClosed)
    ));
    assert!(matches!(
        resumed_client.encrypt_frame(RemoteFrameKind::HttpOpen, 0, 4, b"after-revoke", 4),
        Err(SecureError::SessionClosed)
    ));
    assert!(matches!(
        server_t.decrypt_frame(&active_frame),
        Err(SecureError::SessionClosed)
    ));
    assert!(matches!(
        resumed_server.decrypt_frame(&resumed_frame),
        Err(SecureError::SessionClosed)
    ));
    assert!(matches!(
        engine.begin_handshake(HostMode::Normal),
        Err(ContinuityError::Secure(SecureError::DeviceRevoked))
    ));
    assert!(matches!(
        engine.begin_resume_handshake(HostMode::Normal, &rig.device_noise, 4_100),
        Err(ContinuityError::Secure(SecureError::DeviceRevoked))
    ));
    assert!(client_t.handshake_proof().is_none());
    assert!(resumed_client.handshake_proof().is_none());
}

#[test]
fn criterion_08_unauthorized_project_not_exposed_and_cursor_resync_enforced() {
    let rig = AcceptanceRig::new();
    let (_, auth_ok) = rig.perform_noise_ik_proof([0x80u8; 16], 1, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &auth_ok,
            1_000,
        )
        .unwrap();

    assert!(matches!(
        engine.commit_applied_cursor_for_project(
            1,
            EventStreamCursor::WsFromSeq(10),
            "proj-forbidden",
            true,
        ),
        Err(ContinuityError::ProjectOutOfScope)
    ));
    assert_eq!(engine.cursors().ws_from_seq(), None);

    assert!(matches!(
        engine.commit_applied_cursor_for_project(
            1,
            EventStreamCursor::WsFromSeq(10),
            "proj-alpha",
            false,
        ),
        Err(ContinuityError::CursorNotApplied)
    ));
    assert_eq!(engine.cursors().ws_from_seq(), None);

    engine
        .commit_applied_cursor_for_project(1, EventStreamCursor::WsFromSeq(10), "proj-alpha", true)
        .unwrap();
    engine
        .commit_applied_cursor(
            1,
            EventStreamCursor::AgUi {
                run_seq: 3,
                global_seq: 42,
            },
            true,
        )
        .unwrap();
    engine
        .commit_applied_cursor(1, EventStreamCursor::Computer { global_seq: 77 }, true)
        .unwrap();

    let plan = engine.plan_replay(&RetentionWindow::default());
    assert!(!plan.resync_required);
    assert_eq!(plan.ws_from_seq, Some(10));
    assert_eq!(plan.ag_ui_last_event_id.as_deref(), Some("r:3,g:42"));
    assert_eq!(plan.computer_last_event_id.as_deref(), Some("g:77"));
    assert_eq!(
        AgUiCursor::parse_last_event_id("r:3,g:42").unwrap(),
        AgUiCursor {
            run_seq: 3,
            global_seq: 42
        }
    );
    assert_eq!(
        ComputerCursor::parse_last_event_id("g:77").unwrap(),
        ComputerCursor { global_seq: 77 }
    );

    let narrowed_resync = engine
        .apply_permission_change(CursorScope::new(
            2,
            RemoteRole::MobileReadonly,
            ["proj-alpha"],
        ))
        .unwrap();
    assert!(narrowed_resync);
    assert!(matches!(
        engine.cursors().filter_event_for_project("proj-beta"),
        Err(ContinuityError::ResyncRequired)
    ));
    let narrowed_plan = engine.plan_replay(&RetentionWindow::default());
    assert!(narrowed_plan.resync_required);
    assert!(
        narrowed_plan
            .resync_reasons
            .contains(&ResyncReason::PermissionScopeNarrowed)
    );
    assert_eq!(narrowed_plan.ws_from_seq, None);
    assert_eq!(narrowed_plan.ag_ui_last_event_id, None);
    assert_eq!(narrowed_plan.computer_last_event_id, None);

    engine
        .acknowledge_resync_snapshot(
            1,
            2,
            Some(100),
            Some(AgUiCursor {
                run_seq: 1,
                global_seq: 200,
            }),
            Some(ComputerCursor { global_seq: 300 }),
        )
        .unwrap();
    assert!(matches!(
        engine.cursors().filter_event_for_project("proj-beta"),
        Err(ContinuityError::ProjectOutOfScope)
    ));
    let expired_plan = engine.plan_replay(&RetentionWindow {
        ws_min_available_seq: Some(150),
        ag_ui_min_global_seq: Some(250),
        computer_min_global_seq: Some(350),
    });
    assert!(expired_plan.resync_required);
    assert!(
        expired_plan
            .resync_reasons
            .contains(&ResyncReason::WsRetentionExceeded)
    );
    assert!(
        expired_plan
            .resync_reasons
            .contains(&ResyncReason::AgUiRetentionExceeded)
    );
    assert!(
        expired_plan
            .resync_reasons
            .contains(&ResyncReason::ComputerRetentionExceeded)
    );
    assert!(matches!(
        engine.commit_applied_cursor(1, EventStreamCursor::WsFromSeq(151), true),
        Err(ContinuityError::ResyncRequired)
    ));
}

#[test]
fn criterion_09_remote_requests_never_gain_local_install_token_or_escalated_scope() {
    let rig = AcceptanceRig::new();
    let mut invites = QrInviteStore::new(
        rig.host_id.clone(),
        rig.host_key_epoch,
        rig.host_identity.public_key(),
        *rig.host_noise.public_key(),
        REMOTE_QR_INVITE_MAX_TTL_MS,
    )
    .unwrap();
    let invite = invites
        .issue_invite(1_000, REMOTE_QR_INVITE_MAX_TTL_MS, None)
        .unwrap();
    let mut registry =
        DeviceApprovalRegistry::new(rig.host_id.clone(), rig.host_key_epoch).unwrap();

    let web_id = IdentityKeypair::generate().unwrap();
    let web_noise = NoiseStaticKeypair::generate().unwrap();
    let web_req = build_enrollment_req(EnrollmentInput {
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_id: "dev-web-pwa",
        device_identity: &web_id,
        device_noise: &web_noise,
        protection: KeyProtectionLevel::WebNonExtractableSubtle,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: invite.invite_id.clone(),
            invite_secret: invite.invite_secret.clone(),
        },
    });
    for forbidden_grant in [
        HostEnrollmentGrant {
            permission_scope: "owner".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: true,
        },
        HostEnrollmentGrant {
            permission_scope: "owner".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: false,
        },
        HostEnrollmentGrant {
            permission_scope: "install_token".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: false,
        },
        HostEnrollmentGrant {
            permission_scope: "local_loopback".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: false,
        },
        HostEnrollmentGrant {
            permission_scope: "local:loopback".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: false,
        },
        HostEnrollmentGrant {
            permission_scope: "install:token".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: false,
        },
        HostEnrollmentGrant {
            permission_scope: "mobile:standard".to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: false,
        },
        HostEnrollmentGrant {
            permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            can_enroll_devices: true,
        },
    ] {
        assert!(matches!(
            registry.enroll_device(&web_req, Some(&mut invites), &forbidden_grant, 2_000, None),
            Err(SecureError::EnrollmentUnauthorized)
        ));
    }

    let hw_id = IdentityKeypair::generate().unwrap();
    let hw_noise = NoiseStaticKeypair::generate().unwrap();
    let hw_req = build_enrollment_req(EnrollmentInput {
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_id: "dev-hw-no-owner",
        device_identity: &hw_id,
        device_noise: &hw_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: invite.invite_id.clone(),
            invite_secret: invite.invite_secret.clone(),
        },
    });
    for forbidden_scope in ["owner", "install_token", "local_loopback", "localhost"] {
        assert!(matches!(
            registry.enroll_device(
                &hw_req,
                Some(&mut invites),
                &HostEnrollmentGrant {
                    permission_scope: forbidden_scope.to_owned(),
                    allowed_project_ids: vec!["proj-alpha".to_owned()],
                    project_scope_restricted: true,
                    can_enroll_devices: false,
                },
                2_000,
                None,
            ),
            Err(SecureError::EnrollmentUnauthorized)
        ));
    }

    let mut valid_auth = RemoteAuthPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: rig.host_id.clone(),
        host_key_epoch: rig.host_key_epoch,
        device_id: rig.device_id.clone(),
        device_key_epoch: 1,
        noise_handshake_hash: RedactedArray([0x11u8; 32]),
        connection_id: "conn-c9".to_owned(),
        session_generation: 1,
        challenge: RedactedArray([0x22u8; REMOTE_CHALLENGE_LEN]),
        expires_at_ms: 5_000,
        signature: RedactedBytes(vec![0u8; 64]),
    };
    let auth_tx = auth_signing_transcript(&valid_auth).unwrap();
    valid_auth.signature = RedactedBytes(rig.device_identity.sign(&auth_tx).unwrap().to_vec());
    let auth_json = valid_auth.encode().unwrap();
    assert!(RemoteAuthPayload::decode_and_validate(&auth_json).is_ok());
    let auth_text = std::str::from_utf8(&auth_json).unwrap();
    assert!(!auth_text.contains("installToken"));
    assert!(!auth_text.contains("localLoopback"));
    assert!(!auth_text.contains("\"owner\""));
    for injected in [
        "\"installToken\":\"local-secret\"",
        "\"localLoopback\":true",
        "\"role\":\"owner\"",
    ] {
        assert!(
            RemoteAuthPayload::decode_and_validate(&inject_json_field(&auth_json, injected))
                .is_err()
        );
    }

    let auth_ok = RemoteAuthOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: rig.host_id.clone(),
        host_key_epoch: rig.host_key_epoch,
        device_id: rig.device_id.clone(),
        device_key_epoch: 1,
        role: RemoteRole::MobileReadonly,
        allowed_project_ids: vec!["proj-alpha".to_owned()],
        project_scope_restricted: true,
        connection_generation: 1,
        server_seq: 0,
        resumption_ticket: None,
    };
    let auth_ok_json = auth_ok.encode().unwrap();
    assert!(RemoteAuthOkPayload::decode_and_validate(&auth_ok_json).is_ok());
    let auth_ok_owner = std::str::from_utf8(&auth_ok_json)
        .unwrap()
        .replace("\"mobile_readonly\"", "\"owner\"");
    assert!(RemoteAuthOkPayload::decode_and_validate(auth_ok_owner.as_bytes()).is_err());
    assert!(
        RemoteAuthOkPayload::decode_and_validate(&inject_json_field(
            &auth_ok_json,
            "\"installToken\":\"local-secret\""
        ))
        .is_err()
    );

    let soft_id = IdentityKeypair::generate().unwrap();
    let soft_noise = NoiseStaticKeypair::generate().unwrap();
    let soft_req = build_enrollment_req(EnrollmentInput {
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_id: "dev-unprotected-soft",
        device_identity: &soft_id,
        device_noise: &soft_noise,
        protection: KeyProtectionLevel::UnprotectedSoftware,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: invite.invite_id.clone(),
            invite_secret: invite.invite_secret.clone(),
        },
    });
    assert!(matches!(
        registry.enroll_device(
            &soft_req,
            Some(&mut invites),
            &HostEnrollmentGrant::default(),
            2_000,
            None,
        ),
        Err(SecureError::UnprotectedKeyRejected)
    ));

    let record = registry
        .enroll_device(
            &web_req,
            Some(&mut invites),
            &HostEnrollmentGrant {
                permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
                allowed_project_ids: vec!["proj-alpha".to_owned()],
                project_scope_restricted: true,
                can_enroll_devices: false,
            },
            2_000,
            None,
        )
        .unwrap();
    assert_eq!(record.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);
    assert!(!record.can_approve_enrollments);

    let approver_id = IdentityKeypair::generate().unwrap();
    let approver_noise = NoiseStaticKeypair::generate().unwrap();
    registry
        .seed_approved_device(af_protocol::ApprovedDeviceRecord {
            device_id: "dev-mobile-approver".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*approver_id.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*approver_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: "mobile:standard".to_owned(),
            can_approve_enrollments: true,
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            approved_by: "qr:owner-seed".to_owned(),
            approved_at_ms: 1_000,
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();
    let child_id = IdentityKeypair::generate().unwrap();
    let child_noise = NoiseStaticKeypair::generate().unwrap();
    let mut child_req = build_enrollment_req(EnrollmentInput {
        host_id: &rig.host_id,
        host_key_epoch: rig.host_key_epoch,
        device_id: "dev-child-escalate",
        device_identity: &child_id,
        device_noise: &child_noise,
        protection: KeyProtectionLevel::HardwareStrongBoxTee,
        issued_at_ms: 2_500,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "dev-mobile-approver".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0u8; 64]),
        },
    });
    let approve_tx =
        device_enrollment_approval_transcript(&child_req, "dev-mobile-approver", 1, None).unwrap();
    child_req.approval = DeviceEnrollmentApproval::ApprovedDevice {
        approver_device_id: "dev-mobile-approver".to_owned(),
        approver_key_epoch: 1,
        approver_signature: RedactedBytes(approver_id.sign(&approve_tx).unwrap().to_vec()),
    };
    assert!(matches!(
        registry.enroll_device(
            &child_req,
            None,
            &HostEnrollmentGrant {
                permission_scope: "owner".to_owned(),
                allowed_project_ids: vec!["proj-alpha".to_owned()],
                project_scope_restricted: true,
                can_enroll_devices: false,
            },
            2_500,
            None,
        ),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    assert!(matches!(
        registry.enroll_device(
            &child_req,
            None,
            &HostEnrollmentGrant {
                permission_scope: "mobile:standard".to_owned(),
                allowed_project_ids: vec!["proj-secret".to_owned()],
                project_scope_restricted: true,
                can_enroll_devices: false,
            },
            2_500,
            None,
        ),
        Err(SecureError::EnrollmentUnauthorized)
    ));

    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    let ticket = rig.issue_ticket(1, 1, 1_000);
    let mut escalated = ticket;
    escalated.role = RemoteRole::DesktopAttach;
    assert!(matches!(
        engine.store_resume_ticket(escalated, 1_000),
        Err(ContinuityError::Secure(SecureError::TicketMismatch("role")))
    ));
}

#[test]
fn criterion_10_negotiation_failure_never_falls_back_to_plaintext_or_0rtt() {
    let rig = AcceptanceRig::new();
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine.begin_handshake(HostMode::Normal).unwrap();

    let all_writes = [
        BusinessWriteKind::SendMessage,
        BusinessWriteKind::RunAgent,
        BusinessWriteKind::Approve,
        BusinessWriteKind::GitCommit,
        BusinessWriteKind::GitPush,
        BusinessWriteKind::Abort,
        BusinessWriteKind::ChangeSettings,
        BusinessWriteKind::EnrollOrRevokeDevice,
    ];
    for kind in all_writes {
        assert!(matches!(
            engine.authorize_business_write(kind, 1, Some("msg-0rtt"), false, 1_000),
            Err(ContinuityError::ZeroRttWriteForbidden(found)) if found == kind
        ));
    }

    let responder =
        NoiseResponder::new(&rig.host_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    assert!(matches!(
        responder.read_msg1(b"corrupted-handshake", &rig.allowlist),
        Err(SecureError::HandshakeFailed)
    ));
    engine.fail_closed_on_negotiation_error();
    assert_eq!(engine.session_state(), LogicalSessionState::Disconnected);
    assert!(!engine.is_authenticated_business_write_allowed());
    assert!(engine.is_0rtt_business_write_forbidden());
    assert!(engine.channels().all_closed());
}

#[test]
fn criterion_11_quarantine_and_adopting_modes_block_remote_connections() {
    let rig = AcceptanceRig::new();
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    for blocked in [HostMode::Quarantine, HostMode::Adopting, HostMode::BootHold] {
        assert!(matches!(
            engine.begin_handshake(blocked),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }
    engine.begin_handshake(HostMode::Normal).unwrap();
    assert_eq!(engine.session_state(), LogicalSessionState::Handshaking);
}

#[test]
fn criterion_12_compromised_gcp_pm_cannot_exceed_owner_approved_plan() {
    let owner_key = IdentityKeypair::generate().unwrap();
    let pm_key = IdentityKeypair::generate().unwrap();
    let attacker_key = IdentityKeypair::generate().unwrap();
    let plan_sha = sha256_hex(0xaa);
    let commit_sha = commit_hex(0xbb);

    let sign_plan = |p: &mut OwnerApprovedPlan, key: &IdentityKeypair| {
        let tx = owner_approved_plan_signing_transcript(p).unwrap();
        p.signature = RedactedBytes(key.sign(&tx).unwrap().to_vec());
    };
    let sign_lease = |l: &mut WorkerTaskLease, key: &IdentityKeypair| {
        let tx = worker_task_lease_signing_transcript(l).unwrap();
        l.pm_host_signature = RedactedBytes(key.sign(&tx).unwrap().to_vec());
    };

    let mut plan = OwnerApprovedPlan {
        plan_id: "plan-hybrid-1".to_owned(),
        project_id: "proj-alpha".to_owned(),
        plan_sha: plan_sha.clone(),
        estop_epoch: 1,
        allowed_executors: vec![FixedMacExecutor::MacosGpuiTest],
        allowed_commit_sha: commit_sha.clone(),
        owner_device_id: "dev-iphone-owner".to_owned(),
        owner_key_epoch: 1,
        issued_at_ms: 1_000,
        expires_at_ms: 60_000,
        signature: RedactedBytes(vec![0u8; 64]),
    };
    sign_plan(&mut plan, &owner_key);

    let mut valid_lease = WorkerTaskLease {
        lease_id: "lease-valid-1".to_owned(),
        coordinator_host_id: "gcp-afdesk-vm".to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: "mac-worker-1".to_owned(),
        request_id: "req-valid-1".to_owned(),
        platform: "macos".to_owned(),
        attempt: 1,
        plan_id: plan.plan_id.clone(),
        plan_sha: plan_sha.clone(),
        slice_id: "slice-1".to_owned(),
        executor: FixedMacExecutor::MacosGpuiTest,
        commit_sha: commit_sha.clone(),
        bundle_sha256: sha256_hex(0xcc),
        bundle_max_bytes: 1024,
        issued_at_ms: 1_500,
        expires_at_ms: 30_000,
        pm_host_signature: RedactedBytes(vec![0u8; 64]),
    };
    sign_lease(&mut valid_lease, &pm_key);

    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &valid_lease,
            "proj-alpha",
            1,
            2_000,
        ),
        Ok(())
    );
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &valid_lease,
            "proj-other",
            1,
            2_000,
        ),
        Err(DualSignatureError::ProjectMismatch)
    );
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &valid_lease,
            "proj-alpha",
            2,
            2_000,
        ),
        Err(DualSignatureError::EstopEpochMismatch)
    );
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &owner_key.public_key(),
            &plan,
            &valid_lease,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::OwnerEqualsPm)
    );
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &attacker_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &valid_lease,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::PlanSignatureInvalid)
    );
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &attacker_key.public_key(),
            &plan,
            &valid_lease,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::LeaseSignatureInvalid)
    );

    let mut wrong_exec = valid_lease.clone();
    wrong_exec.executor = FixedMacExecutor::IosSimulatorBuild;
    sign_lease(&mut wrong_exec, &pm_key);
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &wrong_exec,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::ExecutorNotApproved)
    );

    let mut wrong_commit = valid_lease.clone();
    wrong_commit.commit_sha = commit_hex(0xdd);
    sign_lease(&mut wrong_commit, &pm_key);
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &wrong_commit,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::CommitShaMismatch)
    );

    let mut wrong_plan_sha = valid_lease.clone();
    wrong_plan_sha.plan_sha = sha256_hex(0xee);
    sign_lease(&mut wrong_plan_sha, &pm_key);
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &wrong_plan_sha,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::PlanShaMismatch)
    );

    let mut longer_lease = valid_lease.clone();
    longer_lease.expires_at_ms = 60_001;
    sign_lease(&mut longer_lease, &pm_key);
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &longer_lease,
            "proj-alpha",
            1,
            2_000,
        ),
        Err(DualSignatureError::LeaseExceedsPlanExpiry)
    );
    assert_eq!(
        verify_dual_signed_plan_and_lease(
            &owner_key.public_key(),
            &pm_key.public_key(),
            &plan,
            &valid_lease,
            "proj-alpha",
            1,
            60_000,
        ),
        Err(DualSignatureError::PlanOrLeaseInvalid)
    );
}

#[test]
fn criterion_13_cloud_sandbox_and_qa_node_role_keys_are_isolated() {
    let mac_worker_key = IdentityKeypair::generate().unwrap();
    let mac_qa_key = IdentityKeypair::generate().unwrap();
    let mac_surface_key = IdentityKeypair::generate().unwrap();
    let cloud_sandbox_key = IdentityKeypair::generate().unwrap();

    let mac_worker_pub = mac_worker_key.public_key();
    let mac_qa_pub = mac_qa_key.public_key();
    let mac_surface_pub = mac_surface_key.public_key();
    let cloud_sandbox_pub = cloud_sandbox_key.public_key();

    let role_keys = [
        (
            WorkerNodeRole::MacWorker,
            mac_worker_pub.as_bytes().as_slice(),
        ),
        (WorkerNodeRole::MacQaNode, mac_qa_pub.as_bytes().as_slice()),
        (
            WorkerNodeRole::MacSurface,
            mac_surface_pub.as_bytes().as_slice(),
        ),
        (
            WorkerNodeRole::CloudSandbox,
            cloud_sandbox_pub.as_bytes().as_slice(),
        ),
    ];
    let mut namespaces = std::collections::BTreeSet::new();
    for (role, key) in role_keys {
        let ns = role.select_role_key_namespace();
        assert!(namespaces.insert(ns));
        assert_eq!(
            enforce_role_key_isolation(role, ns, &role_keys, key),
            Ok(())
        );
    }
    assert!(matches!(
        enforce_role_key_isolation(
            WorkerNodeRole::MacQaNode,
            WorkerNodeRole::MacWorker.select_role_key_namespace(),
            &role_keys,
            mac_qa_key.public_key().as_bytes().as_slice(),
        ),
        Err(HybridWorkerError::RoleKeyNamespaceMismatch {
            role: WorkerNodeRole::MacQaNode,
            ..
        })
    ));
    assert!(matches!(
        enforce_role_key_isolation(
            WorkerNodeRole::MacQaNode,
            WorkerNodeRole::MacQaNode.select_role_key_namespace(),
            &role_keys,
            mac_worker_key.public_key().as_bytes().as_slice(),
        ),
        Err(HybridWorkerError::CrossRoleKeyReuse {
            expected: WorkerNodeRole::MacQaNode,
            actual: WorkerNodeRole::MacWorker,
        })
    ));
    assert!(matches!(
        enforce_role_key_isolation(
            WorkerNodeRole::CloudSandbox,
            WorkerNodeRole::CloudSandbox.select_role_key_namespace(),
            &role_keys,
            mac_worker_key.public_key().as_bytes().as_slice(),
        ),
        Err(HybridWorkerError::CrossRoleKeyReuse {
            expected: WorkerNodeRole::CloudSandbox,
            actual: WorkerNodeRole::MacWorker,
        })
    ));

    let roles = [
        WorkerNodeRole::MacWorker,
        WorkerNodeRole::MacQaNode,
        WorkerNodeRole::MacSurface,
        WorkerNodeRole::CloudSandbox,
    ];
    for role in roles {
        for &executor in FixedMacExecutor::ALL {
            let expected = match role {
                WorkerNodeRole::MacWorker => executor.is_worker_build_or_test_executor(),
                WorkerNodeRole::MacQaNode => executor.is_qa_executor(),
                WorkerNodeRole::MacSurface | WorkerNodeRole::CloudSandbox => false,
            };
            assert_eq!(role.allows_executor(executor), expected);
            let mut caps = SignedWorkerCapabilities {
                worker_node_id: format!("node-{}", role.as_str().replace('_', "-")),
                host_key_epoch: 1,
                role,
                capabilities: vec![WorkerCapabilityTag::Macos],
                allowed_executors: vec![executor],
                issued_at_ms: 1_000,
                expires_at_ms: 60_000,
                signature: RedactedBytes(vec![0u8; 64]),
            };
            let tx = worker_capabilities_signing_transcript(&caps).unwrap();
            let signer = if role == WorkerNodeRole::MacQaNode {
                &mac_qa_key
            } else {
                &mac_worker_key
            };
            caps.signature = RedactedBytes(signer.sign(&tx).unwrap().to_vec());
            assert_eq!(caps.validate(2_000).is_ok(), expected);
        }
    }

    let mut qa_caps = SignedWorkerCapabilities {
        worker_node_id: "mac-qa-1".to_owned(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![
            WorkerCapabilityTag::Macos,
            WorkerCapabilityTag::IosSimulator,
        ],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: 1_000,
        expires_at_ms: 60_000,
        signature: RedactedBytes(vec![0u8; 64]),
    };
    let qa_tx = worker_capabilities_signing_transcript(&qa_caps).unwrap();
    qa_caps.signature = RedactedBytes(mac_worker_key.sign(&qa_tx).unwrap().to_vec());
    qa_caps.validate(2_000).unwrap();
    assert!(matches!(
        mac_qa_key
            .public_key()
            .verify(&qa_tx, qa_caps.signature.as_slice()),
        Err(SecureError::SignatureInvalid)
    ));
}

#[test]
fn criterion_14_tampered_git_bundle_and_evidence_rejected() {
    let signer = IdentityKeypair::generate().unwrap();
    let mut manifest = SignedGitBundleManifest {
        bundle_sha256: sha256_hex(0x11),
        size_bytes: 4096,
        commit_sha: commit_hex(0x22),
        allowed_path_prefixes: vec!["server-rs/crates".to_owned()],
        lease_id: "lease-1".to_owned(),
        plan_sha: sha256_hex(0x33),
        signature: RedactedBytes(vec![0u8; 64]),
    };
    let tx = git_bundle_manifest_signing_transcript(&manifest).unwrap();
    manifest.signature = RedactedBytes(signer.sign(&tx).unwrap().to_vec());
    manifest.validate().unwrap();

    let mut tampered = manifest;
    tampered.bundle_sha256 = sha256_hex(0xff);
    let tampered_tx = git_bundle_manifest_signing_transcript(&tampered).unwrap();
    assert!(matches!(
        signer
            .public_key()
            .verify(&tampered_tx, tampered.signature.as_slice()),
        Err(SecureError::SignatureInvalid)
    ));

    let bad_path_header = ChunkedEvidenceHeader {
        upload_id: "up-1".to_owned(),
        lease_id: "lease-1".to_owned(),
        coordinator_host_id: "host-seoul-primary".to_owned(),
        auth_session_id: "auth-1".to_owned(),
        node_id: "mac-qa-1".to_owned(),
        artifact_rel_path: "../etc/passwd".to_owned(),
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: 128,
        total_file_bytes: 128,
        file_sha256: sha256_hex(0x44),
        chunk_sha256: sha256_hex(0x55),
    };
    assert!(bad_path_header.validate().is_err());
    let oversized_header = ChunkedEvidenceHeader {
        artifact_rel_path: "evidence/screen.png".to_owned(),
        total_file_bytes: HYBRID_EVIDENCE_MAX_FILE_BYTES + 1,
        ..bad_path_header
    };
    assert!(oversized_header.validate().is_err());

    let evidence_body = b"authentic-qa-screenshot-payload";
    let expected_digest = {
        let digest = ring::digest::digest(&ring::digest::SHA256, evidence_body);
        digest
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let valid_evidence_header = ChunkedEvidenceHeader {
        upload_id: "up-body".to_owned(),
        lease_id: "lease-1".to_owned(),
        coordinator_host_id: "host-seoul-primary".to_owned(),
        auth_session_id: "auth-1".to_owned(),
        node_id: "mac-qa-1".to_owned(),
        artifact_rel_path: "evidence/screen.png".to_owned(),
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: evidence_body.len() as u32,
        total_file_bytes: evidence_body.len() as u64,
        file_sha256: expected_digest.clone(),
        chunk_sha256: expected_digest,
    };
    assert_eq!(
        verify_evidence_chunk_integrity(&valid_evidence_header, evidence_body),
        Ok(())
    );
    let mut tampered_body = evidence_body.to_vec();
    tampered_body[0] ^= 0x01;
    assert_eq!(
        verify_evidence_chunk_integrity(&valid_evidence_header, &tampered_body),
        Err(EvidenceIntegrityError::ChunkDigestMismatch)
    );
    let mut truncated_body = evidence_body.to_vec();
    truncated_body.pop();
    assert_eq!(
        verify_evidence_chunk_integrity(&valid_evidence_header, &truncated_body),
        Err(EvidenceIntegrityError::ChunkLengthMismatch)
    );

    assert_eq!(
        enforce_qa_worker_isolation(&QaWorkerIdentityPosture {
            dedicated_account: true,
            has_personal_ssh_keys: false,
            has_signing_identities: false,
        }),
        Ok(())
    );
    assert_eq!(
        enforce_qa_worker_isolation(&QaWorkerIdentityPosture {
            dedicated_account: false,
            has_personal_ssh_keys: false,
            has_signing_identities: false,
        }),
        Err(QaWorkerPostureError::SharedAccountForbidden)
    );
    assert_eq!(
        enforce_qa_worker_isolation(&QaWorkerIdentityPosture {
            dedicated_account: true,
            has_personal_ssh_keys: true,
            has_signing_identities: false,
        }),
        Err(QaWorkerPostureError::PersonalSshKeysForbidden)
    );
    assert_eq!(
        enforce_qa_worker_isolation(&QaWorkerIdentityPosture {
            dedicated_account: true,
            has_personal_ssh_keys: false,
            has_signing_identities: true,
        }),
        Err(QaWorkerPostureError::SigningIdentitiesForbidden)
    );

    assert!(HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES <= HYBRID_EVIDENCE_MAX_FILE_BYTES as usize);
    const { assert!(HYBRID_EVIDENCE_MAX_JOB_BYTES < HYBRID_EVIDENCE_MAX_TOTAL_BYTES) };
    const { assert!(HYBRID_EVIDENCE_MIN_FREE_BYTES < HYBRID_EVIDENCE_MAX_TOTAL_BYTES) };
}

#[test]
fn criterion_15_qa_pass_never_creates_run_done() {
    const { assert!(!HYBRID_QA_IS_AF_RUN_DONE) };
    assert_eq!(HYBRID_PROTOCOL_VERSION, 1);

    let qa_caps = SignedWorkerCapabilities {
        worker_node_id: "mac-qa-1".to_owned(),
        host_key_epoch: 1,
        role: WorkerNodeRole::MacQaNode,
        capabilities: vec![WorkerCapabilityTag::IosSimulator],
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        issued_at_ms: 1_000,
        expires_at_ms: 60_000,
        signature: RedactedBytes(vec![0u8; 64]),
    };
    let caps_json = qa_caps.encode_json().unwrap();
    assert!(SignedWorkerCapabilities::decode_json(&caps_json).is_ok());
    assert!(
        SignedWorkerCapabilities::decode_json(&inject_json_field(
            &caps_json,
            "\"isAfRunDone\":true"
        ))
        .is_err()
    );
    assert!(
        SignedWorkerCapabilities::decode_json(&inject_json_field(
            &caps_json,
            "\"is_af_run_done\":true"
        ))
        .is_err()
    );

    let evidence = ChunkedEvidenceHeader {
        upload_id: "up-qa-1".to_owned(),
        lease_id: "lease-qa-1".to_owned(),
        coordinator_host_id: "gcp-pm-1".to_owned(),
        auth_session_id: "sess-qa-1".to_owned(),
        node_id: "mac-qa-1".to_owned(),
        artifact_rel_path: "evidence/pass.png".to_owned(),
        chunk_index: 0,
        total_chunks: 1,
        chunk_bytes: 128,
        total_file_bytes: 128,
        file_sha256: sha256_hex(0x12),
        chunk_sha256: sha256_hex(0x34),
    };
    let evidence_json = evidence.encode_json().unwrap();
    assert!(ChunkedEvidenceHeader::decode_json(&evidence_json).is_ok());
    assert!(
        ChunkedEvidenceHeader::decode_json(&inject_json_field(
            &evidence_json,
            "\"isAfRunDone\":true"
        ))
        .is_err()
    );

    let lease = WorkerTaskLease {
        lease_id: "lease-qa-1".to_owned(),
        coordinator_host_id: "gcp-pm-1".to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: "mac-qa-1".to_owned(),
        request_id: "req-qa-1".to_owned(),
        platform: "ios".to_owned(),
        attempt: 1,
        plan_id: "plan-1".to_owned(),
        plan_sha: sha256_hex(0xaa),
        slice_id: "slice-1".to_owned(),
        executor: FixedMacExecutor::IosSimulatorQa,
        commit_sha: commit_hex(0xbb),
        bundle_sha256: sha256_hex(0xcc),
        bundle_max_bytes: 4096,
        issued_at_ms: 1_000,
        expires_at_ms: 60_000,
        pm_host_signature: RedactedBytes(vec![0u8; 64]),
    };
    let lease_json = lease.encode_json().unwrap();
    assert!(WorkerTaskLease::decode_json(&lease_json).is_ok());
    assert!(
        WorkerTaskLease::decode_json(&inject_json_field(&lease_json, "\"isAfRunDone\":true"))
            .is_err()
    );

    let plan = OwnerApprovedPlan {
        plan_id: "plan-1".to_owned(),
        project_id: "proj-alpha".to_owned(),
        plan_sha: sha256_hex(0xaa),
        estop_epoch: 1,
        allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
        allowed_commit_sha: commit_hex(0xbb),
        owner_device_id: "dev-iphone-owner".to_owned(),
        owner_key_epoch: 1,
        issued_at_ms: 1_000,
        expires_at_ms: 60_000,
        signature: RedactedBytes(vec![0u8; 64]),
    };
    let plan_json = plan.encode_json().unwrap();
    assert!(OwnerApprovedPlan::decode_json(&plan_json).is_ok());
    assert!(
        OwnerApprovedPlan::decode_json(&inject_json_field(&plan_json, "\"isAfRunDone\":true"))
            .is_err()
    );

    let shell_caps_json = br#"{"workerNodeId":"mac-qa-1","hostKeyEpoch":1,"role":"mac_qa_node","capabilities":["ios_simulator"],"allowedExecutors":["sh -c id"],"issuedAtMs":1000,"expiresAtMs":60000,"signature":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]}"#;
    assert!(SignedWorkerCapabilities::decode_json(shell_caps_json).is_err());

    let ev_sha = sha256_hex(0xab);
    let valid_qa_completion = format!(
        r#"{{"leaseId":"lease-qa-1","nodeId":"mac-qa-1","executor":"ios.simulator.qa","passed":true,"isAfRunDone":false,"evidenceSha256":"{ev_sha}"}}"#
    );
    let parsed = parse_qa_completion_payload_strict(&valid_qa_completion).unwrap();
    assert!(parsed.passed);
    assert!(!parsed.is_af_run_done);

    let forged_run_done = format!(
        r#"{{"leaseId":"lease-qa-1","nodeId":"mac-qa-1","executor":"ios.simulator.qa","passed":true,"isAfRunDone":true,"evidenceSha256":"{ev_sha}"}}"#
    );
    assert_eq!(
        parse_qa_completion_payload_strict(&forged_run_done),
        Err(HybridWorkerError::QaRunDoneForbidden)
    );
    let non_qa_exec = format!(
        r#"{{"leaseId":"lease-qa-1","nodeId":"mac-qa-1","executor":"macos.gpui.build","passed":true,"isAfRunDone":false,"evidenceSha256":"{ev_sha}"}}"#
    );
    assert!(matches!(
        parse_qa_completion_payload_strict(&non_qa_exec),
        Err(HybridWorkerError::ExecutorNotAllowedForRole { .. })
    ));
    let unknown_field = format!(
        r#"{{"leaseId":"lease-qa-1","nodeId":"mac-qa-1","executor":"ios.simulator.qa","passed":true,"isAfRunDone":false,"is_af_run_done":true,"evidenceSha256":"{ev_sha}"}}"#
    );
    assert!(parse_qa_completion_payload_strict(&unknown_field).is_err());
}

#[test]
fn r2_make_before_break_lan_dwell_and_rekey_thresholds() {
    let rig = AcceptanceRig::new();
    let policy = ContinuityPolicy::default();
    assert_eq!(
        policy.lan_stability_dwell_ms,
        DEFAULT_LAN_STABILITY_DWELL_MS
    );
    assert_eq!(policy.rekey_after_ms, CONTINUITY_REKEY_AFTER_MS);
    assert_eq!(policy.rekey_after_bytes, CONTINUITY_REKEY_AFTER_BYTES);

    let (_, auth_ok0) = rig.perform_noise_ik_proof([0x71u8; 16], 1, 10_000);
    let (proof1, auth_ok1) = rig.perform_noise_ik_proof([0x72u8; 16], 2, 11_000);
    let (_, auth_ok2) =
        rig.perform_noise_ik_proof([0x73u8; 16], 3, 13_000 + CONTINUITY_REKEY_AFTER_MS);
    let (_, auth_ok3) = rig.perform_noise_ik_proof([0x74u8; 16], 4, 2_000_000);

    let mut engine = rig.new_engine(policy, 10_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-0",
            PhysicalTransport::SeoulRelay,
            &auth_ok0,
            10_000,
        )
        .unwrap();

    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "lan-1",
                transport: PhysicalTransport::LanDirect,
                claimed_ssid: Some("Office-WiFi"),
                device_key_epoch: 1,
                handshake_proof: proof1.handshake_proof().unwrap(),
                observed_at_ms: 11_000,
                now_ms: 11_000,
            },
        )
        .unwrap();
    assert!(
        !engine
            .is_candidate_ready_for_cutover("lan-1", 12_999)
            .unwrap()
    );
    assert!(matches!(
        engine.cutover_to_candidate(HostMode::Normal, "lan-1", &auth_ok1, 12_999),
        Err(ContinuityError::LanDwellNotElapsed {
            elapsed_ms: 1_999,
            required_ms: 2_000,
        })
    ));
    assert_eq!(
        engine.active_transport(),
        Some(PhysicalTransport::SeoulRelay)
    );
    assert_eq!(engine.active_generation(), 1);

    assert!(
        engine
            .is_candidate_ready_for_cutover("lan-1", 13_000)
            .unwrap()
    );
    assert_eq!(engine.select_best_ready_path(13_000), Some("lan-1"));
    let cut = engine
        .cutover_to_candidate(HostMode::Normal, "lan-1", &auth_ok1, 13_000)
        .unwrap();
    assert_eq!(cut.previous_transport, Some(PhysicalTransport::SeoulRelay));
    assert_eq!(cut.new_transport, PhysicalTransport::LanDirect);
    assert_eq!(cut.new_generation, 2);

    assert_eq!(
        engine.check_rekey_required(13_000 + CONTINUITY_REKEY_AFTER_MS - 1),
        None
    );
    let age_rekey = engine.check_rekey_required(13_000 + CONTINUITY_REKEY_AFTER_MS);
    assert_eq!(
        age_rekey,
        Some(RekeyReason::MaxAgeElapsed {
            elapsed_ms: CONTINUITY_REKEY_AFTER_MS,
            limit_ms: CONTINUITY_REKEY_AFTER_MS,
        })
    );
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-rekey-age"),
            false,
            13_000 + CONTINUITY_REKEY_AFTER_MS,
        ),
        Err(ContinuityError::RekeyRequired(
            RekeyReason::MaxAgeElapsed { .. }
        ))
    ));
    assert!(matches!(
        engine.complete_rekey(&auth_ok1, 13_000 + CONTINUITY_REKEY_AFTER_MS),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    engine
        .complete_rekey(&auth_ok2, 13_000 + CONTINUITY_REKEY_AFTER_MS)
        .unwrap();
    assert_eq!(engine.active_generation(), 3);
    assert_eq!(
        engine.session_state(),
        LogicalSessionState::Active { generation: 3 }
    );
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-stale-gen-2"),
            false,
            13_000 + CONTINUITY_REKEY_AFTER_MS,
        ),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            3,
            Some("msg-rekey-gen-3"),
            false,
            13_000 + CONTINUITY_REKEY_AFTER_MS,
        )
        .unwrap();

    let send_rekey = engine.record_bytes_sent(
        CONTINUITY_REKEY_AFTER_BYTES,
        13_000 + CONTINUITY_REKEY_AFTER_MS,
    );
    assert_eq!(
        send_rekey,
        Some(RekeyReason::SendBytesLimit {
            bytes: CONTINUITY_REKEY_AFTER_BYTES,
            limit_bytes: CONTINUITY_REKEY_AFTER_BYTES,
        })
    );
    engine.complete_rekey(&auth_ok3, 2_000_000).unwrap();
    assert_eq!(engine.active_generation(), 4);
    assert_eq!(
        engine.session_state(),
        LogicalSessionState::Active { generation: 4 }
    );
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            3,
            Some("msg-stale-gen-3"),
            false,
            2_000_000,
        ),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    let recv_rekey = engine.record_bytes_received(CONTINUITY_REKEY_AFTER_BYTES, 2_000_001);
    assert_eq!(
        recv_rekey,
        Some(RekeyReason::RecvBytesLimit {
            bytes: CONTINUITY_REKEY_AFTER_BYTES,
            limit_bytes: CONTINUITY_REKEY_AFTER_BYTES,
        })
    );
}

#[test]
fn r2_auto_retry_guard_and_class_b_kill_switch_preserve_class_a() {
    assert!(is_class_b_disabled_values(Some("1"), None));
    assert!(is_class_b_disabled_values(None, Some("1")));
    assert!(!is_class_b_disabled_values(Some("0"), Some("")));

    let rig = AcceptanceRig::new();
    let (p2p_proof, p2p_auth_ok) = rig.perform_noise_ik_proof([0x82u8; 16], 2, 1_000);
    let (relay_proof, relay_auth_ok) = rig.perform_noise_ik_proof([0x83u8; 16], 1, 1_000);
    let mut engine = rig.new_engine(
        ContinuityPolicy::default().with_class_b_disabled(true),
        1_000,
    );
    assert!(matches!(
        engine.register_lan_discovery_hint("192.168.0.10:4317".to_owned()),
        Err(ContinuityError::ClassBDisabled("lan_discovery"))
    ));

    let rogue_identity = IdentityKeypair::generate().unwrap();
    let rogue_noise = NoiseStaticKeypair::generate().unwrap();
    let rogue_pin = HostPin::new(
        rig.host_id.clone(),
        rig.host_key_epoch,
        rogue_identity.public_key(),
        *rogue_noise.public_key(),
    )
    .unwrap();
    let mut r_init = NoiseInitiator::new(&rig.device_noise, rogue_pin).unwrap();
    let r_msg1 = r_init.write_msg1().unwrap();
    let r_resp =
        NoiseResponder::new(&rogue_noise, rig.host_id.clone(), rig.host_key_epoch).unwrap();
    let (r_vresp, _) = r_resp.read_msg1(&r_msg1, &rig.allowlist).unwrap();
    let (r_msg2, _, _) = r_vresp
        .write_msg2([0x81u8; 16], 1, 1, RekeyPolicy::default())
        .unwrap();
    let (r_unauth, _) = r_init
        .read_msg2(&r_msg2, [0x81u8; 16], 1, 1, RekeyPolicy::default())
        .unwrap();
    assert!(matches!(
        engine.stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "lan-rogue-under-boff",
                transport: PhysicalTransport::LanDirect,
                claimed_ssid: Some("Home-WiFi"),
                device_key_epoch: 1,
                handshake_proof: r_unauth.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        ),
        Err(ContinuityError::Secure(SecureError::HostKeyMismatch))
    ));

    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "p2p-disabled",
                transport: PhysicalTransport::DomesticP2p,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: p2p_proof.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-only",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: relay_proof.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    assert_eq!(engine.select_best_ready_path(5_000), Some("relay-only"));
    assert!(matches!(
        engine.activate_initial_connection(
            HostMode::Normal,
            "p2p-disabled",
            PhysicalTransport::DomesticP2p,
            &p2p_auth_ok,
            5_000,
        ),
        Err(ContinuityError::ClassBDisabled("p2p_preference"))
    ));
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-only",
            PhysicalTransport::SeoulRelay,
            &relay_auth_ok,
            5_000,
        )
        .unwrap();
    assert!(matches!(
        engine.cutover_to_candidate(HostMode::Normal, "p2p-disabled", &p2p_auth_ok, 5_000),
        Err(ContinuityError::ClassBDisabled("p2p_preference"))
    ));

    for non_idem_kind in [
        BusinessWriteKind::GitPush,
        BusinessWriteKind::GitCommit,
        BusinessWriteKind::RunAgent,
        BusinessWriteKind::Approve,
        BusinessWriteKind::Abort,
        BusinessWriteKind::ChangeSettings,
        BusinessWriteKind::EnrollOrRevokeDevice,
    ] {
        assert!(matches!(
            engine.authorize_business_write(non_idem_kind, 1, Some("valid-id-123"), true, 5_100,),
            Err(ContinuityError::NonIdempotentRetryForbidden)
        ));
        assert!(matches!(
            engine.register_first_attempt(non_idem_kind, "valid-id-123"),
            Err(ContinuityError::NonIdempotentRetryForbidden)
        ));
    }

    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("   "),
            true,
            5_100,
        ),
        Err(ContinuityError::NonIdempotentRetryForbidden)
    ));
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("cmsg-unregistered"),
            true,
            5_100,
        ),
        Err(ContinuityError::NonIdempotentRetryForbidden)
    ));
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("cmsg-idem-001"),
            false,
            5_100,
        )
        .unwrap();
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("cmsg-idem-001"),
            false,
            5_100,
        ),
        Err(ContinuityError::NonIdempotentRetryForbidden)
    ));
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("cmsg-idem-001"),
            true,
            5_100,
        )
        .unwrap();
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            0,
            Some("cmsg-idem-001"),
            true,
            5_100,
        ),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    assert!(
        engine
            .register_first_attempt(BusinessWriteKind::SendMessage, "cmsg-first-1")
            .unwrap()
    );
    assert!(
        !engine
            .register_first_attempt(BusinessWriteKind::SendMessage, "cmsg-first-1")
            .unwrap()
    );

    let user_abort = engine.record_disconnect(DisconnectCause::UserAbort, 6_000);
    assert!(user_abort.preserve_device_trust);
    assert!(!user_abort.preserve_server_work);
    assert!(!user_abort.call_disconnect_and_hold);
    assert!(user_abort.call_af_abort);
    assert!(!user_abort.fast_reconnect_allowed);
    assert!(user_abort.resume_tickets_wiped);
    assert_eq!(engine.session_state(), LogicalSessionState::Aborted);
}

#[test]
fn r2_host_mode_blocked_on_all_activation_candidate_and_resume_paths() {
    let mut rig = AcceptanceRig::new();
    let (_, auth_ok0) = rig.perform_noise_ik_proof([0x90u8; 16], 1, 1_000);
    let (proof1, auth_ok1) = rig.perform_noise_ik_proof([0x91u8; 16], 2, 1_000);
    let (proof2, _) = rig.perform_noise_ik_proof([0x92u8; 16], 3, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);

    for blocked in [HostMode::BootHold, HostMode::Quarantine, HostMode::Adopting] {
        assert!(matches!(
            engine.activate_initial_connection(
                blocked,
                "relay-init",
                PhysicalTransport::SeoulRelay,
                &auth_ok0,
                1_000,
            ),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
        assert!(matches!(
            engine.stage_verified_candidate(
                blocked,
                CandidateStageRequest {
                    path_id: "relay-stage",
                    transport: PhysicalTransport::SeoulRelay,
                    claimed_ssid: None,
                    device_key_epoch: 1,
                    handshake_proof: proof1.handshake_proof().unwrap(),
                    observed_at_ms: 1_000,
                    now_ms: 1_000,
                },
            ),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }

    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &auth_ok0,
            1_000,
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-stage",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: proof1.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    for blocked in [HostMode::BootHold, HostMode::Quarantine, HostMode::Adopting] {
        assert!(matches!(
            engine.cutover_to_candidate(blocked, "relay-stage", &auth_ok1, 1_000),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }
    engine
        .cutover_to_candidate(HostMode::Normal, "relay-stage", &auth_ok1, 1_000)
        .unwrap();
    engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    engine.record_disconnect(DisconnectCause::TransportLost, 2_000);

    for blocked in [HostMode::BootHold, HostMode::Quarantine, HostMode::Adopting] {
        assert!(matches!(
            engine.begin_resume_handshake(blocked, &rig.device_noise, 2_500),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }
    let _ = engine
        .begin_resume_handshake(HostMode::Normal, &rig.device_noise, 2_500)
        .unwrap();
    for blocked in [HostMode::BootHold, HostMode::Quarantine, HostMode::Adopting] {
        assert!(matches!(
            engine.build_resume_payload(
                blocked,
                &rig.device_identity,
                proof2.handshake_proof().unwrap(),
                1,
                1,
                2_500,
            ),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }
    engine.record_disconnect(DisconnectCause::TransportLost, 2_500);
    let (resumed_client, verified_resume_ok) =
        rig.exchange_verified_resume_ok(&mut engine, [0x93u8; 16], 3, false, None, 2_500);
    for blocked in [HostMode::BootHold, HostMode::Quarantine, HostMode::Adopting] {
        assert!(matches!(
            engine.complete_resume_cutover(
                blocked,
                "relay-resumed",
                PhysicalTransport::SeoulRelay,
                resumed_client.handshake_proof().unwrap(),
                &verified_resume_ok,
                2_500,
            ),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }
}

#[test]
fn r2_resume_cutover_enforces_epochs_generation_fresh_ticket_resync_boff_and_dwell() {
    let mut rig = AcceptanceRig::new();
    let (init_proof, init_auth_ok) = rig.perform_noise_ik_proof([0xa1u8; 16], 1, 1_000);

    assert!(matches!(
        rig.new_engine(ContinuityPolicy::default(), 1_000)
            .activate_initial_connection(
                HostMode::Normal,
                "lan-init",
                PhysicalTransport::LanDirect,
                &init_auth_ok,
                1_000,
            ),
        Err(ContinuityError::LanDwellNotElapsed {
            elapsed_ms: 0,
            required_ms: 2_000,
        })
    ));

    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    let old_ticket = rig.issue_ticket(1, 1, 1_000);
    engine
        .store_resume_ticket(old_ticket.clone(), 1_000)
        .unwrap();
    engine
        .commit_applied_cursor(1, EventStreamCursor::WsFromSeq(10), true)
        .unwrap();
    engine.record_disconnect(DisconnectCause::TransportLost, 1_500);
    let (stale_client, stale_gen_ok) =
        rig.exchange_verified_resume_ok(&mut engine, [0xa2u8; 16], 1, false, None, 2_000);
    assert!(matches!(
        engine.complete_resume_cutover(
            HostMode::Normal,
            "relay-stale-gen",
            PhysicalTransport::SeoulRelay,
            stale_client.handshake_proof().unwrap(),
            &stale_gen_ok,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    engine.record_disconnect(DisconnectCause::TransportLost, 2_000);
    let ticket_for_replay = rig.issue_ticket(1, 1, 2_000);
    engine
        .store_resume_ticket(ticket_for_replay.clone(), 2_000)
        .unwrap();
    let (replay_ticket_client, replay_ticket_ok) = rig.exchange_verified_resume_ok(
        &mut engine,
        [0xa3u8; 16],
        2,
        false,
        Some(ticket_for_replay),
        2_000,
    );
    assert!(matches!(
        engine.complete_resume_cutover(
            HostMode::Normal,
            "relay-replayed-ticket",
            PhysicalTransport::SeoulRelay,
            replay_ticket_client.handshake_proof().unwrap(),
            &replay_ticket_ok,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::TicketReplayed))
    ));
    engine.record_disconnect(DisconnectCause::TransportLost, 2_000);
    engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 2_000), 2_000)
        .unwrap();
    let (resumed_client, verified_resume_ok) =
        rig.exchange_verified_resume_ok(&mut engine, [0xa4u8; 16], 2, true, None, 2_000);
    assert!(matches!(
        engine.complete_resume_cutover(
            HostMode::Normal,
            "lan-no-dwell",
            PhysicalTransport::LanDirect,
            resumed_client.handshake_proof().unwrap(),
            &verified_resume_ok,
            2_000,
        ),
        Err(ContinuityError::LanDwellNotElapsed {
            elapsed_ms: 0,
            required_ms: 2_000,
        })
    ));
    assert!(matches!(
        engine.complete_resume_cutover(
            HostMode::Normal,
            "relay-reused-proof",
            PhysicalTransport::SeoulRelay,
            init_proof.handshake_proof().unwrap(),
            &verified_resume_ok,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    engine
        .complete_resume_cutover(
            HostMode::Normal,
            "relay-resync",
            PhysicalTransport::SeoulRelay,
            resumed_client.handshake_proof().unwrap(),
            &verified_resume_ok,
            2_000,
        )
        .unwrap();
    assert!(engine.cursors().is_resync_required());
    assert_eq!(engine.cursors().ws_from_seq(), None);
    assert!(matches!(
        engine.commit_applied_cursor(2, EventStreamCursor::WsFromSeq(12), true),
        Err(ContinuityError::ResyncRequired)
    ));

    let mut boff_engine = rig.new_engine(
        ContinuityPolicy::default().with_class_b_disabled(true),
        1_000,
    );
    boff_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-boff",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    boff_engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    boff_engine.record_disconnect(DisconnectCause::TransportLost, 2_000);
    let (boff_client, boff_resume_ok) =
        rig.exchange_verified_resume_ok(&mut boff_engine, [0xa5u8; 16], 2, false, None, 3_000);
    assert!(matches!(
        boff_engine.complete_resume_cutover(
            HostMode::Normal,
            "p2p-blocked",
            PhysicalTransport::DomesticP2p,
            boff_client.handshake_proof().unwrap(),
            &boff_resume_ok,
            3_000,
        ),
        Err(ContinuityError::ClassBDisabled("p2p_preference"))
    ));
    assert!(matches!(
        boff_engine.complete_resume_cutover(
            HostMode::Normal,
            "lan-blocked",
            PhysicalTransport::LanDirect,
            boff_client.handshake_proof().unwrap(),
            &boff_resume_ok,
            3_000,
        ),
        Err(ContinuityError::ClassBDisabled("lan_discovery"))
    ));
}

#[test]
fn r2_rekey_clock_rollback_and_ticket_expiry_high_water_defense() {
    let policy = ContinuityPolicy::default();
    let mut rekey = RekeyState::new(10_000);
    assert_eq!(rekey.check(15_000, &policy), None);
    assert_eq!(rekey.high_water_now_ms(), 15_000);
    assert_eq!(
        rekey.check(14_999, &policy),
        Some(RekeyReason::ClockRollback {
            observed_ms: 14_999,
            high_water_ms: 15_000,
        })
    );
    assert!(matches!(
        rekey.check(15_001, &policy),
        Some(RekeyReason::ClockRollback { .. })
    ));

    let rig = AcceptanceRig::new();
    let (_, auth_ok1) = rig.perform_noise_ik_proof([0xb1u8; 16], 1, 10_000);
    let (_, auth_ok2) = rig.perform_noise_ik_proof([0xb2u8; 16], 2, 16_000);
    let mut engine = rig.new_engine(policy, 10_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-cw",
            PhysicalTransport::SeoulRelay,
            &auth_ok1,
            10_000,
        )
        .unwrap();
    let mut short_ticket = rig.issue_ticket(1, 1, 10_000);
    short_ticket.expires_at_ms = 12_000;
    engine.store_resume_ticket(short_ticket, 10_000).unwrap();
    let _ = engine.check_rekey_required(12_500);
    assert!(matches!(
        engine.complete_rekey(&auth_ok2, 12_499),
        Err(ContinuityError::RekeyRequired(
            RekeyReason::ClockRollback { .. }
        ))
    ));
    engine.record_disconnect(DisconnectCause::TransportLost, 12_500);
    assert!(matches!(
        engine.begin_resume_handshake(HostMode::Normal, &rig.device_noise, 10_500),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert!(!engine.has_resume_ticket());
}

#[test]
fn r2_cursor_retention_latch_generation_guard_run_seq_monotonic_and_ascii_parser() {
    assert!(AgUiCursor::parse_last_event_id("r:+1,g:2").is_err());
    assert!(AgUiCursor::parse_last_event_id("r:1,g:+2").is_err());
    assert!(AgUiCursor::parse_last_event_id("r: 1,g:2").is_err());
    assert!(ComputerCursor::parse_last_event_id("g:+7").is_err());
    assert!(ComputerCursor::parse_last_event_id("g:").is_err());

    let rig = AcceptanceRig::new();
    let (_, auth_ok1) = rig.perform_noise_ik_proof([0xc1u8; 16], 1, 1_000);
    let (proof2, auth_ok2) = rig.perform_noise_ik_proof([0xc2u8; 16], 2, 2_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);

    assert!(
        engine
            .apply_permission_change(CursorScope::new(
                2,
                RemoteRole::MobileReadonly,
                ["proj-alpha"],
            ))
            .unwrap()
    );
    assert!(engine.cursors().is_resync_required());
    assert!(matches!(
        engine.acknowledge_resync_snapshot(1, 2, None, None, None),
        Err(ContinuityError::SessionNotActive)
    ));

    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &auth_ok1,
            1_000,
        )
        .unwrap();
    assert!(matches!(
        engine.acknowledge_resync_snapshot(1, 1, None, None, None),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    engine
        .acknowledge_resync_snapshot(1, 2, None, None, None)
        .unwrap();
    engine
        .commit_applied_cursor(
            1,
            EventStreamCursor::AgUi {
                run_seq: 5,
                global_seq: 10,
            },
            true,
        )
        .unwrap();
    assert!(matches!(
        engine.commit_applied_cursor(
            1,
            EventStreamCursor::AgUi {
                run_seq: 4,
                global_seq: 10,
            },
            true,
        ),
        Err(ContinuityError::CursorRegression)
    ));
    assert!(matches!(
        engine.commit_applied_cursor(
            1,
            EventStreamCursor::AgUi {
                run_seq: 4,
                global_seq: 11,
            },
            true,
        ),
        Err(ContinuityError::CursorRegression)
    ));

    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-2",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: proof2.handshake_proof().unwrap(),
                observed_at_ms: 2_000,
                now_ms: 2_000,
            },
        )
        .unwrap();
    engine
        .cutover_to_candidate(HostMode::Normal, "relay-2", &auth_ok2, 2_000)
        .unwrap();
    assert!(matches!(
        engine.commit_applied_cursor(1, EventStreamCursor::WsFromSeq(20), true),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    engine
        .commit_applied_cursor(2, EventStreamCursor::WsFromSeq(20), true)
        .unwrap();

    let plan = engine.plan_replay(&RetentionWindow {
        ws_min_available_seq: Some(25),
        ag_ui_min_global_seq: None,
        computer_min_global_seq: None,
    });
    assert!(plan.resync_required);
    assert!(engine.cursors().is_resync_required());
    assert_eq!(engine.cursors().ws_from_seq(), None);
    assert!(matches!(
        engine.commit_applied_cursor(2, EventStreamCursor::WsFromSeq(30), true),
        Err(ContinuityError::ResyncRequired)
    ));
    assert!(matches!(
        engine.acknowledge_resync_snapshot(1, 2, Some(30), None, None),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));
    assert!(matches!(
        engine.acknowledge_resync_snapshot(2, 1, Some(30), None, None),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    engine
        .acknowledge_resync_snapshot(2, 2, Some(30), None, None)
        .unwrap();
    assert!(
        engine
            .apply_permission_change(CursorScope::new(
                3,
                RemoteRole::MobileReadonly,
                ["proj-alpha", "proj-beta"],
            ))
            .unwrap()
    );
    assert!(engine.cursors().is_resync_required());
    assert_eq!(engine.cursors().ws_from_seq(), None);
}

#[test]
fn r2_revocation_finality_and_host_key_rotation_sync() {
    let rig = AcceptanceRig::new();
    let (proof1, auth_ok1) = rig.perform_noise_ik_proof([0xd1u8; 16], 1, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &auth_ok1,
            1_000,
        )
        .unwrap();
    let _ = engine.record_disconnect(DisconnectCause::DeviceRevoked, 1_500);
    for later_cause in [DisconnectCause::TransportLost, DisconnectCause::UserAbort] {
        let outcome = engine.record_disconnect(later_cause, 2_000);
        assert_eq!(engine.session_state(), LogicalSessionState::Terminated);
        assert!(!outcome.preserve_device_trust);
        assert!(!outcome.preserve_server_work);
        assert!(!outcome.fast_reconnect_allowed);
        assert!(outcome.resume_tickets_wiped);
        assert!(outcome.cursors_wiped);
    }

    let mut expiring_engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    expiring_engine.expire_device_trust(1_200);
    let exp_outcome = expiring_engine.record_disconnect(DisconnectCause::TransportLost, 1_300);
    assert_eq!(
        expiring_engine.session_state(),
        LogicalSessionState::Terminated
    );
    assert!(!exp_outcome.preserve_device_trust);
    assert!(!exp_outcome.preserve_server_work);
    assert!(!exp_outcome.fast_reconnect_allowed);

    let mut rot_engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    rot_engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-old-epoch",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: proof1.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    rot_engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    assert!(rot_engine.has_resume_ticket());

    let new_host_id = IdentityKeypair::generate().unwrap();
    let new_host_noise = NoiseStaticKeypair::generate().unwrap();
    let cert = make_rotation_cert(
        &rig.host_id,
        1,
        2,
        &rig.host_identity,
        &new_host_id,
        &new_host_noise,
        2_000,
    );
    let next_pin = rot_engine.apply_host_key_rotation(&cert).unwrap();
    assert_eq!(next_pin.host_key_epoch, 2);
    assert_eq!(rot_engine.host_pin().unwrap().host_key_epoch, 2);
    assert!(!rot_engine.has_resume_ticket());
    assert!(matches!(
        rot_engine.is_candidate_ready_for_cutover("relay-old-epoch", 5_000),
        Err(ContinuityError::CandidateNotFound)
    ));
}

#[test]
fn r3_replayed_historical_handshake_proof_rejected_on_rekey() {
    let rig = AcceptanceRig::new();
    let (proof1, auth_ok1) = rig.perform_noise_ik_proof([0xe1u8; 16], 1, 1_000);
    let (_, auth_ok2) = rig.perform_noise_ik_proof([0xe2u8; 16], 2, 2_000);
    let (_, auth_ok3) = rig.perform_noise_ik_proof([0xe3u8; 16], 3, 3_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &auth_ok1,
            1_000,
        )
        .unwrap();
    engine.complete_rekey(&auth_ok2, 2_000).unwrap();
    assert!(matches!(
        engine.complete_rekey(&auth_ok1, 2_500),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    assert!(matches!(
        engine.stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-replay",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: proof1.handshake_proof().unwrap(),
                observed_at_ms: 2_600,
                now_ms: 2_600,
            },
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    engine.complete_rekey(&auth_ok3, 3_000).unwrap();
}

#[test]
fn r3_cutover_blocked_during_handshaking_and_mismatched_resume_proof_rejected() {
    let mut rig = AcceptanceRig::new();
    let (_, init_auth_ok) = rig.perform_noise_ik_proof([0xf1u8; 16], 1, 1_000);
    let (staged_proof, staged_auth_ok) = rig.perform_noise_ik_proof([0xf2u8; 16], 2, 1_500);
    let (resume_proof_b, _) = rig.perform_noise_ik_proof([0xf4u8; 16], 4, 2_600);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-staged",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: staged_proof.handshake_proof().unwrap(),
                observed_at_ms: 1_500,
                now_ms: 1_500,
            },
        )
        .unwrap();
    engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    engine.record_disconnect(DisconnectCause::TransportLost, 2_000);
    let _ = engine
        .begin_resume_handshake(HostMode::Normal, &rig.device_noise, 2_500)
        .unwrap();
    assert!(matches!(
        engine.cutover_to_candidate(HostMode::Normal, "relay-staged", &staged_auth_ok, 2_500),
        Err(ContinuityError::ReconnectNotAllowed)
    ));
    let mut other_engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    other_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-other",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    other_engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    other_engine.record_disconnect(DisconnectCause::TransportLost, 2_000);
    let (other_client, other_verified_ok) =
        rig.exchange_verified_resume_ok(&mut other_engine, [0xf3u8; 16], 2, false, None, 2_500);
    let resume_proof_a = other_client.handshake_proof().unwrap();
    let _ = engine
        .build_resume_payload(
            HostMode::Normal,
            &rig.device_identity,
            resume_proof_a,
            1,
            1,
            2_500,
        )
        .unwrap();
    assert!(matches!(
        engine.complete_resume_cutover(
            HostMode::Normal,
            "relay-mismatch",
            PhysicalTransport::SeoulRelay,
            resume_proof_b.handshake_proof().unwrap(),
            &other_verified_ok,
            2_500,
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    engine.record_disconnect(DisconnectCause::TransportLost, 2_500);
    engine
        .store_resume_ticket(rig.issue_ticket(1, 1, 2_500), 2_500)
        .unwrap();
    let (_mismatch_client, mismatch_verified_ok) =
        rig.exchange_verified_resume_ok(&mut engine, [0xf5u8; 16], 2, false, None, 2_500);
    assert!(matches!(
        engine.complete_resume_cutover(
            HostMode::Normal,
            "relay-mismatch-ok",
            PhysicalTransport::SeoulRelay,
            resume_proof_a,
            &mismatch_verified_ok,
            2_500,
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
}

#[test]
fn r3_build_resume_payload_persists_high_water_and_checks_mode_and_state() {
    let rig = AcceptanceRig::new();
    let (_, init_auth_ok) = rig.perform_noise_ik_proof([0x01u8; 16], 1, 10_000);
    let (resume_proof, _) = rig.perform_noise_ik_proof([0x02u8; 16], 2, 12_500);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 10_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            10_000,
        )
        .unwrap();
    let mut short_ticket = rig.issue_ticket(1, 1, 10_000);
    short_ticket.expires_at_ms = 12_000;
    engine
        .store_resume_ticket(short_ticket.clone(), 10_000)
        .unwrap();
    assert!(matches!(
        engine.build_resume_payload(
            HostMode::Normal,
            &rig.device_identity,
            resume_proof.handshake_proof().unwrap(),
            1,
            1,
            10_500,
        ),
        Err(ContinuityError::ReconnectNotAllowed)
    ));
    engine.record_disconnect(DisconnectCause::TransportLost, 10_500);
    assert!(matches!(
        engine.build_resume_payload(
            HostMode::Normal,
            &rig.device_identity,
            resume_proof.handshake_proof().unwrap(),
            1,
            1,
            10_500,
        ),
        Err(ContinuityError::ReconnectNotAllowed)
    ));
    let _ = engine
        .begin_resume_handshake(HostMode::Normal, &rig.device_noise, 10_500)
        .unwrap();
    for blocked in [HostMode::Quarantine, HostMode::Adopting, HostMode::BootHold] {
        assert!(matches!(
            engine.build_resume_payload(
                blocked,
                &rig.device_identity,
                resume_proof.handshake_proof().unwrap(),
                1,
                1,
                11_000,
            ),
            Err(ContinuityError::HostModeBlocked(mode)) if mode == blocked
        ));
    }
    assert!(matches!(
        engine.build_resume_payload(
            HostMode::Normal,
            &rig.device_identity,
            resume_proof.handshake_proof().unwrap(),
            1,
            1,
            12_500,
        ),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert!(matches!(
        engine.store_resume_ticket(short_ticket, 10_600),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
}

#[test]
fn r3_transport_lost_after_user_abort_stays_non_reconnectable() {
    let rig = AcceptanceRig::new();
    let (_, auth_ok) = rig.perform_noise_ik_proof([0x12u8; 16], 1, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &auth_ok,
            1_000,
        )
        .unwrap();
    let aborted = engine.record_disconnect(DisconnectCause::UserAbort, 2_000);
    assert!(aborted.call_af_abort);
    assert!(!aborted.fast_reconnect_allowed);
    assert!(!aborted.preserve_server_work);
    assert_eq!(engine.session_state(), LogicalSessionState::Aborted);

    let trailing = engine.record_disconnect(DisconnectCause::TransportLost, 2_100);
    assert_eq!(engine.session_state(), LogicalSessionState::Aborted);
    assert!(trailing.preserve_device_trust);
    assert!(!trailing.preserve_server_work);
    assert!(!trailing.call_disconnect_and_hold);
    assert!(!trailing.call_af_abort);
    assert!(!trailing.fast_reconnect_allowed);
    assert!(trailing.resume_tickets_wiped);
    assert!(!trailing.cursors_wiped);
}

#[test]
fn b1_evicted_proof_rejected_forever_and_concurrent_candidate_allowed() {
    let rig = AcceptanceRig::new();
    let (init_t, init_auth_ok) = rig.perform_noise_ik_proof([0x21u8; 16], 1, 1_000);
    let (unconsumed_old_t, unconsumed_old_auth_ok) =
        rig.perform_noise_ik_proof([0x22u8; 16], 2, 1_000);
    let (concurrent_a_t, concurrent_a_auth_ok) = rig.perform_noise_ik_proof([0x23u8; 16], 2, 1_000);
    let (concurrent_b_t, concurrent_b_auth_ok) = rig.perform_noise_ik_proof([0x24u8; 16], 1, 1_000);
    assert!(
        init_t.handshake_proof().unwrap().proof_seq()
            < unconsumed_old_t.handshake_proof().unwrap().proof_seq()
    );
    assert!(
        concurrent_a_t.handshake_proof().unwrap().proof_seq()
            < concurrent_b_t.handshake_proof().unwrap().proof_seq()
    );

    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-concurrent-a",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: concurrent_a_t.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    engine.complete_rekey(&concurrent_b_auth_ok, 1_001).unwrap();
    assert!(
        engine
            .is_candidate_ready_for_cutover("relay-concurrent-a", 1_002)
            .unwrap()
    );
    assert!(matches!(
        engine.cutover_to_candidate(
            HostMode::Normal,
            "relay-concurrent-a",
            &concurrent_b_auth_ok,
            1_002,
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    engine
        .cutover_to_candidate(
            HostMode::Normal,
            "relay-concurrent-a",
            &concurrent_a_auth_ok,
            1_002,
        )
        .unwrap();
    assert!(matches!(
        engine.complete_rekey(&concurrent_a_auth_ok, 1_003),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    assert!(matches!(
        engine.complete_rekey(&concurrent_b_auth_ok, 1_003),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));

    for i in 0..(MAX_CONSUMED_HANDSHAKE_HASHES + 2) {
        let mut sid = [0u8; REMOTE_SESSION_ID_LEN];
        sid[..8].copy_from_slice(&(i as u64).to_be_bytes());
        sid[8] = 0xb1;
        let (_, auth_ok) = rig.perform_noise_ik_proof(sid, 2, 2_000 + i as u64);
        engine.complete_rekey(&auth_ok, 2_000 + i as u64).unwrap();
    }
    let after_eviction_ms = 2_000 + (MAX_CONSUMED_HANDSHAKE_HASHES as u64) + 100;
    assert!(matches!(
        engine.complete_rekey(&init_auth_ok, after_eviction_ms),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    assert!(matches!(
        engine.complete_rekey(&unconsumed_old_auth_ok, after_eviction_ms),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
}

#[test]
fn b2_complete_resume_cutover_rejects_cross_handshake_verified_resume_ok() {
    let mut rig = AcceptanceRig::new();
    let (_, init_auth_ok) = rig.perform_noise_ik_proof([0x31u8; 16], 1, 1_000);
    let mut engine_a = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine_a
        .activate_initial_connection(
            HostMode::Normal,
            "relay-a",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    engine_a
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    engine_a.record_disconnect(DisconnectCause::TransportLost, 1_500);

    let (_, init_b_auth_ok) = rig.perform_noise_ik_proof([0x32u8; 16], 1, 1_000);
    let mut engine_b = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine_b
        .activate_initial_connection(
            HostMode::Normal,
            "relay-b",
            PhysicalTransport::SeoulRelay,
            &init_b_auth_ok,
            1_000,
        )
        .unwrap();
    engine_b
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    engine_b.record_disconnect(DisconnectCause::TransportLost, 1_500);

    let (client_a, verified_ok_a) =
        rig.exchange_verified_resume_ok(&mut engine_a, [0x33u8; 16], 2, false, None, 2_000);
    let (client_b, verified_ok_b) =
        rig.exchange_verified_resume_ok(&mut engine_b, [0x34u8; 16], 2, false, None, 2_000);
    assert_ne!(
        verified_ok_a.handshake_hash(),
        verified_ok_b.handshake_hash()
    );
    assert_ne!(
        verified_ok_a.resumed_ticket_id(),
        verified_ok_b.resumed_ticket_id()
    );
    assert_eq!(
        verified_ok_a.host_noise_pubkey(),
        rig.host_noise.public_key()
    );
    assert!(matches!(
        engine_a.complete_resume_cutover(
            HostMode::Normal,
            "relay-a-cross-ok",
            PhysicalTransport::SeoulRelay,
            client_a.handshake_proof().unwrap(),
            &verified_ok_b,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    assert!(matches!(
        engine_a.complete_resume_cutover(
            HostMode::Normal,
            "relay-a-cross-proof",
            PhysicalTransport::SeoulRelay,
            client_b.handshake_proof().unwrap(),
            &verified_ok_b,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::HandshakeFailed))
    ));
    engine_a
        .complete_resume_cutover(
            HostMode::Normal,
            "relay-a-valid",
            PhysicalTransport::SeoulRelay,
            client_a.handshake_proof().unwrap(),
            &verified_ok_a,
            2_000,
        )
        .unwrap();

    let (_, init_c_auth_ok) = rig.perform_noise_ik_proof([0x35u8; 16], 1, 1_000);
    let mut engine_c = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine_c
        .activate_initial_connection(
            HostMode::Normal,
            "relay-c",
            PhysicalTransport::SeoulRelay,
            &init_c_auth_ok,
            1_000,
        )
        .unwrap();
    engine_c
        .store_resume_ticket(rig.issue_ticket(1, 1, 1_000), 1_000)
        .unwrap();
    engine_c.record_disconnect(DisconnectCause::TransportLost, 1_500);
    let _ = engine_c
        .begin_resume_handshake(HostMode::Normal, &rig.device_noise, 2_000)
        .unwrap();
    let _ = engine_c
        .build_resume_payload(
            HostMode::Normal,
            &rig.device_identity,
            client_b.handshake_proof().unwrap(),
            1,
            1,
            2_000,
        )
        .unwrap();
    assert!(matches!(
        engine_c.complete_resume_cutover(
            HostMode::Normal,
            "relay-c-foreign-ticket",
            PhysicalTransport::SeoulRelay,
            client_b.handshake_proof().unwrap(),
            &verified_ok_b,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::TicketMismatch(
            "ticketId"
        )))
    ));
}

#[test]
fn m1_select_best_ready_path_skips_consumed_proof_candidate() {
    let rig = AcceptanceRig::new();
    let (_, init_auth_ok) = rig.perform_noise_ik_proof([0x41u8; 16], 1, 1_000);
    let (lan_t, lan_auth_ok) = rig.perform_noise_ik_proof([0x42u8; 16], 2, 1_000);
    let (relay_t, relay_auth_ok) = rig.perform_noise_ik_proof([0x43u8; 16], 3, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &init_auth_ok,
            1_000,
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "lan-consumed",
                transport: PhysicalTransport::LanDirect,
                claimed_ssid: Some("Office-WiFi"),
                device_key_epoch: 1,
                handshake_proof: lan_t.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "relay-valid",
                transport: PhysicalTransport::SeoulRelay,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: relay_t.handshake_proof().unwrap(),
                observed_at_ms: 1_000,
                now_ms: 1_000,
            },
        )
        .unwrap();
    assert_eq!(engine.select_best_ready_path(3_500), Some("lan-consumed"));

    engine.complete_rekey(&lan_auth_ok, 3_000).unwrap();
    assert!(
        !engine
            .is_candidate_ready_for_cutover("lan-consumed", 3_500)
            .unwrap()
    );
    assert_eq!(engine.select_best_ready_path(3_500), Some("relay-valid"));
    let cut = engine
        .cutover_to_candidate(HostMode::Normal, "relay-valid", &relay_auth_ok, 3_500)
        .unwrap();
    assert_eq!(cut.path_id, "relay-valid");
    assert_eq!(cut.new_generation, 3);
}

#[test]
fn m3_readonly_role_blocks_business_writes_on_active_generation() {
    let rig = AcceptanceRig::new();
    let (_, auth_ok) = rig.perform_noise_ik_proof([0x55u8; 16], 1, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-1",
            PhysicalTransport::SeoulRelay,
            &auth_ok,
            1_000,
        )
        .unwrap();
    assert!(engine.is_authenticated_business_write_allowed());
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-before-downgrade"),
            false,
            1_100,
        )
        .unwrap();

    engine
        .apply_permission_change(CursorScope::new(
            2,
            RemoteRole::MobileReadonly,
            ["proj-alpha"],
        ))
        .unwrap();
    assert!(!engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-after-downgrade"),
            false,
            1_200,
        ),
        Err(ContinuityError::RoleWriteForbidden(
            RemoteRole::MobileReadonly
        ))
    ));
}

#[test]
fn m4_host_key_rotation_invalidates_active_session_until_rotated_reauth() {
    let rig = AcceptanceRig::new();
    let (_, auth_ok_v1) = rig.perform_noise_ik_proof([0x56u8; 16], 1, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-v1",
            PhysicalTransport::SeoulRelay,
            &auth_ok_v1,
            1_000,
        )
        .unwrap();
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-v1"),
            false,
            1_100,
        )
        .unwrap();

    let new_host_id = IdentityKeypair::generate().unwrap();
    let new_host_noise = NoiseStaticKeypair::generate().unwrap();
    let cert = make_rotation_cert(
        &rig.host_id,
        1,
        2,
        &rig.host_identity,
        &new_host_id,
        &new_host_noise,
        2_000,
    );
    engine.apply_host_key_rotation(&cert).unwrap();

    assert_eq!(engine.active_transport(), None);
    assert!(engine.channels().all_closed());
    assert_eq!(
        engine.session_state(),
        LogicalSessionState::Reconnecting { last_generation: 1 }
    );
    assert!(!engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-pre-rotation"),
            false,
            2_100,
        ),
        Err(ContinuityError::ZeroRttWriteForbidden(
            BusinessWriteKind::SendMessage
        ))
    ));

    let (_, _, auth_ok_stale_epoch) = rig.perform_noise_ik_auth([0x57u8; 16], 2, 2_200);
    assert!(matches!(
        engine.activate_initial_connection(
            HostMode::Normal,
            "relay-stale-epoch",
            PhysicalTransport::SeoulRelay,
            &auth_ok_stale_epoch,
            2_200,
        ),
        Err(ContinuityError::Secure(SecureError::HostEpochDowngrade))
    ));

    let (_, _, auth_ok_v2) = rig.perform_noise_ik_auth_with_host(
        2,
        &new_host_id,
        &new_host_noise,
        [0x58u8; 16],
        2,
        2_300,
    );
    let cut = engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-v2",
            PhysicalTransport::SeoulRelay,
            &auth_ok_v2,
            2_300,
        )
        .unwrap();
    assert_eq!(cut.previous_generation, 1);
    assert_eq!(cut.new_generation, 2);
    assert!(engine.is_authenticated_business_write_allowed());
    engine
        .authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-v2"),
            false,
            2_400,
        )
        .unwrap();
}

#[test]
fn m6_full_reauth_recovers_after_resume_ticket_expiry_with_monotonic_generation() {
    let rig = AcceptanceRig::new();
    let (_, auth_ok_g1) = rig.perform_noise_ik_proof([0x66u8; 16], 1, 10_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 10_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-g1",
            PhysicalTransport::SeoulRelay,
            &auth_ok_g1,
            10_000,
        )
        .unwrap();
    let mut short_ticket = rig.issue_ticket(1, 1, 10_000);
    short_ticket.expires_at_ms = 11_000;
    engine.store_resume_ticket(short_ticket, 10_000).unwrap();
    engine.record_disconnect(DisconnectCause::TransportLost, 12_000);
    assert!(matches!(
        engine.begin_resume_handshake(HostMode::Normal, &rig.device_noise, 12_000),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert!(!engine.has_resume_ticket());

    let (_, auth_ok_stale_gen) = rig.perform_noise_ik_proof([0x67u8; 16], 1, 12_500);
    assert!(matches!(
        engine.activate_initial_connection(
            HostMode::Normal,
            "relay-stale",
            PhysicalTransport::SeoulRelay,
            &auth_ok_stale_gen,
            12_500,
        ),
        Err(ContinuityError::Secure(SecureError::StaleGeneration))
    ));

    let (_, auth_ok_g2) = rig.perform_noise_ik_proof([0x68u8; 16], 2, 12_600);
    let recovered = engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-g2",
            PhysicalTransport::SeoulRelay,
            &auth_ok_g2,
            12_600,
        )
        .unwrap();
    assert_eq!(recovered.previous_generation, 1);
    assert_eq!(recovered.new_generation, 2);
    assert_eq!(
        engine.session_state(),
        LogicalSessionState::Active { generation: 2 }
    );
    assert!(engine.is_authenticated_business_write_allowed());
}

#[test]
fn m7_disconnect_advances_high_water_and_stage_candidate_rejects_clock_rollback() {
    let rig = AcceptanceRig::new();
    let (_, auth_ok_g1) = rig.perform_noise_ik_proof([0x76u8; 16], 1, 10_000);
    let (lan_t, lan_auth_ok) = rig.perform_noise_ik_proof([0x77u8; 16], 2, 10_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 10_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-g1",
            PhysicalTransport::SeoulRelay,
            &auth_ok_g1,
            10_000,
        )
        .unwrap();
    let mut short_ticket = rig.issue_ticket(1, 1, 10_000);
    short_ticket.expires_at_ms = 11_000;
    engine.store_resume_ticket(short_ticket, 10_000).unwrap();

    assert!(matches!(
        engine.stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "lan-backdated",
                transport: PhysicalTransport::LanDirect,
                claimed_ssid: Some("Office-WiFi"),
                device_key_epoch: 1,
                handshake_proof: lan_t.handshake_proof().unwrap(),
                observed_at_ms: 8_000,
                now_ms: 8_000,
            },
        ),
        Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
            observed_ms: 8_000,
            high_water_ms: 10_000,
        }))
    ));
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "lan-valid",
                transport: PhysicalTransport::LanDirect,
                claimed_ssid: Some("Office-WiFi"),
                device_key_epoch: 1,
                handshake_proof: lan_t.handshake_proof().unwrap(),
                observed_at_ms: 10_000,
                now_ms: 10_000,
            },
        )
        .unwrap();
    assert!(matches!(
        engine.cutover_to_candidate(HostMode::Normal, "lan-valid", &lan_auth_ok, 11_999),
        Err(ContinuityError::LanDwellNotElapsed {
            elapsed_ms: 1_999,
            required_ms: 2_000,
        })
    ));

    engine.record_disconnect(DisconnectCause::TransportLost, 12_000);
    assert!(matches!(
        engine.begin_resume_handshake(HostMode::Normal, &rig.device_noise, 10_500),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert!(!engine.has_resume_ticket());
}

#[test]
fn r3_auth_ok_role_and_project_scope_reconciled_on_all_paths() {
    let rig = AcceptanceRig::new();
    let readonly_ticket = rig
        .issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &rig.device_id,
            host_key_epoch: rig.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileReadonly,
            client_seq: 0,
            server_seq: 0,
            now_ms: 1_000,
        })
        .unwrap();
    let (_, _, init_readonly_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0x91u8; 16],
        generation: 1,
        role: RemoteRole::MobileReadonly,
        allowed_project_ids: vec!["proj-alpha".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: Some(readonly_ticket),
        now_ms: 1_000,
    });
    let mut init_engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    init_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init-ro",
            PhysicalTransport::SeoulRelay,
            &init_readonly_ok,
            1_000,
        )
        .unwrap();
    assert_eq!(
        init_engine.cursors().scope().role,
        RemoteRole::MobileReadonly
    );
    assert_eq!(
        init_engine.cursors().scope().allowed_project_ids,
        ["proj-alpha".to_owned()].into_iter().collect()
    );
    assert!(init_engine.cursors().is_resync_required());
    assert!(init_engine.has_resume_ticket());
    assert!(!init_engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        init_engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-init-ro"),
            false,
            1_100,
        ),
        Err(ContinuityError::RoleWriteForbidden(
            RemoteRole::MobileReadonly
        ))
    ));

    let (_, _, init_std_ok) = rig.perform_noise_ik_auth([0x92u8; 16], 1, 2_000);
    let (cutover_proof, _, cutover_ro_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0x93u8; 16],
        generation: 2,
        role: RemoteRole::MobileReadonly,
        allowed_project_ids: vec!["proj-alpha".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 2_500,
    });
    let mut cutover_engine = rig.new_engine(ContinuityPolicy::default(), 2_000);
    cutover_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-std",
            PhysicalTransport::SeoulRelay,
            &init_std_ok,
            2_000,
        )
        .unwrap();
    cutover_engine
        .store_resume_ticket(rig.issue_ticket(0, 0, 2_000), 2_000)
        .unwrap();
    cutover_engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "p2p-ro",
                transport: PhysicalTransport::DomesticP2p,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: cutover_proof.handshake_proof().unwrap(),
                observed_at_ms: 2_500,
                now_ms: 2_500,
            },
        )
        .unwrap();
    cutover_engine
        .cutover_to_candidate(HostMode::Normal, "p2p-ro", &cutover_ro_ok, 2_500)
        .unwrap();
    assert_eq!(
        cutover_engine.cursors().scope().role,
        RemoteRole::MobileReadonly
    );
    assert!(!cutover_engine.has_resume_ticket());
    assert!(cutover_engine.cursors().is_resync_required());
    assert!(!cutover_engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        cutover_engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-cutover-ro"),
            false,
            2_600,
        ),
        Err(ContinuityError::RoleWriteForbidden(
            RemoteRole::MobileReadonly
        ))
    ));

    let (_, _, rekey_init_ok) = rig.perform_noise_ik_auth([0x94u8; 16], 1, 3_000);
    let (_, _, rekey_ro_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0x95u8; 16],
        generation: 2,
        role: RemoteRole::MobileReadonly,
        allowed_project_ids: vec!["proj-alpha".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 3_500,
    });
    let mut rekey_engine = rig.new_engine(ContinuityPolicy::default(), 3_000);
    rekey_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-rekey-std",
            PhysicalTransport::SeoulRelay,
            &rekey_init_ok,
            3_000,
        )
        .unwrap();
    rekey_engine
        .store_resume_ticket(rig.issue_ticket(0, 0, 3_000), 3_000)
        .unwrap();
    rekey_engine.complete_rekey(&rekey_ro_ok, 3_500).unwrap();
    assert_eq!(
        rekey_engine.cursors().scope().role,
        RemoteRole::MobileReadonly
    );
    assert_eq!(rekey_engine.active_generation(), 2);
    assert_eq!(
        rekey_engine.session_state(),
        LogicalSessionState::Active { generation: 2 }
    );
    assert!(!rekey_engine.has_resume_ticket());
    assert!(rekey_engine.cursors().is_resync_required());
    assert!(!rekey_engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        rekey_engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-rekey-ro"),
            false,
            3_600,
        ),
        Err(ContinuityError::RoleWriteForbidden(
            RemoteRole::MobileReadonly
        ))
    ));
}

#[test]
fn r3_pre_downgrade_auth_ok_cannot_widen_role_or_projects() {
    let rig = AcceptanceRig::new();
    let (_, _, init_std_ok) = rig.perform_noise_ik_auth([0xa1u8; 16], 1, 1_000);
    let (_, _, pre_downgrade_rekey_ok) = rig.perform_noise_ik_auth([0xa2u8; 16], 1, 1_100);
    let (cutover_proof, _, pre_downgrade_cutover_ok) =
        rig.perform_noise_ik_auth([0xa3u8; 16], 2, 1_200);
    let stale_ticket_e1 = rig.issue_ticket(0, 0, 1_300);
    let (_, _, rekey_stale_ticket_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xa4u8; 16],
        generation: 2,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: Some(stale_ticket_e1.clone()),
        now_ms: 1_300,
    });
    let (stale_cutover_proof, _, cutover_stale_ticket_ok) =
        rig.perform_noise_ik_auth_with_scope(AuthOkParams {
            host_key_epoch: rig.host_key_epoch,
            host_identity: &rig.host_identity,
            host_noise: &rig.host_noise,
            session_id: [0xa5u8; 16],
            generation: 3,
            role: RemoteRole::MobileStandard,
            allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
            project_scope_restricted: true,
            resumption_ticket: Some(stale_ticket_e1.clone()),
            now_ms: 1_300,
        });
    let (_, _, cross_family_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xa6u8; 16],
        generation: 3,
        role: RemoteRole::QaNode,
        allowed_project_ids: vec!["proj-alpha".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 1_400,
    });

    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-init",
            PhysicalTransport::SeoulRelay,
            &init_std_ok,
            1_000,
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "p2p-pre-downgrade",
                transport: PhysicalTransport::DomesticP2p,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: cutover_proof.handshake_proof().unwrap(),
                observed_at_ms: 1_200,
                now_ms: 1_200,
            },
        )
        .unwrap();
    engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "p2p-stale-ticket",
                transport: PhysicalTransport::DomesticP2p,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: stale_cutover_proof.handshake_proof().unwrap(),
                observed_at_ms: 1_300,
                now_ms: 1_300,
            },
        )
        .unwrap();

    engine
        .apply_permission_change(CursorScope::new(
            2,
            RemoteRole::MobileReadonly,
            ["proj-alpha"],
        ))
        .unwrap();

    engine
        .complete_rekey(&pre_downgrade_rekey_ok, 1_500)
        .unwrap();
    assert_eq!(engine.cursors().scope().permission_epoch, 2);
    assert_eq!(engine.cursors().scope().role, RemoteRole::MobileReadonly);
    assert_eq!(
        engine.cursors().scope().allowed_project_ids,
        ["proj-alpha".to_owned()].into_iter().collect()
    );
    assert!(!engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            1,
            Some("msg-after-pre-downgrade-rekey"),
            false,
            1_550,
        ),
        Err(ContinuityError::RoleWriteForbidden(
            RemoteRole::MobileReadonly
        ))
    ));

    engine
        .cutover_to_candidate(
            HostMode::Normal,
            "p2p-pre-downgrade",
            &pre_downgrade_cutover_ok,
            1_600,
        )
        .unwrap();
    assert_eq!(engine.cursors().scope().permission_epoch, 2);
    assert_eq!(engine.cursors().scope().role, RemoteRole::MobileReadonly);
    assert_eq!(
        engine.cursors().scope().allowed_project_ids,
        ["proj-alpha".to_owned()].into_iter().collect()
    );
    assert!(!engine.is_authenticated_business_write_allowed());
    assert!(matches!(
        engine.authorize_business_write(
            BusinessWriteKind::SendMessage,
            2,
            Some("msg-after-pre-downgrade-cutover"),
            false,
            1_650,
        ),
        Err(ContinuityError::RoleWriteForbidden(
            RemoteRole::MobileReadonly
        ))
    ));

    assert!(matches!(
        engine.complete_rekey(&rekey_stale_ticket_ok, 1_700),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert!(matches!(
        engine.cutover_to_candidate(
            HostMode::Normal,
            "p2p-stale-ticket",
            &cutover_stale_ticket_ok,
            1_750,
        ),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert!(matches!(
        engine.complete_rekey(&cross_family_ok, 1_800),
        Err(ContinuityError::Secure(SecureError::AuthBindingMismatch(
            "role"
        )))
    ));
    assert_eq!(engine.active_generation(), 2);
    assert_eq!(engine.cursors().scope().role, RemoteRole::MobileReadonly);
    assert_eq!(
        engine.cursors().scope().allowed_project_ids,
        ["proj-alpha".to_owned()].into_iter().collect()
    );

    let wider_role_ticket_e2 = rig
        .issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &rig.device_id,
            host_key_epoch: rig.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 2,
            role: RemoteRole::MobileStandard,
            client_seq: 0,
            server_seq: 0,
            now_ms: 2_000,
        })
        .unwrap();
    let (_, _, init_wider_ticket_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xa7u8; 16],
        generation: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: Some(wider_role_ticket_e2),
        now_ms: 2_000,
    });
    let mut fresh_engine = rig.new_engine(ContinuityPolicy::default(), 2_000);
    fresh_engine
        .apply_permission_change(CursorScope::new(
            2,
            RemoteRole::MobileReadonly,
            ["proj-alpha"],
        ))
        .unwrap();
    assert!(matches!(
        fresh_engine.activate_initial_connection(
            HostMode::Normal,
            "relay-stale-ticket",
            PhysicalTransport::SeoulRelay,
            &rekey_stale_ticket_ok,
            2_000,
        ),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert!(matches!(
        fresh_engine.activate_initial_connection(
            HostMode::Normal,
            "relay-wider-ticket",
            PhysicalTransport::SeoulRelay,
            &init_wider_ticket_ok,
            2_000,
        ),
        Err(ContinuityError::Secure(SecureError::TicketMismatch("role")))
    ));
    assert_eq!(
        fresh_engine.session_state(),
        LogicalSessionState::Disconnected
    );
    assert_eq!(
        fresh_engine.cursors().scope().role,
        RemoteRole::MobileReadonly
    );
    assert!(!fresh_engine.has_resume_ticket());
}

#[test]
fn r2_non_interactive_roles_cannot_execute_business_writes() {
    let rig = AcceptanceRig::new();
    for (role, session_byte, msg_id) in [
        (RemoteRole::QaNode, 0xb1u8, "msg-qa-node"),
        (RemoteRole::WorkerBuild, 0xb2u8, "msg-worker-build"),
    ] {
        let (_, _, auth_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
            host_key_epoch: rig.host_key_epoch,
            host_identity: &rig.host_identity,
            host_noise: &rig.host_noise,
            session_id: [session_byte; 16],
            generation: 1,
            role,
            allowed_project_ids: vec!["proj-alpha".to_owned()],
            project_scope_restricted: true,
            resumption_ticket: None,
            now_ms: 1_000,
        });
        let mut engine = ClientContinuityEngine::new(
            rig.host_id.clone(),
            rig.device_id.clone(),
            ContinuityPolicy::default(),
            rig.pin_store.clone(),
            DeviceTrustState::Trusted {
                device_key_epoch: 1,
                permission_epoch: 1,
            },
            CursorScope::new(1, role, ["proj-alpha"]),
            1_000,
        )
        .unwrap();
        engine
            .activate_initial_connection(
                HostMode::Normal,
                "relay-non-interactive",
                PhysicalTransport::SeoulRelay,
                &auth_ok,
                1_000,
            )
            .unwrap();
        assert!(!engine.is_authenticated_business_write_allowed());
        assert!(matches!(
            engine.authorize_business_write(
                BusinessWriteKind::SendMessage,
                1,
                Some(msg_id),
                false,
                1_100,
            ),
            Err(ContinuityError::RoleWriteForbidden(actual)) if actual == role
        ));
    }

    let (_, _, desktop_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xb3u8; 16],
        generation: 1,
        role: RemoteRole::DesktopAttach,
        allowed_project_ids: vec!["proj-alpha".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 1_000,
    });
    let mut desktop_engine = ClientContinuityEngine::new(
        rig.host_id.clone(),
        rig.device_id.clone(),
        ContinuityPolicy::default(),
        rig.pin_store.clone(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 1,
        },
        CursorScope::new(1, RemoteRole::DesktopAttach, ["proj-alpha"]),
        1_000,
    )
    .unwrap();
    desktop_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-desktop",
            PhysicalTransport::SeoulRelay,
            &desktop_ok,
            1_000,
        )
        .unwrap();
    assert!(desktop_engine.is_authenticated_business_write_allowed());
    assert!(
        desktop_engine
            .authorize_business_write(
                BusinessWriteKind::SendMessage,
                1,
                Some("msg-desktop-ok"),
                false,
                1_100,
            )
            .is_ok()
    );
}

#[test]
fn r2_apply_permission_change_forbids_cross_family_and_same_epoch_widening() {
    let rig = AcceptanceRig::new();
    let mut engine = ClientContinuityEngine::new(
        rig.host_id.clone(),
        rig.device_id.clone(),
        ContinuityPolicy::default(),
        rig.pin_store.clone(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 1,
        },
        CursorScope::restricted(1, RemoteRole::MobileReadonly, ["proj-alpha"]),
        1_000,
    )
    .unwrap();

    for cross_family_scope in [
        CursorScope::restricted(1, RemoteRole::QaNode, ["proj-alpha"]),
        CursorScope::restricted(2, RemoteRole::QaNode, ["proj-alpha"]),
        CursorScope::restricted(2, RemoteRole::WorkerBuild, ["proj-alpha"]),
    ] {
        assert!(matches!(
            engine.apply_permission_change(cross_family_scope),
            Err(ContinuityError::Secure(SecureError::AuthBindingMismatch(
                "role"
            )))
        ));
    }
    assert!(matches!(
        engine.apply_permission_change(CursorScope::restricted(
            1,
            RemoteRole::MobileStandard,
            ["proj-alpha"]
        )),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert!(matches!(
        engine.apply_permission_change(CursorScope::restricted(
            1,
            RemoteRole::MobileReadonly,
            ["proj-alpha", "proj-beta"]
        )),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert!(matches!(
        engine.apply_permission_change(CursorScope::unrestricted(1, RemoteRole::MobileReadonly)),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert_eq!(
        engine.trust_state(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 1,
        }
    );
    assert_eq!(engine.cursors().scope().role, RemoteRole::MobileReadonly);
    assert_eq!(
        engine.cursors().scope().allowed_project_ids,
        ["proj-alpha".to_owned()].into_iter().collect()
    );

    assert!(
        engine
            .apply_permission_change(CursorScope::restricted(
                2,
                RemoteRole::MobileStandard,
                ["proj-alpha", "proj-beta"]
            ))
            .unwrap()
    );
    assert_eq!(engine.cursors().scope().permission_epoch, 2);
    assert_eq!(engine.cursors().scope().role, RemoteRole::MobileStandard);
    assert!(engine.cursors().scope().allows_project("proj-beta"));

    assert!(
        engine
            .apply_permission_change(CursorScope::restricted(
                2,
                RemoteRole::MobileReadonly,
                ["proj-alpha"]
            ))
            .unwrap()
    );
    assert_eq!(engine.cursors().scope().role, RemoteRole::MobileReadonly);
    assert!(!engine.cursors().scope().allows_project("proj-beta"));

    let mut qa_store = EventCursorStore::new(CursorScope::restricted(
        1,
        RemoteRole::QaNode,
        ["proj-alpha"],
    ));
    assert!(matches!(
        qa_store.apply_permission_change(CursorScope::restricted(
            2,
            RemoteRole::MobileStandard,
            ["proj-alpha"]
        )),
        Err(ContinuityError::Secure(SecureError::AuthBindingMismatch(
            "role"
        )))
    ));
    assert!(matches!(
        qa_store.apply_permission_change(CursorScope::restricted(
            2,
            RemoteRole::WorkerBuild,
            ["proj-alpha"]
        )),
        Err(ContinuityError::Secure(SecureError::AuthBindingMismatch(
            "role"
        )))
    ));
    assert!(matches!(
        qa_store.apply_permission_change(CursorScope::restricted(
            1,
            RemoteRole::QaNode,
            ["proj-alpha", "proj-beta"]
        )),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
}

#[test]
fn r2_project_scope_distinguishes_unrestricted_vs_empty_allowlist() {
    let rig = AcceptanceRig::new();
    let (_, _, unrestricted_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xc1u8; 16],
        generation: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: Vec::new(),
        project_scope_restricted: false,
        resumption_ticket: None,
        now_ms: 1_000,
    });
    let mut unrestricted_engine = ClientContinuityEngine::new(
        rig.host_id.clone(),
        rig.device_id.clone(),
        ContinuityPolicy::default(),
        rig.pin_store.clone(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 1,
        },
        CursorScope::unrestricted(1, RemoteRole::MobileStandard),
        1_000,
    )
    .unwrap();
    assert!(
        unrestricted_engine
            .cursors()
            .scope()
            .allows_project("proj-any")
    );
    unrestricted_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-unrestricted",
            PhysicalTransport::SeoulRelay,
            &unrestricted_ok,
            1_000,
        )
        .unwrap();
    assert!(
        !unrestricted_engine
            .cursors()
            .scope()
            .project_scope_restricted
    );
    assert!(
        unrestricted_engine
            .cursors()
            .scope()
            .allows_project("proj-gamma")
    );

    let (_, _, wider_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xc2u8; 16],
        generation: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 1_000,
    });
    let mut zero_engine = ClientContinuityEngine::new(
        rig.host_id.clone(),
        rig.device_id.clone(),
        ContinuityPolicy::default(),
        rig.pin_store.clone(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 1,
        },
        CursorScope::new(1, RemoteRole::MobileStandard, Vec::<String>::new()),
        1_000,
    )
    .unwrap();
    assert!(zero_engine.cursors().scope().project_scope_restricted);
    assert!(!zero_engine.cursors().scope().allows_project("proj-alpha"));
    zero_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-zero",
            PhysicalTransport::SeoulRelay,
            &wider_ok,
            1_000,
        )
        .unwrap();
    assert!(zero_engine.cursors().scope().project_scope_restricted);
    assert!(zero_engine.cursors().scope().allowed_project_ids.is_empty());
    assert!(!zero_engine.cursors().scope().allows_project("proj-alpha"));

    let (_, _, empty_auth_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xc3u8; 16],
        generation: 2,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: Vec::new(),
        project_scope_restricted: false,
        resumption_ticket: None,
        now_ms: 1_500,
    });
    zero_engine.complete_rekey(&empty_auth_ok, 1_500).unwrap();
    assert!(zero_engine.cursors().scope().project_scope_restricted);
    assert!(!zero_engine.cursors().scope().allows_project("proj-alpha"));

    let mut restricted_engine = ClientContinuityEngine::new(
        rig.host_id.clone(),
        rig.device_id.clone(),
        ContinuityPolicy::default(),
        rig.pin_store.clone(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 1,
        },
        CursorScope::restricted(1, RemoteRole::MobileStandard, ["proj-alpha"]),
        1_000,
    )
    .unwrap();
    restricted_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-restricted",
            PhysicalTransport::SeoulRelay,
            &unrestricted_ok,
            1_000,
        )
        .unwrap();
    assert!(restricted_engine.cursors().scope().project_scope_restricted);
    assert_eq!(
        restricted_engine.cursors().scope().allowed_project_ids,
        ["proj-alpha".to_owned()].into_iter().collect()
    );
    assert!(
        !restricted_engine
            .cursors()
            .scope()
            .allows_project("proj-beta")
    );

    let (_, _, disjoint_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xc4u8; 16],
        generation: 2,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-beta".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 1_500,
    });
    restricted_engine
        .complete_rekey(&disjoint_ok, 1_500)
        .unwrap();
    assert!(restricted_engine.cursors().scope().project_scope_restricted);
    assert!(
        restricted_engine
            .cursors()
            .scope()
            .allowed_project_ids
            .is_empty()
    );
    assert!(
        !restricted_engine
            .cursors()
            .scope()
            .allows_project("proj-alpha")
    );
    assert!(
        !restricted_engine
            .cursors()
            .scope()
            .allows_project("proj-beta")
    );

    let (_, _, empty_restricted_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xc5u8; 16],
        generation: 2,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: Vec::new(),
        project_scope_restricted: true,
        resumption_ticket: None,
        now_ms: 1_500,
    });
    assert!(empty_restricted_ok.project_scope_restricted());
    unrestricted_engine
        .complete_rekey(&empty_restricted_ok, 1_500)
        .unwrap();
    assert!(
        unrestricted_engine
            .cursors()
            .scope()
            .project_scope_restricted
    );
    assert!(
        unrestricted_engine
            .cursors()
            .scope()
            .allowed_project_ids
            .is_empty()
    );
    assert!(
        !unrestricted_engine
            .cursors()
            .scope()
            .allows_project("proj-alpha")
    );
    assert!(
        !unrestricted_engine
            .cursors()
            .scope()
            .allows_project("proj-gamma")
    );
    assert!(unrestricted_engine.cursors().is_resync_required());
}

#[test]
fn r2_debug_redacts_handshake_hash_and_ticket_id() {
    let mut rig = AcceptanceRig::new();
    let (init_transport, _, init_ok) = rig.perform_noise_ik_auth([0xd1u8; 16], 1, 1_000);
    let proof = init_transport.handshake_proof().unwrap();
    let raw_proof_hash = format!("{:?}", proof.handshake_hash());
    let proof_dbg = format!("{proof:?}");
    assert!(proof_dbg.contains("[REDACTED]"));
    assert!(!proof_dbg.contains(&raw_proof_hash));

    let auth_ok_dbg = format!("{init_ok:?}");
    assert!(auth_ok_dbg.contains("[REDACTED]"));
    assert!(!auth_ok_dbg.contains(&raw_proof_hash));

    let ticket = rig.issue_ticket(1, 1, 1_000);
    let mut engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-dbg",
            PhysicalTransport::SeoulRelay,
            &init_ok,
            1_000,
        )
        .unwrap();
    engine.store_resume_ticket(ticket.clone(), 1_000).unwrap();
    engine.record_disconnect(DisconnectCause::TransportLost, 1_500);
    let (_, verified_resume_ok) =
        rig.exchange_verified_resume_ok(&mut engine, [0xd2u8; 16], 2, false, None, 1_600);

    let raw_ticket_id = format!("{:?}", ticket.ticket_id.as_bytes());
    let raw_resume_hash = format!("{:?}", verified_resume_ok.handshake_hash());
    let raw_resumed_ticket = format!("{:?}", verified_resume_ok.resumed_ticket_id());

    let engine_dbg = format!("{engine:?}");
    assert!(engine_dbg.contains("[REDACTED]"));
    assert!(!engine_dbg.contains(&raw_proof_hash));
    assert!(!engine_dbg.contains(&raw_resume_hash));
    assert!(!engine_dbg.contains(&raw_ticket_id));

    let resume_dbg = format!("{verified_resume_ok:?}");
    assert!(resume_dbg.contains("[REDACTED]"));
    assert!(!resume_dbg.contains(&raw_resume_hash));
    assert!(!resume_dbg.contains(&raw_resumed_ticket));
}

#[test]
fn r2_embedded_auth_ok_ticket_validated_before_mutation_on_all_paths() {
    let rig = AcceptanceRig::new();
    let expired_ticket = rig.issue_ticket(0, 0, 1_000);
    let (_, _, init_expired_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xe1u8; 16],
        generation: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: Some(expired_ticket.clone()),
        now_ms: 100_000,
    });
    let mut fresh_engine = rig.new_engine(ContinuityPolicy::default(), 1_000);
    assert!(matches!(
        fresh_engine.activate_initial_connection(
            HostMode::Normal,
            "relay-expired",
            PhysicalTransport::SeoulRelay,
            &init_expired_ok,
            100_000,
        ),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert_eq!(
        fresh_engine.session_state(),
        LogicalSessionState::Disconnected
    );
    assert_eq!(fresh_engine.active_generation(), 0);
    assert!(!fresh_engine.has_resume_ticket());

    let (_, _, init_ok) = rig.perform_noise_ik_auth([0xe2u8; 16], 1, 2_000);
    let (cutover_proof, _, cutover_expired_ok) =
        rig.perform_noise_ik_auth_with_scope(AuthOkParams {
            host_key_epoch: rig.host_key_epoch,
            host_identity: &rig.host_identity,
            host_noise: &rig.host_noise,
            session_id: [0xe3u8; 16],
            generation: 2,
            role: RemoteRole::MobileStandard,
            allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
            project_scope_restricted: true,
            resumption_ticket: Some(expired_ticket.clone()),
            now_ms: 100_000,
        });
    let (_, _, rekey_expired_ok) = rig.perform_noise_ik_auth_with_scope(AuthOkParams {
        host_key_epoch: rig.host_key_epoch,
        host_identity: &rig.host_identity,
        host_noise: &rig.host_noise,
        session_id: [0xe4u8; 16],
        generation: 2,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-alpha".to_owned(), "proj-beta".to_owned()],
        project_scope_restricted: true,
        resumption_ticket: Some(expired_ticket),
        now_ms: 100_000,
    });
    let mut active_engine = rig.new_engine(ContinuityPolicy::default(), 2_000);
    active_engine
        .activate_initial_connection(
            HostMode::Normal,
            "relay-active",
            PhysicalTransport::SeoulRelay,
            &init_ok,
            2_000,
        )
        .unwrap();
    active_engine
        .stage_verified_candidate(
            HostMode::Normal,
            CandidateStageRequest {
                path_id: "p2p-expired",
                transport: PhysicalTransport::DomesticP2p,
                claimed_ssid: None,
                device_key_epoch: 1,
                handshake_proof: cutover_proof.handshake_proof().unwrap(),
                observed_at_ms: 3_000,
                now_ms: 3_000,
            },
        )
        .unwrap();
    assert!(matches!(
        active_engine.cutover_to_candidate(
            HostMode::Normal,
            "p2p-expired",
            &cutover_expired_ok,
            100_000,
        ),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert_eq!(active_engine.active_generation(), 1);
    assert_eq!(active_engine.active_path_id(), Some("relay-active"));
    assert_eq!(active_engine.rekey_state().high_water_now_ms(), 2_000);
    assert!(matches!(
        active_engine.complete_rekey(&rekey_expired_ok, 100_000),
        Err(ContinuityError::Secure(SecureError::TicketExpired))
    ));
    assert_eq!(active_engine.active_generation(), 1);
    assert_eq!(active_engine.rekey_state().rekey_count(), 1);
    assert_eq!(active_engine.rekey_state().high_water_now_ms(), 2_000);
    assert!(matches!(
        active_engine.complete_rekey(&rekey_expired_ok, 2_500),
        Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
            observed_ms: 2_500,
            high_water_ms: 3_000,
        }))
    ));
    assert!(matches!(
        active_engine.cutover_to_candidate(
            HostMode::Normal,
            "p2p-expired",
            &cutover_expired_ok,
            2_500,
        ),
        Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
            observed_ms: 2_500,
            high_water_ms: 3_000,
        }))
    ));
}

#[test]
fn r3_new_rejects_mismatched_trust_and_cursor_permission_epoch() {
    let rig = AcceptanceRig::new();
    for (trust_epoch, cursor_epoch) in [(2, 1), (1, 2)] {
        let result = ClientContinuityEngine::new(
            rig.host_id.clone(),
            rig.device_id.clone(),
            ContinuityPolicy::default(),
            rig.pin_store.clone(),
            DeviceTrustState::Trusted {
                device_key_epoch: 1,
                permission_epoch: trust_epoch,
            },
            CursorScope::restricted(cursor_epoch, RemoteRole::MobileReadonly, ["proj-alpha"]),
            1_000,
        );
        assert!(matches!(
            result,
            Err(ContinuityError::Secure(
                SecureError::PermissionEpochMismatch
            ))
        ));
    }

    let mut engine = ClientContinuityEngine::new(
        rig.host_id.clone(),
        rig.device_id.clone(),
        ContinuityPolicy::default(),
        rig.pin_store.clone(),
        DeviceTrustState::Trusted {
            device_key_epoch: 1,
            permission_epoch: 2,
        },
        CursorScope::restricted(2, RemoteRole::MobileReadonly, ["proj-alpha"]),
        1_000,
    )
    .unwrap();
    assert!(matches!(
        engine.apply_permission_change(CursorScope::restricted(
            2,
            RemoteRole::MobileStandard,
            ["proj-alpha", "proj-beta"],
        )),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
    assert!(matches!(
        engine.apply_permission_change(CursorScope::unrestricted(2, RemoteRole::MobileReadonly)),
        Err(ContinuityError::Secure(
            SecureError::PermissionEpochMismatch
        ))
    ));
}
