use std::cell::Cell;

use af_protocol::{
    ApprovedDeviceRecord, ControlPlaneDirectoryEntry, DeviceEnrollmentApproval,
    DeviceEnrollmentRequest, HostKeyRotationCertificate, HostOnlineStatus, KeyProtectionLevel,
    REMOTE_MAX_ID_LEN, REMOTE_PROTOCOL_VERSION, REMOTE_QR_INVITE_MAX_TTL_MS,
    REMOTE_QR_INVITE_SECRET_MAX_LEN, REMOTE_QR_INVITE_SECRET_MIN_LEN, REMOTE_SCOPE_MOBILE_READONLY,
    RedactedArray, RedactedBytes, RemoteWireError,
};
use af_remote_secure::{
    DeviceApprovalRegistry, DpopExpectedRequest, DpopProofClaims, DpopVerifier,
    HostEnrollmentGrant, HostKeyPinStore, HostKeyRotationRole, HostPin, IdentityKeypair,
    MAX_ENROLLMENT_FUTURE_SKEW_MS, MAX_ENROLLMENT_REQUEST_AGE_MS, NoiseStaticKeypair,
    ProjectAccessScope, QrInviteStore, SecureError, base64url_decode, base64url_encode,
    compute_ath, compute_dpop_jkt, create_dpop_proof, device_enrollment_approval_transcript,
    device_enrollment_proof_transcript, generate_dpop_jti, generate_pkce_verifier,
    host_key_fingerprint, host_key_rotation_transcript, pkce_code_challenge_s256, verify_pkce_s256,
};

struct EnrollmentDraft<'a> {
    host_id: &'a str,
    host_key_epoch: u64,
    device_id: &'a str,
    device_identity: &'a IdentityKeypair,
    device_noise: &'a NoiseStaticKeypair,
    protection: KeyProtectionLevel,
    issued_at_ms: u64,
    approval: DeviceEnrollmentApproval,
}

fn build_signed_enrollment_request(draft: EnrollmentDraft<'_>) -> DeviceEnrollmentRequest {
    let mut req = DeviceEnrollmentRequest {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: draft.host_id.to_owned(),
        host_key_epoch: draft.host_key_epoch,
        device_id: draft.device_id.to_owned(),
        device_identity_pubkey: RedactedArray(*draft.device_identity.public_key().as_bytes()),
        device_noise_pubkey: RedactedArray(*draft.device_noise.public_key()),
        key_protection_level: draft.protection,
        requested_scope: None,
        requested_project_ids: vec!["proj-alpha".to_owned()],
        issued_at_ms: draft.issued_at_ms,
        proof_signature: RedactedBytes(vec![0u8; 64]),
        approval: draft.approval,
    };
    let transcript = device_enrollment_proof_transcript(&req).unwrap();
    req.proof_signature = RedactedBytes(draft.device_identity.sign(&transcript).unwrap().to_vec());
    req
}

fn sign_as_approver(
    req: &mut DeviceEnrollmentRequest,
    approver_device_id: &str,
    approver_key_epoch: u64,
    expires_at_ms: Option<u64>,
    approver_identity: &IdentityKeypair,
) {
    let transcript = device_enrollment_approval_transcript(
        req,
        approver_device_id,
        approver_key_epoch,
        expires_at_ms,
    )
    .unwrap();
    let sig = approver_identity.sign(&transcript).unwrap().to_vec();
    req.approval = DeviceEnrollmentApproval::ApprovedDevice {
        approver_device_id: approver_device_id.to_owned(),
        approver_key_epoch,
        approver_signature: RedactedBytes(sig),
    };
}

fn build_rotation_cert(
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
    let old_transcript = host_key_rotation_transcript(
        &cert,
        &old_identity.public_key(),
        HostKeyRotationRole::OldKey,
    )
    .unwrap();
    let new_transcript = host_key_rotation_transcript(
        &cert,
        &old_identity.public_key(),
        HostKeyRotationRole::NewKey,
    )
    .unwrap();
    cert.old_key_signature = RedactedBytes(old_identity.sign(&old_transcript).unwrap().to_vec());
    cert.new_key_signature = RedactedBytes(new_identity.sign(&new_transcript).unwrap().to_vec());
    cert
}

