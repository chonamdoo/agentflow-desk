use std::cell::Cell;

use af_protocol::{
    ApprovedDeviceRecord, ControlPlaneDirectoryEntry, DeviceEnrollmentApproval,
    DeviceEnrollmentRequest, HostKeyRotationCertificate, HostOnlineStatus, KeyProtectionLevel,
    QrInvitePayload, REMOTE_PROTOCOL_VERSION, REMOTE_QR_INVITE_MAX_TTL_MS,
    REMOTE_QR_INVITE_SECRET_MIN_LEN, REMOTE_SCOPE_MOBILE_READONLY, RedactedArray, RedactedBytes,
};
use af_remote_secure::{
    DeviceApprovalRegistry, DpopExpectedRequest, DpopProofClaims, DpopVerifier, HostKeyPinStore,
    HostPin, IdentityKeypair, NoiseStaticKeypair, QrInviteStore, SecureError, base64url_decode,
    base64url_encode, compute_ath, compute_dpop_jkt, create_dpop_proof,
    device_enrollment_approval_transcript, device_enrollment_proof_transcript, generate_dpop_jti,
    generate_pkce_verifier, host_key_fingerprint, host_key_rotation_transcript,
    pkce_code_challenge_s256, verify_pkce_s256,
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
    approver_identity: &IdentityKeypair,
) {
    let transcript =
        device_enrollment_approval_transcript(req, approver_device_id, approver_key_epoch).unwrap();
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
    let transcript = host_key_rotation_transcript(&cert).unwrap();
    cert.old_key_signature = RedactedBytes(old_identity.sign(&transcript).unwrap().to_vec());
    cert.new_key_signature = RedactedBytes(new_identity.sign(&transcript).unwrap().to_vec());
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

    let bad_external = QrInvitePayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: "host-1".to_owned(),
        host_key_epoch: 1,
        host_identity_pubkey: RedactedArray(*host_id_kp.public_key().as_bytes()),
        host_noise_pubkey: RedactedArray(*host_noise_kp.public_key()),
        invite_id: "ext-short".to_owned(),
        invite_secret: RedactedBytes(vec![1u8; 8]),
        issued_at_ms: 10_000,
        expires_at_ms: 20_000,
        relay_hint: None,
    };
    assert!(
        store
            .register_external_invite(&bad_external, 11_000)
            .is_err()
    );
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
        registry.enroll_device(&unprot_req, Some(&mut invites), 1_500, None),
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
        registry.enroll_device(&tampered_req, Some(&mut invites), 2_500, None),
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
        .enroll_device(&req1, Some(&mut invites), 2_500, Some(100_000))
        .expect("qr enrollment succeeds");
    assert_eq!(rec1.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);
    assert!(!rec1.can_approve_enrollments);

    assert!(matches!(
        registry.enroll_device(&req1, Some(&mut invites), 2_600, None),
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
    sign_as_approver(&mut req2, "dev-1", 1, &dev1_id);
    assert!(matches!(
        registry.enroll_device(&req2, None, 3_500, None),
        Err(SecureError::EnrollmentUnauthorized)
    ));

    registry.grant_enrollment_authority("dev-1", true).unwrap();
    let rec2 = registry
        .enroll_device(&req2, None, 3_500, None)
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
        .enroll_device(&req3, Some(&mut invites), 4_500, None)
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
    sign_as_approver(&mut req4, "dev-1", 1, &dev1_id);
    assert!(matches!(
        registry.enroll_device(&req4, None, 5_500, None),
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