#[test]
fn qr_invite_enforces_ttl_entropy_constant_time_and_single_use() {
    let host_id_kp = IdentityKeypair::generate().unwrap();
    let host_noise_kp = NoiseStaticKeypair::generate().unwrap();

    assert!(matches!(
        QrInviteStore::new(
            "host-1".to_owned(),
            1,
            host_id_kp.public_key(),
            *host_noise_kp.public_key(),
            REMOTE_QR_INVITE_MAX_TTL_MS + 1,
        ),
        Err(SecureError::InviteInvalid)
    ));

    let mut store = QrInviteStore::new(
        "host-1".to_owned(),
        1,
        host_id_kp.public_key(),
        *host_noise_kp.public_key(),
        REMOTE_QR_INVITE_MAX_TTL_MS,
    )
    .unwrap();

    assert!(matches!(
        store.issue_invite(1_000, REMOTE_QR_INVITE_MAX_TTL_MS + 1, None),
        Err(SecureError::InviteInvalid)
    ));

    let invite = store
        .issue_invite(1_000, REMOTE_QR_INVITE_MAX_TTL_MS, None)
        .unwrap();
    assert!(invite.invite_secret.len() >= REMOTE_QR_INVITE_SECRET_MIN_LEN);

    let short_secret = vec![0x42u8; REMOTE_QR_INVITE_SECRET_MIN_LEN - 1];
    assert!(matches!(
        store.consume_invite(&invite.invite_id, &short_secret, 2_000),
        Err(SecureError::InviteInvalid)
    ));

    let mut wrong_secret = invite.invite_secret.as_slice().to_vec();
    wrong_secret[0] ^= 0xff;
    assert!(matches!(
        store.consume_invite(&invite.invite_id, &wrong_secret, 2_000),
        Err(SecureError::InviteInvalid)
    ));

    store
        .consume_invite(&invite.invite_id, invite.invite_secret.as_slice(), 2_000)
        .expect("first consume succeeds");

    assert!(matches!(
        store.consume_invite(&invite.invite_id, invite.invite_secret.as_slice(), 2_001),
        Err(SecureError::InviteReplayed)
    ));

    let expiring = store.issue_invite(10_000, 60_000, None).unwrap();
    assert!(matches!(
        store.consume_invite(
            &expiring.invite_id,
            expiring.invite_secret.as_slice(),
            70_000
        ),
        Err(SecureError::InviteExpired)
    ));
    assert!(matches!(
        store.consume_invite(
            &expiring.invite_id,
            expiring.invite_secret.as_slice(),
            11_000
        ),
        Err(SecureError::InviteExpired)
    ));

    let long_secret = vec![0x42u8; REMOTE_QR_INVITE_SECRET_MAX_LEN + 1];
    assert!(matches!(
        store.consume_invite(&invite.invite_id, &long_secret, 2_000),
        Err(SecureError::InviteInvalid)
    ));

    let backward_invite = store.issue_invite(5_000, 60_000, None).unwrap();
    assert_eq!(backward_invite.issued_at_ms, 70_000);
    assert_eq!(backward_invite.expires_at_ms, 130_000);
    store
        .consume_invite(
            &backward_invite.invite_id,
            backward_invite.invite_secret.as_slice(),
            71_000,
        )
        .expect("backward clock invite remains valid at high water mark");
}

#[test]
fn host_key_pinning_rejects_silent_directory_swap_and_requires_dual_signature() {
    let old_id = IdentityKeypair::generate().unwrap();
    let old_noise = NoiseStaticKeypair::generate().unwrap();
    let rogue_id = IdentityKeypair::generate().unwrap();
    let rogue_noise = NoiseStaticKeypair::generate().unwrap();
    let new_id = IdentityKeypair::generate().unwrap();
    let new_noise = NoiseStaticKeypair::generate().unwrap();

    let mut pins = HostKeyPinStore::new();
    let initial_pin = HostPin::new(
        "host-seoul-1".to_owned(),
        1,
        old_id.public_key(),
        *old_noise.public_key(),
    )
    .unwrap();
    pins.pin_initial(initial_pin).unwrap();

    let rogue_pin = HostPin::new(
        "host-seoul-1".to_owned(),
        1,
        rogue_id.public_key(),
        *rogue_noise.public_key(),
    )
    .unwrap();
    assert!(matches!(
        pins.pin_initial(rogue_pin),
        Err(SecureError::HostKeyMismatch)
    ));

    let good_entry = ControlPlaneDirectoryEntry {
        host_id: "host-seoul-1".to_owned(),
        online_status: HostOnlineStatus::Online,
        relay_endpoint: "wss://relay.example.kr/v1".to_owned(),
        key_fingerprint: host_key_fingerprint(&old_id.public_key(), old_noise.public_key()),
        host_key_epoch: 1,
        last_seen_at_ms: Some(1_000),
    };
    pins.verify_directory_entry(&good_entry).unwrap();

    let compromised_entry = ControlPlaneDirectoryEntry {
        key_fingerprint: host_key_fingerprint(&rogue_id.public_key(), rogue_noise.public_key()),
        ..good_entry.clone()
    };
    assert!(matches!(
        pins.verify_directory_entry(&compromised_entry),
        Err(SecureError::HostKeyMismatch)
    ));

    let bumped_entry = ControlPlaneDirectoryEntry {
        host_key_epoch: 2,
        ..good_entry
    };
    assert!(matches!(
        pins.verify_directory_entry(&bumped_entry),
        Err(SecureError::HostKeyMismatch)
    ));

    let mut only_old =
        build_rotation_cert("host-seoul-1", 1, 2, &old_id, &new_id, &new_noise, 5_000);
    let mut bad_new_sig = only_old.new_key_signature.as_slice().to_vec();
    bad_new_sig[0] ^= 0x01;
    only_old.new_key_signature = RedactedBytes(bad_new_sig);
    assert!(matches!(
        pins.apply_rotation(&only_old),
        Err(SecureError::HostKeyRotationInvalid("new_signature_invalid"))
    ));

    let mut only_new =
        build_rotation_cert("host-seoul-1", 1, 2, &old_id, &new_id, &new_noise, 5_000);
    let mut bad_old_sig = only_new.old_key_signature.as_slice().to_vec();
    bad_old_sig[0] ^= 0x01;
    only_new.old_key_signature = RedactedBytes(bad_old_sig);
    assert!(matches!(
        pins.apply_rotation(&only_new),
        Err(SecureError::HostKeyRotationInvalid("old_signature_invalid"))
    ));

    let skipped_epoch =
        build_rotation_cert("host-seoul-1", 1, 3, &old_id, &new_id, &new_noise, 5_000);
    assert!(matches!(
        pins.apply_rotation(&skipped_epoch),
        Err(SecureError::HostKeyRotationInvalid("non_monotonic_epoch"))
    ));

    let downgrade = build_rotation_cert("host-seoul-1", 0, 1, &old_id, &new_id, &new_noise, 5_000);
    assert!(matches!(
        pins.apply_rotation(&downgrade),
        Err(SecureError::HostEpochDowngrade)
    ));

    let valid_cert = build_rotation_cert("host-seoul-1", 1, 2, &old_id, &new_id, &new_noise, 5_000);
    let rotated = pins.apply_rotation(&valid_cert).unwrap();
    assert_eq!(rotated.host_key_epoch, 2);
    assert!(rotated.identity_public_key.ct_eq(&new_id.public_key()));
    assert_eq!(rotated.noise_static_public_key, *new_noise.public_key());

    assert!(matches!(
        pins.verify_discovered_host(
            "host-seoul-1",
            1,
            &old_id.public_key(),
            old_noise.public_key()
        ),
        Err(SecureError::HostEpochDowngrade)
    ));
    pins.verify_discovered_host(
        "host-seoul-1",
        2,
        &new_id.public_key(),
        new_noise.public_key(),
    )
    .unwrap();
}

#[test]
fn enrollment_binds_both_keys_rejects_unprotected_and_enforces_authority_and_revocation() {
    let host_id = IdentityKeypair::generate().unwrap();
    let host_noise = NoiseStaticKeypair::generate().unwrap();
    let mut invites = QrInviteStore::new(
        "host-seoul-1".to_owned(),
        1,
        host_id.public_key(),
        *host_noise.public_key(),
        REMOTE_QR_INVITE_MAX_TTL_MS,
    )
    .unwrap();
    let mut registry = DeviceApprovalRegistry::new("host-seoul-1".to_owned(), 1).unwrap();

    let dev1_id = IdentityKeypair::generate().unwrap();
    let dev1_noise = NoiseStaticKeypair::generate().unwrap();
    let other_noise = NoiseStaticKeypair::generate().unwrap();

    let default_grant = HostEnrollmentGrant::default();

    let inv_unprot = invites.issue_invite(1_000, 60_000, None).unwrap();
    let unprot_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-1",
        host_key_epoch: 1,
        device_id: "dev-soft",
        device_identity: &dev1_id,
        device_noise: &dev1_noise,
        protection: KeyProtectionLevel::UnprotectedSoftware,
        issued_at_ms: 1_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv_unprot.invite_id.clone(),
            invite_secret: inv_unprot.invite_secret.clone(),
        },
    });
    assert!(matches!(
        registry.enroll_device(&unprot_req, Some(&mut invites), &default_grant, 1_500, None),
        Err(SecureError::UnprotectedKeyRejected)
    ));

    let inv1 = invites.issue_invite(2_000, 60_000, None).unwrap();
    let mut tampered_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-1",
        host_key_epoch: 1,
        device_id: "dev-1",
        device_identity: &dev1_id,
        device_noise: &dev1_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv1.invite_id.clone(),
            invite_secret: inv1.invite_secret.clone(),
        },
    });
    tampered_req.device_noise_pubkey = RedactedArray(*other_noise.public_key());
    assert!(matches!(
        registry.enroll_device(
            &tampered_req,
            Some(&mut invites),
            &default_grant,
            2_500,
            None
        ),
        Err(SecureError::SignatureInvalid)
    ));

    let req1 = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-1",
        host_key_epoch: 1,
        device_id: "dev-1",
        device_identity: &dev1_id,
        device_noise: &dev1_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv1.invite_id.clone(),
            invite_secret: inv1.invite_secret.clone(),
        },
    });
    let rec1 = registry
        .enroll_device(
            &req1,
            Some(&mut invites),
            &default_grant,
            2_500,
            Some(100_000),
        )
        .expect("qr enrollment succeeds");
    assert_eq!(rec1.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);
    assert!(rec1.allowed_project_ids.is_empty());
    assert!(!rec1.can_approve_enrollments);

    assert!(matches!(
        registry.enroll_device(&req1, Some(&mut invites), &default_grant, 2_600, None),
        Err(SecureError::DeviceAlreadyRegistered)
    ));

    registry
        .verify_device_binding(
            "dev-1",
            1,
            &dev1_id.public_key(),
            dev1_noise.public_key(),
            3_000,
        )
        .unwrap();
    assert!(matches!(
        registry.verify_device_binding(
            "dev-1",
            1,
            &dev1_id.public_key(),
            other_noise.public_key(),
            3_000
        ),
        Err(SecureError::NoiseKeyMismatch)
    ));

    let dev2_id = IdentityKeypair::generate().unwrap();
    let dev2_noise = NoiseStaticKeypair::generate().unwrap();
    let mut req2 = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-1",
        host_key_epoch: 1,
        device_id: "dev-2",
        device_identity: &dev2_id,
        device_noise: &dev2_noise,
        protection: KeyProtectionLevel::HardwareStrongBoxTee,
        issued_at_ms: 3_500,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "dev-1".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0u8; 64]),
        },
    });
    sign_as_approver(&mut req2, "dev-1", 1, None, &dev1_id);
    assert!(matches!(
        registry.enroll_device(&req2, None, &default_grant, 3_500, None),
        Err(SecureError::EnrollmentUnauthorized)
    ));

    registry.grant_enrollment_authority("dev-1", true).unwrap();
    let rec2 = registry
        .enroll_device(&req2, None, &default_grant, 3_500, None)
        .expect("authorized approver enrolls dev-2");
    assert_eq!(rec2.approved_by, "dev-1");
    assert_eq!(rec2.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);

    let dev3_id = IdentityKeypair::generate().unwrap();
    let dev3_noise = NoiseStaticKeypair::generate().unwrap();
    let inv3 = invites.issue_invite(4_000, 60_000, None).unwrap();
    let req3 = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-1",
        host_key_epoch: 1,
        device_id: "dev-3",
        device_identity: &dev3_id,
        device_noise: &dev3_noise,
        protection: KeyProtectionLevel::WebNonExtractableSubtle,
        issued_at_ms: 4_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv3.invite_id,
            invite_secret: inv3.invite_secret,
        },
    });
    registry
        .enroll_device(&req3, Some(&mut invites), &default_grant, 4_500, None)
        .unwrap();

    let callback_fired = Cell::new(false);
    let event = registry
        .revoke_device_with("dev-1", 5_000, |ev| {
            assert_eq!(ev.device_id, "dev-1");
            assert_eq!(ev.new_device_key_epoch, 2);
            callback_fired.set(true);
        })
        .unwrap();
    assert!(callback_fired.get());
    assert_eq!(event.registry_revocation_seq, 1);
    assert_eq!(registry.revocation_epoch(), 1);
    assert_eq!(registry.drain_invalidations(), vec![event]);

    assert!(matches!(
        registry.verify_device_binding(
            "dev-1",
            1,
            &dev1_id.public_key(),
            dev1_noise.public_key(),
            5_100
        ),
        Err(SecureError::DeviceRevoked)
    ));
    assert!(matches!(
        registry.verify_resume_allowed("dev-1", 1, 5_100),
        Err(SecureError::DeviceRevoked)
    ));

    let dev4_id = IdentityKeypair::generate().unwrap();
    let dev4_noise = NoiseStaticKeypair::generate().unwrap();
    let mut req4 = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-1",
        host_key_epoch: 1,
        device_id: "dev-4",
        device_identity: &dev4_id,
        device_noise: &dev4_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 5_500,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "dev-1".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0u8; 64]),
        },
    });
    sign_as_approver(&mut req4, "dev-1", 1, None, &dev1_id);
    assert!(matches!(
        registry.enroll_device(&req4, None, &default_grant, 5_500, None),
        Err(SecureError::DeviceRevoked)
    ));

    let bad_seed = ApprovedDeviceRecord {
        device_id: "dev-bad".to_owned(),
        device_key_epoch: 1,
        device_identity_pubkey: RedactedArray(*dev4_id.public_key().as_bytes()),
        device_noise_pubkey: RedactedArray(*dev4_noise.public_key()),
        key_protection_level: KeyProtectionLevel::UnprotectedSoftware,
        permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
        can_approve_enrollments: false,
        allowed_project_ids: vec![],
        project_scope_restricted: true,
        approved_by: "bootstrap".to_owned(),
        approved_at_ms: 1_000,
        expires_at_ms: None,
        revoked_at_ms: None,
    };
    assert!(matches!(
        registry.seed_approved_device(bad_seed),
        Err(SecureError::UnprotectedKeyRejected)
    ));
}

#[test]
fn dpop_proof_verification_and_pkce_s256_enforce_security_invariants() {
    let client_kp = IdentityKeypair::generate().unwrap();
    let other_kp = IdentityKeypair::generate().unwrap();
    let token = "eyJhbGciOiJFUzI1NiJ9.access-token-sample";
    let ath = compute_ath(token);
    let htu = "https://control.example.kr/v1/relay/ticket";
    let now = 1_700_000_000u64;

    let jti = generate_dpop_jti().unwrap();
    let proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: now,
            jti: &jti,
            ath: Some(&ath),
        },
    )
    .unwrap();

    let mut verifier = DpopVerifier::new(60, 30);
    let expected_ok = DpopExpectedRequest {
        htm: "POST",
        htu,
        now_secs: now + 5,
        expected_access_token: Some(token),
        expected_pubkey: Some(&client_kp.public_key()),
    };
    let verified = verifier.verify_proof(&proof, &expected_ok).unwrap();
    assert_eq!(
        verified.jkt,
        compute_dpop_jkt(&client_kp.public_key()).unwrap()
    );
    assert_eq!(verified.jti, jti);
    assert_eq!(verified.ath.as_deref(), Some(ath.as_str()));

    assert!(matches!(
        verifier.verify_proof(&proof, &expected_ok),
        Err(SecureError::DpopReplayed)
    ));

    let jti2 = generate_dpop_jti().unwrap();
    let proof2 = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: now,
            jti: &jti2,
            ath: Some(&ath),
        },
    )
    .unwrap();
    assert!(matches!(
        verifier.verify_proof(
            &proof2,
            &DpopExpectedRequest {
                htm: "GET",
                ..expected_ok
            }
        ),
        Err(SecureError::DpopInvalid("htm_mismatch"))
    ));
    assert!(matches!(
        verifier.verify_proof(
            &proof2,
            &DpopExpectedRequest {
                htu: "https://control.example.kr/v1/other",
                ..expected_ok
            }
        ),
        Err(SecureError::DpopInvalid("htu_mismatch"))
    ));
    assert!(matches!(
        verifier.verify_proof(
            &proof2,
            &DpopExpectedRequest {
                expected_pubkey: Some(&other_kp.public_key()),
                ..expected_ok
            }
        ),
        Err(SecureError::DpopInvalid("pubkey_mismatch"))
    ));
    assert!(matches!(
        verifier.verify_proof(
            &proof2,
            &DpopExpectedRequest {
                expected_access_token: Some("different-token"),
                ..expected_ok
            }
        ),
        Err(SecureError::DpopInvalid("ath_mismatch"))
    ));
    assert!(matches!(
        verifier.verify_proof(
            &proof2,
            &DpopExpectedRequest {
                now_secs: now + 61,
                ..expected_ok
            }
        ),
        Err(SecureError::DpopExpired)
    ));

    let future_jti = generate_dpop_jti().unwrap();
    let future_proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: now + 100,
            jti: &future_jti,
            ath: None,
        },
    )
    .unwrap();
    assert!(matches!(
        verifier.verify_proof(
            &future_proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu,
                now_secs: now + 61,
                expected_access_token: None,
                expected_pubkey: None,
            }
        ),
        Err(SecureError::DpopExpired)
    ));

    let mut tampered = proof2.clone();
    let last = tampered.pop().unwrap();
    tampered.push(if last == 'A' { 'B' } else { 'A' });
    assert!(verifier.verify_proof(&tampered, &expected_ok).is_err());

    let raw = b"rfc4648-base64url-check";
    let enc = base64url_encode(raw);
    assert_eq!(base64url_decode(&enc).unwrap(), raw);
    assert!(base64url_decode("AB").is_err());

    let pkce_verifier = generate_pkce_verifier().unwrap();
    let challenge = pkce_code_challenge_s256(&pkce_verifier).unwrap();
    verify_pkce_s256(&pkce_verifier, &challenge).unwrap();
    assert!(matches!(
        verify_pkce_s256(&pkce_verifier, "wrong-challenge"),
        Err(SecureError::PkceInvalid)
    ));
    assert!(matches!(
        pkce_code_challenge_s256("too-short"),
        Err(SecureError::PkceInvalid)
    ));
}

#[test]
fn enrollment_enforces_host_grant_ceilings_freshness_and_transcript_binding() {
    let host_id = IdentityKeypair::generate().unwrap();
    let host_noise = NoiseStaticKeypair::generate().unwrap();
    let mut invites = QrInviteStore::new(
        "host-seoul-2".to_owned(),
        1,
        host_id.public_key(),
        *host_noise.public_key(),
        REMOTE_QR_INVITE_MAX_TTL_MS,
    )
    .unwrap();
    let mut registry = DeviceApprovalRegistry::new("host-seoul-2".to_owned(), 1).unwrap();
    let default_grant = HostEnrollmentGrant::default();

    let dev_qr_id = IdentityKeypair::generate().unwrap();
    let dev_qr_noise = NoiseStaticKeypair::generate().unwrap();
    let inv_qr = invites.issue_invite(10_000, 60_000, None).unwrap();
    let mut escalated_qr = DeviceEnrollmentRequest {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: "host-seoul-2".to_owned(),
        host_key_epoch: 1,
        device_id: "dev-qr-esc".to_owned(),
        device_identity_pubkey: RedactedArray(*dev_qr_id.public_key().as_bytes()),
        device_noise_pubkey: RedactedArray(*dev_qr_noise.public_key()),
        key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
        requested_scope: Some("owner".to_owned()),
        requested_project_ids: vec!["proj-secret".to_owned()],
        issued_at_ms: 10_500,
        proof_signature: RedactedBytes(vec![0u8; 64]),
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv_qr.invite_id.clone(),
            invite_secret: inv_qr.invite_secret.clone(),
        },
    };
    let proof = device_enrollment_proof_transcript(&escalated_qr).unwrap();
    escalated_qr.proof_signature = RedactedBytes(dev_qr_id.sign(&proof).unwrap().to_vec());
    let rec_qr = registry
        .enroll_device(
            &escalated_qr,
            Some(&mut invites),
            &default_grant,
            10_500,
            None,
        )
        .unwrap();
    assert_eq!(rec_qr.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);
    assert!(rec_qr.allowed_project_ids.is_empty());
    assert!(!rec_qr.can_approve_enrollments);

    let dev_web_id = IdentityKeypair::generate().unwrap();
    let dev_web_noise = NoiseStaticKeypair::generate().unwrap();
    let inv_web = invites.issue_invite(11_000, 60_000, None).unwrap();
    let mut web_req = DeviceEnrollmentRequest {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: "host-seoul-2".to_owned(),
        host_key_epoch: 1,
        device_id: "dev-web".to_owned(),
        device_identity_pubkey: RedactedArray(*dev_web_id.public_key().as_bytes()),
        device_noise_pubkey: RedactedArray(*dev_web_noise.public_key()),
        key_protection_level: KeyProtectionLevel::WebNonExtractableSubtle,
        requested_scope: Some("mobile:standard".to_owned()),
        requested_project_ids: vec!["proj-a".to_owned()],
        issued_at_ms: 11_500,
        proof_signature: RedactedBytes(vec![0u8; 64]),
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv_web.invite_id.clone(),
            invite_secret: inv_web.invite_secret.clone(),
        },
    };
    let web_proof = device_enrollment_proof_transcript(&web_req).unwrap();
    web_req.proof_signature = RedactedBytes(dev_web_id.sign(&web_proof).unwrap().to_vec());
    let elevated_grant = HostEnrollmentGrant {
        permission_scope: "mobile:standard".to_owned(),
        allowed_project_ids: vec!["proj-a".to_owned()],
        project_scope_restricted: true,
        can_enroll_devices: false,
    };
    assert!(matches!(
        registry.enroll_device(&web_req, Some(&mut invites), &elevated_grant, 11_500, None),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    let web_enroller_grant = HostEnrollmentGrant {
        permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
        allowed_project_ids: vec![],
        project_scope_restricted: true,
        can_enroll_devices: true,
    };
    assert!(matches!(
        registry.enroll_device(
            &web_req,
            Some(&mut invites),
            &web_enroller_grant,
            11_500,
            None
        ),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    let rec_web = registry
        .enroll_device(&web_req, Some(&mut invites), &default_grant, 11_500, None)
        .unwrap();
    assert_eq!(rec_web.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);
    assert!(!rec_web.can_approve_enrollments);
    assert!(matches!(
        registry.grant_enrollment_authority("dev-web", true),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    assert!(!registry.get("dev-web").unwrap().can_approve_enrollments);
    registry
        .grant_enrollment_authority("dev-web", false)
        .unwrap();

    let inv_swap = invites.issue_invite(12_000, 60_000, None).unwrap();
    let dev_swap_id = IdentityKeypair::generate().unwrap();
    let dev_swap_noise = NoiseStaticKeypair::generate().unwrap();
    let mut swapped_invite_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-2",
        host_key_epoch: 1,
        device_id: "dev-swap",
        device_identity: &dev_swap_id,
        device_noise: &dev_swap_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 12_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: "other-invite-id".to_owned(),
            invite_secret: inv_swap.invite_secret.clone(),
        },
    });
    swapped_invite_req.approval = DeviceEnrollmentApproval::QrInvite {
        invite_id: inv_swap.invite_id.clone(),
        invite_secret: inv_swap.invite_secret.clone(),
    };
    assert!(matches!(
        registry.enroll_device(
            &swapped_invite_req,
            Some(&mut invites),
            &default_grant,
            12_500,
            None
        ),
        Err(SecureError::SignatureInvalid)
    ));

    let long_invite_id = "a".repeat(REMOTE_MAX_ID_LEN - 2);
    let long_id_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-2",
        host_key_epoch: 1,
        device_id: "dev-long-id",
        device_identity: &dev_swap_id,
        device_noise: &dev_swap_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 12_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: long_invite_id,
            invite_secret: inv_swap.invite_secret.clone(),
        },
    });
    assert!(matches!(
        registry.enroll_device(
            &long_id_req,
            Some(&mut invites),
            &default_grant,
            12_500,
            None
        ),
        Err(SecureError::Wire(RemoteWireError::InvalidIdentifier(
            "approvedBy"
        )))
    ));

    let stale_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-2",
        host_key_epoch: 1,
        device_id: "dev-stale",
        device_identity: &dev_swap_id,
        device_noise: &dev_swap_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 12_500,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv_swap.invite_id.clone(),
            invite_secret: inv_swap.invite_secret.clone(),
        },
    });
    assert!(matches!(
        registry.enroll_device(
            &stale_req,
            Some(&mut invites),
            &default_grant,
            12_500 + MAX_ENROLLMENT_REQUEST_AGE_MS + 1,
            None
        ),
        Err(SecureError::AuthExpired)
    ));
    let future_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-2",
        host_key_epoch: 1,
        device_id: "dev-future",
        device_identity: &dev_swap_id,
        device_noise: &dev_swap_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 12_500 + MAX_ENROLLMENT_FUTURE_SKEW_MS + 1,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: inv_swap.invite_id.clone(),
            invite_secret: inv_swap.invite_secret.clone(),
        },
    });
    assert!(matches!(
        registry.enroll_device(
            &future_req,
            Some(&mut invites),
            &default_grant,
            12_500,
            None
        ),
        Err(SecureError::AuthExpired)
    ));
    registry
        .enroll_device(&stale_req, Some(&mut invites), &default_grant, 12_500, None)
        .expect("rejected requests did not consume invite");

    let std_approver_id = IdentityKeypair::generate().unwrap();
    let std_approver_noise = NoiseStaticKeypair::generate().unwrap();
    registry
        .seed_approved_device(ApprovedDeviceRecord {
            device_id: "approver-std".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*std_approver_id.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*std_approver_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: "mobile:standard".to_owned(),
            can_approve_enrollments: true,
            allowed_project_ids: vec!["proj-a".to_owned(), "proj-b".to_owned()],
            project_scope_restricted: true,
            approved_by: "bootstrap".to_owned(),
            approved_at_ms: 1_000,
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();
    let ro_approver_id = IdentityKeypair::generate().unwrap();
    let ro_approver_noise = NoiseStaticKeypair::generate().unwrap();
    registry
        .seed_approved_device(ApprovedDeviceRecord {
            device_id: "approver-ro".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*ro_approver_id.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*ro_approver_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
            can_approve_enrollments: true,
            allowed_project_ids: vec!["proj-a".to_owned()],
            project_scope_restricted: true,
            approved_by: "bootstrap".to_owned(),
            approved_at_ms: 1_000,
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();

    let target_id = IdentityKeypair::generate().unwrap();
    let target_noise = NoiseStaticKeypair::generate().unwrap();
    let mut ro_escalate = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-2",
        host_key_epoch: 1,
        device_id: "dev-target",
        device_identity: &target_id,
        device_noise: &target_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 13_000,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "approver-ro".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0u8; 64]),
        },
    });
    sign_as_approver(
        &mut ro_escalate,
        "approver-ro",
        1,
        Some(50_000),
        &ro_approver_id,
    );
    assert!(matches!(
        registry.enroll_device(&ro_escalate, None, &elevated_grant, 13_000, Some(50_000)),
        Err(SecureError::EnrollmentUnauthorized)
    ));

    let mut std_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-seoul-2",
        host_key_epoch: 1,
        device_id: "dev-target",
        device_identity: &target_id,
        device_noise: &target_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 13_000,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "approver-std".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0u8; 64]),
        },
    });
    sign_as_approver(
        &mut std_req,
        "approver-std",
        1,
        Some(50_000),
        &std_approver_id,
    );

    let owner_grant = HostEnrollmentGrant {
        permission_scope: "owner".to_owned(),
        allowed_project_ids: vec!["proj-a".to_owned()],
        project_scope_restricted: true,
        can_enroll_devices: false,
    };
    assert!(matches!(
        registry.enroll_device(&std_req, None, &owner_grant, 13_000, Some(50_000)),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    let other_proj_grant = HostEnrollmentGrant {
        permission_scope: "mobile:standard".to_owned(),
        allowed_project_ids: vec!["proj-c".to_owned()],
        project_scope_restricted: true,
        can_enroll_devices: false,
    };
    assert!(matches!(
        registry.enroll_device(&std_req, None, &other_proj_grant, 13_000, Some(50_000)),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    let unrestricted_grant = HostEnrollmentGrant {
        permission_scope: "mobile:standard".to_owned(),
        allowed_project_ids: vec![],
        project_scope_restricted: false,
        can_enroll_devices: false,
    };
    assert!(matches!(
        registry.enroll_device(&std_req, None, &unrestricted_grant, 13_000, Some(50_000)),
        Err(SecureError::EnrollmentUnauthorized)
    ));
    assert!(matches!(
        registry.enroll_device(&std_req, None, &elevated_grant, 13_000, Some(99_999)),
        Err(SecureError::SignatureInvalid)
    ));
    let approved = registry
        .enroll_device(&std_req, None, &elevated_grant, 13_000, Some(50_000))
        .unwrap();
    assert_eq!(approved.permission_scope, "mobile:standard");
    assert_eq!(approved.allowed_project_ids, vec!["proj-a".to_owned()]);
}

#[test]
fn host_key_rotation_rejects_unchanged_identity_and_swapped_role_signatures() {
    let old_id = IdentityKeypair::generate().unwrap();
    let old_noise = NoiseStaticKeypair::generate().unwrap();
    let new_id = IdentityKeypair::generate().unwrap();
    let new_noise = NoiseStaticKeypair::generate().unwrap();

    let mut pins = HostKeyPinStore::new();
    pins.pin_initial(
        HostPin::new(
            "host-rot-1".to_owned(),
            1,
            old_id.public_key(),
            *old_noise.public_key(),
        )
        .unwrap(),
    )
    .unwrap();

    let same_key_cert =
        build_rotation_cert("host-rot-1", 1, 2, &old_id, &old_id, &new_noise, 5_000);
    assert!(matches!(
        pins.apply_rotation(&same_key_cert),
        Err(SecureError::HostKeyRotationInvalid(
            "unchanged_identity_key"
        ))
    ));

    let mut wrong_prev_cert = HostKeyRotationCertificate {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: "host-rot-1".to_owned(),
        prev_host_key_epoch: 1,
        new_host_key_epoch: 2,
        new_host_identity_pubkey: RedactedArray(*new_id.public_key().as_bytes()),
        new_host_noise_pubkey: RedactedArray(*new_noise.public_key()),
        issued_at_ms: 5_000,
        old_key_signature: RedactedBytes(vec![0u8; 64]),
        new_key_signature: RedactedBytes(vec![0u8; 64]),
    };
    let wrong_old_t = host_key_rotation_transcript(
        &wrong_prev_cert,
        &new_id.public_key(),
        HostKeyRotationRole::OldKey,
    )
    .unwrap();
    let new_t = host_key_rotation_transcript(
        &wrong_prev_cert,
        &old_id.public_key(),
        HostKeyRotationRole::NewKey,
    )
    .unwrap();
    wrong_prev_cert.old_key_signature = RedactedBytes(old_id.sign(&wrong_old_t).unwrap().to_vec());
    wrong_prev_cert.new_key_signature = RedactedBytes(new_id.sign(&new_t).unwrap().to_vec());
    assert!(matches!(
        pins.apply_rotation(&wrong_prev_cert),
        Err(SecureError::HostKeyRotationInvalid("old_signature_invalid"))
    ));

    let mut role_swapped =
        build_rotation_cert("host-rot-1", 1, 2, &old_id, &new_id, &new_noise, 5_000);
    let old_signed_with_new_tag = host_key_rotation_transcript(
        &role_swapped,
        &old_id.public_key(),
        HostKeyRotationRole::NewKey,
    )
    .unwrap();
    role_swapped.old_key_signature =
        RedactedBytes(old_id.sign(&old_signed_with_new_tag).unwrap().to_vec());
    assert!(matches!(
        pins.apply_rotation(&role_swapped),
        Err(SecureError::HostKeyRotationInvalid("old_signature_invalid"))
    ));
}

#[test]
fn dpop_redacts_expected_token_in_debug_and_rejects_u64_max_without_evicting_active_jtis() {
    let client_kp = IdentityKeypair::generate().unwrap();
    let secret_token = "super-secret-dpop-access-token-value";
    let htu = "https://control.example.kr/v1/relay/ticket";
    let req = DpopExpectedRequest {
        htm: "POST",
        htu,
        now_secs: 1_700_000_000,
        expected_access_token: Some(secret_token),
        expected_pubkey: Some(&client_kp.public_key()),
    };
    let debug_str = format!("{req:?}");
    assert!(!debug_str.contains(secret_token));
    assert!(debug_str.contains("[REDACTED]"));

    let mut verifier = DpopVerifier::new(60, 30);
    let active_jti = generate_dpop_jti().unwrap();
    let active_proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: 1_700_000_000,
            jti: &active_jti,
            ath: Some(&compute_ath(secret_token)),
        },
    )
    .unwrap();
    verifier.verify_proof(&active_proof, &req).unwrap();
    assert_eq!(verifier.cached_count(), 1);

    let max_jti = generate_dpop_jti().unwrap();
    let max_proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: u64::MAX,
            jti: &max_jti,
            ath: None,
        },
    )
    .unwrap();
    assert!(matches!(
        verifier.verify_proof(
            &max_proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu,
                now_secs: u64::MAX,
                expected_access_token: None,
                expected_pubkey: None,
            }
        ),
        Err(SecureError::DpopExpired)
    ));
    assert_eq!(verifier.cached_count(), 1);
    assert!(matches!(
        verifier.verify_proof(&active_proof, &req),
        Err(SecureError::DpopReplayed)
    ));
}

#[test]
fn dpop_preserves_clock_rollback_defense_after_expired_proof_and_u64_max() {
    let client_kp = IdentityKeypair::generate().unwrap();
    let htu = "https://control.example.kr/v1/relay/ticket";
    let mut verifier = DpopVerifier::new(60, 30);

    let expired_jti = generate_dpop_jti().unwrap();
    let expired_proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: 100,
            jti: &expired_jti,
            ath: None,
        },
    )
    .unwrap();
    assert!(matches!(
        verifier.verify_proof(
            &expired_proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu,
                now_secs: 161,
                expected_access_token: None,
                expected_pubkey: Some(&client_kp.public_key()),
            }
        ),
        Err(SecureError::DpopExpired)
    ));
    assert!(matches!(
        verifier.verify_proof(
            &expired_proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu,
                now_secs: 160,
                expected_access_token: None,
                expected_pubkey: Some(&client_kp.public_key()),
            }
        ),
        Err(SecureError::DpopExpired)
    ));

    let max_jti = generate_dpop_jti().unwrap();
    let max_proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: u64::MAX,
            jti: &max_jti,
            ath: None,
        },
    )
    .unwrap();
    assert!(matches!(
        verifier.verify_proof(
            &max_proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu,
                now_secs: u64::MAX,
                expected_access_token: None,
                expected_pubkey: Some(&client_kp.public_key()),
            }
        ),
        Err(SecureError::DpopExpired)
    ));

    let fresh_jti = generate_dpop_jti().unwrap();
    let fresh_proof = create_dpop_proof(
        &client_kp,
        &DpopProofClaims {
            htm: "POST",
            htu,
            iat: 160,
            jti: &fresh_jti,
            ath: None,
        },
    )
    .unwrap();
    verifier
        .verify_proof(
            &fresh_proof,
            &DpopExpectedRequest {
                htm: "POST",
                htu,
                now_secs: 160,
                expected_access_token: None,
                expected_pubkey: Some(&client_kp.public_key()),
            },
        )
        .unwrap();
    assert_eq!(verifier.cached_count(), 1);
}

#[test]
fn enrollment_distinguishes_unrestricted_from_empty_restricted_project_scope() {
    let default_grant = HostEnrollmentGrant::default();
    assert!(default_grant.project_scope_restricted);
    assert!(!default_grant.project_scope().allows_project("proj-a"));

    let host_id = IdentityKeypair::generate().unwrap();
    let host_noise = NoiseStaticKeypair::generate().unwrap();
    let mut invites = QrInviteStore::new(
        "host-scope-1".to_owned(),
        1,
        host_id.public_key(),
        *host_noise.public_key(),
        REMOTE_QR_INVITE_MAX_TTL_MS,
    )
    .unwrap();
    let mut registry = DeviceApprovalRegistry::new("host-scope-1".to_owned(), 1).unwrap();

    let approver_id = IdentityKeypair::generate().unwrap();
    let approver_noise = NoiseStaticKeypair::generate().unwrap();
    registry
        .seed_approved_device(ApprovedDeviceRecord {
            device_id: "approver-restricted".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*approver_id.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*approver_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: "mobile:standard".to_owned(),
            can_approve_enrollments: true,
            allowed_project_ids: vec!["proj-a".to_owned()],
            project_scope_restricted: true,
            approved_by: "bootstrap".to_owned(),
            approved_at_ms: 1_000,
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();

    let child_id = IdentityKeypair::generate().unwrap();
    let child_noise = NoiseStaticKeypair::generate().unwrap();
    let mut child_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-scope-1",
        host_key_epoch: 1,
        device_id: "dev-zero-scope",
        device_identity: &child_id,
        device_noise: &child_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id: "approver-restricted".to_owned(),
            approver_key_epoch: 1,
            approver_signature: RedactedBytes(vec![0u8; 64]),
        },
    });
    sign_as_approver(
        &mut child_req,
        "approver-restricted",
        1,
        Some(10_000),
        &approver_id,
    );

    let unrestricted_grant = HostEnrollmentGrant {
        permission_scope: "mobile:standard".to_owned(),
        allowed_project_ids: vec![],
        project_scope_restricted: false,
        can_enroll_devices: false,
    };
    assert!(matches!(
        registry.enroll_device(&child_req, None, &unrestricted_grant, 2_000, Some(10_000)),
        Err(SecureError::EnrollmentUnauthorized)
    ));

    let zero_grant = HostEnrollmentGrant {
        permission_scope: "mobile:standard".to_owned(),
        allowed_project_ids: vec![],
        project_scope_restricted: true,
        can_enroll_devices: false,
    };
    let enrolled = registry
        .enroll_device(&child_req, None, &zero_grant, 2_000, Some(10_000))
        .unwrap();
    assert!(enrolled.allowed_project_ids.is_empty());
    assert!(enrolled.project_scope_restricted);

    let qr_id = IdentityKeypair::generate().unwrap();
    let qr_noise = NoiseStaticKeypair::generate().unwrap();
    let invite = invites.issue_invite(2_000, 60_000, None).unwrap();
    let qr_req = build_signed_enrollment_request(EnrollmentDraft {
        host_id: "host-scope-1",
        host_key_epoch: 1,
        device_id: "dev-qr-unrestricted",
        device_identity: &qr_id,
        device_noise: &qr_noise,
        protection: KeyProtectionLevel::HardwareSecureEnclave,
        issued_at_ms: 2_000,
        approval: DeviceEnrollmentApproval::QrInvite {
            invite_id: invite.invite_id,
            invite_secret: invite.invite_secret,
        },
    });
    let qr_enrolled = registry
        .enroll_device(
            &qr_req,
            Some(&mut invites),
            &unrestricted_grant,
            2_000,
            Some(10_000),
        )
        .unwrap();
    assert!(qr_enrolled.allowed_project_ids.is_empty());
    assert!(!qr_enrolled.project_scope_restricted);
    assert!(
        ProjectAccessScope::from_parts(
            qr_enrolled.allowed_project_ids,
            qr_enrolled.project_scope_restricted,
        )
        .allows_project("proj-any")
    );
}
