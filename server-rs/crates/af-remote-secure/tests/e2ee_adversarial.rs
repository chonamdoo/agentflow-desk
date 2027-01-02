use af_protocol::{
    REMOTE_CHALLENGE_LEN, REMOTE_CONTROL_FRAME_MAX_BYTES, REMOTE_HANDSHAKE_HASH_LEN,
    REMOTE_INNER_CHUNK_MAX_BYTES, REMOTE_PROTOCOL_VERSION, REMOTE_REPLAY_WINDOW_SIZE,
    REMOTE_RESUMPTION_TICKET_TTL_SECS, REMOTE_SESSION_ID_LEN, RedactedArray, RedactedBytes,
    RemoteAuthOkPayload, RemoteAuthPayload, RemoteDirection, RemoteFrameKind,
    RemoteResumeOkPayload, RemoteResumePayload, RemoteRole,
};
use af_remote_secure::{
    AuthExpectation, AuthVerifyParams, DeviceAllowlist, HandoverCoordinator, HostPin,
    IdentityKeypair, NoiseInitiator, NoiseResponder, NoiseStaticKeypair, PairedDeviceRecord,
    RekeyPolicy, ResumeOkExpectation, ResumptionTicketIssuer, ResumptionTicketKey, SecureError,
    SecureTransport, SequenceTracker, TicketIssueRequest, TicketScope, TransportAad,
    UnauthenticatedTransport, auth_signing_transcript, build_prologue, resume_signing_transcript,
    verify_auth_payload, verify_resume_signature,
};

struct TestFixture {
    host_id: String,
    host_key_epoch: u64,
    host_noise: NoiseStaticKeypair,
    host_identity: IdentityKeypair,
    device_id: String,
    device_noise: NoiseStaticKeypair,
    device_identity: IdentityKeypair,
    allowlist: DeviceAllowlist,
    host_pin: HostPin,
}

impl TestFixture {
    fn new() -> Self {
        let host_id = "host-seoul-1".to_owned();
        let host_key_epoch = 3;
        let host_noise = NoiseStaticKeypair::generate().unwrap();
        let host_identity = IdentityKeypair::generate().unwrap();
        let device_id = "dev-iphone-1".to_owned();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        let mut allowlist = DeviceAllowlist::new();
        allowlist
            .register(PairedDeviceRecord {
                device_id: device_id.clone(),
                device_key_epoch: 1,
                permission_epoch: 1,
                identity_public_key: device_identity.public_key(),
                noise_static_public_key: *device_noise.public_key(),
                role: RemoteRole::MobileStandard,
                allowed_project_ids: vec!["proj-1".to_owned()],
                revoked: false,
            })
            .unwrap();
        let host_pin = HostPin::new(
            host_id.clone(),
            host_key_epoch,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        Self {
            host_id,
            host_key_epoch,
            host_noise,
            host_identity,
            device_id,
            device_noise,
            device_identity,
            allowlist,
            host_pin,
        }
    }

    fn unauthenticated_handshake(
        &self,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        now_secs: u64,
        policy: RekeyPolicy,
    ) -> (
        UnauthenticatedTransport,
        UnauthenticatedTransport,
        [u8; REMOTE_HANDSHAKE_HASH_LEN],
    ) {
        let mut initiator = NoiseInitiator::new(&self.device_noise, self.host_pin.clone()).unwrap();
        let msg1 = initiator.write_msg1().unwrap();
        let responder =
            NoiseResponder::new(&self.host_noise, self.host_id.clone(), self.host_key_epoch)
                .unwrap();
        let (verified_responder, verified_peer) =
            responder.read_msg1(&msg1, &self.allowlist).unwrap();
        assert_eq!(verified_peer.device.device_id, self.device_id);
        let (msg2, server_transport, server_hash) = verified_responder
            .write_msg2(session_id, 1, now_secs, policy)
            .unwrap();
        let (client_transport, client_hash) = initiator
            .read_msg2(&msg2, session_id, 1, now_secs, policy)
            .unwrap();
        assert_eq!(client_hash, server_hash);
        (client_transport, server_transport, client_hash)
    }

    fn signed_auth(
        &self,
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
        connection_id: &str,
        session_generation: u64,
        challenge: [u8; REMOTE_CHALLENGE_LEN],
    ) -> RemoteAuthPayload {
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch: self.host_key_epoch,
            device_id: self.device_id.clone(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(handshake_hash),
            connection_id: connection_id.to_owned(),
            session_generation,
            challenge: RedactedArray(challenge),
            expires_at_ms: 10_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(self.device_identity.sign(&transcript).unwrap().to_vec());
        auth
    }

    fn signed_resume(
        &self,
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
        ticket: af_protocol::RemoteResumptionTicketEnvelope,
        last_client_seq: u64,
        last_server_seq: u64,
    ) -> RemoteResumePayload {
        let mut resume = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch: self.host_key_epoch,
            device_id: self.device_id.clone(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            ticket,
            last_client_seq,
            last_server_seq,
            noise_handshake_hash: RedactedArray(handshake_hash),
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = resume_signing_transcript(&resume).unwrap();
        resume.signature = RedactedBytes(self.device_identity.sign(&transcript).unwrap().to_vec());
        resume
    }

    fn handshake(
        &self,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        now_secs: u64,
        policy: RekeyPolicy,
    ) -> (
        SecureTransport,
        SecureTransport,
        [u8; REMOTE_HANDSHAKE_HASH_LEN],
    ) {
        let (client_unauth, server_unauth, handshake_hash) =
            self.unauthenticated_handshake(session_id, now_secs, policy);
        let challenge = [0x42; REMOTE_CHALLENGE_LEN];
        let auth = self.signed_auth(handshake_hash, "conn-1", 1, challenge);
        let peer = self.allowlist.get(&self.device_id).unwrap();
        let mut server = server_unauth
            .complete_auth(
                &auth,
                &AuthExpectation {
                    host_id: &self.host_id,
                    host_key_epoch: self.host_key_epoch,
                    connection_id: "conn-1",
                    session_generation: 1,
                    challenge: &challenge,
                    peer_device: peer,
                    now_ms: 5_000,
                },
            )
            .unwrap();
        let auth_ok = RemoteAuthOkPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch: self.host_key_epoch,
            device_id: self.device_id.clone(),
            device_key_epoch: 1,
            role: RemoteRole::MobileStandard,
            allowed_project_ids: vec!["proj-1".to_owned()],
            project_scope_restricted: true,
            connection_generation: 1,
            server_seq: 0,
            resumption_ticket: None,
        };
        let auth_ok_ct = server
            .encrypt_frame(
                RemoteFrameKind::AuthOk,
                0,
                0,
                &auth_ok.encode().unwrap(),
                now_secs,
            )
            .unwrap();
        let (client, decrypted_auth_ok) = client_unauth
            .complete_initiator_auth_ok(
                &auth_ok_ct,
                &self.host_id,
                self.host_key_epoch,
                &self.device_id,
                1,
            )
            .unwrap();
        assert_eq!(decrypted_auth_ok.payload(), &auth_ok);
        assert_eq!(
            decrypted_auth_ok.connection_generation(),
            auth_ok.connection_generation
        );
        (client, server, handshake_hash)
    }
}

#[test]
fn pre_auth_blocks_business_frames_and_completes_typestate_handshake() {
    let fixture = TestFixture::new();
    let (mut client_unauth, mut server_unauth, handshake_hash) = fixture.unauthenticated_handshake(
        [0x11; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );

    assert_eq!(
        client_unauth.encrypt_control_frame(RemoteFrameKind::HttpOpen, b"sneak", 1_000),
        Err(SecureError::UnauthenticatedFrame)
    );
    assert_eq!(
        server_unauth.encrypt_control_frame(RemoteFrameKind::Auth, b"wrong-dir", 1_000),
        Err(SecureError::UnauthenticatedFrame)
    );

    let challenge = [0x42; REMOTE_CHALLENGE_LEN];
    let auth = fixture.signed_auth(handshake_hash, "conn-1", 1, challenge);
    let auth_ct = client_unauth
        .encrypt_control_frame(RemoteFrameKind::Auth, b"auth-payload", 1_000)
        .unwrap();
    let auth_frame = server_unauth.decrypt_control_frame(&auth_ct).unwrap();
    assert_eq!(auth_frame.header.kind, RemoteFrameKind::Auth);

    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();
    let mut server = server_unauth
        .complete_auth(
            &auth,
            &AuthExpectation {
                host_id: &fixture.host_id,
                host_key_epoch: fixture.host_key_epoch,
                connection_id: "conn-1",
                session_generation: 1,
                challenge: &challenge,
                peer_device: peer,
                now_ms: 5_000,
            },
        )
        .unwrap();

    let auth_ok = RemoteAuthOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        host_key_epoch: fixture.host_key_epoch,
        device_id: fixture.device_id.clone(),
        device_key_epoch: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-1".to_owned()],
        project_scope_restricted: true,
        connection_generation: 1,
        server_seq: 0,
        resumption_ticket: None,
    };
    let auth_ok_ct = server
        .encrypt_frame(
            RemoteFrameKind::AuthOk,
            0,
            0,
            &auth_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    let (mut client, decrypted_auth_ok) = client_unauth
        .complete_initiator_auth_ok(
            &auth_ok_ct,
            &fixture.host_id,
            fixture.host_key_epoch,
            &fixture.device_id,
            1,
        )
        .unwrap();
    assert_eq!(decrypted_auth_ok.payload(), &auth_ok);

    let (mut rogue_client, mut victim_server, _) =
        fixture.handshake([0x12; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let (mut client_unauth2, mut server_unauth2, _) = fixture.unauthenticated_handshake(
        [0x13; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let forged_ct = rogue_client
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 1, b"GET /api", 1_000)
        .unwrap();
    assert_eq!(
        server_unauth2.decrypt_control_frame(&forged_ct),
        Err(SecureError::DecryptFailed)
    );
    assert!(server_unauth2.is_closed());
    assert_eq!(
        server_unauth2.handshake_hash(),
        &[0u8; REMOTE_HANDSHAKE_HASH_LEN]
    );
    client_unauth2.close();
    assert!(client_unauth2.is_closed());
    assert_eq!(
        client_unauth2.handshake_hash(),
        &[0u8; REMOTE_HANDSHAKE_HASH_LEN]
    );
    assert!(victim_server.decrypt_frame(&forged_ct).is_ok());

    assert_eq!(client.sending_nonce(), 1);
    let ct1 = client
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 1, b"GET /api/snapshot", 1_000)
        .unwrap();
    assert_eq!(client.sending_nonce(), 2);
    let ct2 = client
        .encrypt_frame(RemoteFrameKind::Ping, 0, 0, b"ping-1", 1_000)
        .unwrap();
    assert_eq!(client.sending_nonce(), 3);

    let pt1 = server.decrypt_frame(&ct1).unwrap();
    assert_eq!(pt1.header.kind, RemoteFrameKind::HttpOpen);
    assert_eq!(pt1.payload, b"GET /api/snapshot");
    assert_eq!(pt1.header.sequence, 2);

    let pt2 = server
        .decrypt_expected_control_frame(RemoteFrameKind::Ping, &ct2)
        .unwrap();
    assert_eq!(pt2.payload, b"ping-1");
    assert_eq!(pt2.header.sequence, 3);

    let reply_ct = server
        .encrypt_frame(RemoteFrameKind::Pong, 0, 0, b"pong-1", 1_000)
        .unwrap();
    let reply_pt = client.decrypt_frame(&reply_ct).unwrap();
    assert_eq!(reply_pt.header.kind, RemoteFrameKind::Pong);
    assert_eq!(reply_pt.payload, b"pong-1");
    assert_eq!(server.recv_highest_seq(), Some(3));
    assert_eq!(client.recv_highest_seq(), Some(2));
}

#[test]
fn wrong_revoked_downgraded_and_mismatched_keys_rejected() {
    let mut fixture = TestFixture::new();
    let bad_zero_priv = NoiseStaticKeypair::from_parts([0u8; 32], *fixture.host_noise.public_key());
    assert_eq!(
        bad_zero_priv.unwrap_err(),
        SecureError::InvalidKey("x25519_private_zero")
    );
    let other_noise = NoiseStaticKeypair::generate().unwrap();
    assert_eq!(
        NoiseStaticKeypair::from_parts([1u8; 32], [0u8; 32]).unwrap_err(),
        SecureError::InvalidKey("x25519_public_zero")
    );
    assert_eq!(
        NoiseStaticKeypair::from_parts([1u8; 32], *other_noise.public_key()).unwrap_err(),
        SecureError::InvalidKey("x25519_keypair_mismatch")
    );

    let dup_identity = IdentityKeypair::generate().unwrap();
    assert_eq!(
        fixture.allowlist.register(PairedDeviceRecord {
            device_id: "dev-clone".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            identity_public_key: dup_identity.public_key(),
            noise_static_public_key: *fixture.device_noise.public_key(),
            role: RemoteRole::MobileReadonly,
            allowed_project_ids: vec![],
            revoked: false,
        }),
        Err(SecureError::InvalidKey("duplicate_noise_key"))
    );

    let mut updated = fixture.allowlist.get(&fixture.device_id).unwrap().clone();
    updated.device_key_epoch = 2;
    updated.permission_epoch = 2;
    fixture.allowlist.register(updated.clone()).unwrap();
    updated.device_key_epoch = 1;
    assert_eq!(
        fixture.allowlist.register(updated.clone()),
        Err(SecureError::DeviceEpochMismatch)
    );
    updated.device_key_epoch = 2;
    updated.permission_epoch = 1;
    assert_eq!(
        fixture.allowlist.register(updated.clone()),
        Err(SecureError::PermissionEpochMismatch)
    );

    let rogue_device_noise = NoiseStaticKeypair::generate().unwrap();
    let mut rogue_init =
        NoiseInitiator::new(&rogue_device_noise, fixture.host_pin.clone()).unwrap();
    let rogue_msg1 = rogue_init.write_msg1().unwrap();
    let responder = NoiseResponder::new(
        &fixture.host_noise,
        fixture.host_id.clone(),
        fixture.host_key_epoch,
    )
    .unwrap();
    assert_eq!(
        responder.read_msg1(&rogue_msg1, &fixture.allowlist).err(),
        Some(SecureError::UnauthorizedPeerKey)
    );

    let wrong_host_noise = NoiseStaticKeypair::generate().unwrap();
    let wrong_pin = HostPin::new(
        fixture.host_id.clone(),
        fixture.host_key_epoch,
        fixture.host_identity.public_key(),
        *wrong_host_noise.public_key(),
    )
    .unwrap();
    let mut wrong_host_init = NoiseInitiator::new(&fixture.device_noise, wrong_pin).unwrap();
    let wrong_host_msg1 = wrong_host_init.write_msg1().unwrap();
    let responder2 = NoiseResponder::new(
        &fixture.host_noise,
        fixture.host_id.clone(),
        fixture.host_key_epoch,
    )
    .unwrap();
    assert_eq!(
        responder2
            .read_msg1(&wrong_host_msg1, &fixture.allowlist)
            .err(),
        Some(SecureError::HandshakeFailed)
    );

    assert_eq!(
        fixture
            .host_pin
            .verify_host(
                &fixture.host_id,
                fixture.host_key_epoch - 1,
                fixture.host_noise.public_key()
            )
            .unwrap_err(),
        SecureError::HostEpochDowngrade
    );

    let new_epoch = fixture.allowlist.revoke_device(&fixture.device_id).unwrap();
    assert_eq!(new_epoch, 3);
    assert_eq!(
        fixture.allowlist.register(PairedDeviceRecord {
            device_key_epoch: 4,
            permission_epoch: 4,
            revoked: false,
            ..updated
        }),
        Err(SecureError::DeviceRevoked)
    );

    let mut revoked_init =
        NoiseInitiator::new(&fixture.device_noise, fixture.host_pin.clone()).unwrap();
    let revoked_msg1 = revoked_init.write_msg1().unwrap();
    let responder3 = NoiseResponder::new(
        &fixture.host_noise,
        fixture.host_id.clone(),
        fixture.host_key_epoch,
    )
    .unwrap();
    assert_eq!(
        responder3
            .read_msg1(&revoked_msg1, &fixture.allowlist)
            .err(),
        Some(SecureError::DeviceRevoked)
    );
}

#[test]
fn non_empty_handshake_payload_rejected() {
    let fixture = TestFixture::new();
    let prologue = build_prologue(&fixture.host_id, fixture.host_key_epoch).unwrap();
    let params: snow::params::NoiseParams = af_protocol::REMOTE_NOISE_PATTERN.parse().unwrap();
    let resolver = Box::new(snow::resolvers::FallbackResolver::new(
        Box::new(snow::resolvers::RingResolver),
        Box::new(snow::resolvers::DefaultResolver),
    ));
    let raw_kp = snow::Builder::with_resolver(params.clone(), resolver)
        .generate_keypair()
        .unwrap();
    let resolver2 = Box::new(snow::resolvers::FallbackResolver::new(
        Box::new(snow::resolvers::RingResolver),
        Box::new(snow::resolvers::DefaultResolver),
    ));
    let mut bad_init = snow::Builder::with_resolver(params, resolver2)
        .local_private_key(&raw_kp.private)
        .unwrap()
        .remote_public_key(fixture.host_noise.public_key())
        .unwrap()
        .prologue(&prologue)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut msg1 = [0u8; 256];
    let len = bad_init.write_message(b"0rtt-attack", &mut msg1).unwrap();
    let responder = NoiseResponder::new(
        &fixture.host_noise,
        fixture.host_id.clone(),
        fixture.host_key_epoch,
    )
    .unwrap();
    assert_eq!(
        responder.read_msg1(&msg1[..len], &fixture.allowlist).err(),
        Some(SecureError::HandshakePayloadForbidden)
    );
}

#[test]
fn auth_binding_negative_cases_and_debug_redaction() {
    let fixture = TestFixture::new();
    let (_, _, handshake_hash) =
        fixture.handshake([0x66; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let challenge = [0x77; REMOTE_CHALLENGE_LEN];
    let auth = fixture.signed_auth(handshake_hash, "conn-neg", 5, challenge);
    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();

    let base = AuthVerifyParams {
        host_id: &fixture.host_id,
        host_key_epoch: fixture.host_key_epoch,
        handshake_hash: &handshake_hash,
        connection_id: "conn-neg",
        session_generation: 5,
        challenge: &challenge,
        peer_device: peer,
        now_ms: 5_000,
    };
    verify_auth_payload(&auth, &base).unwrap();

    assert_eq!(
        verify_auth_payload(
            &auth,
            &AuthVerifyParams {
                connection_id: "conn-other",
                ..base
            },
        ),
        Err(SecureError::AuthBindingMismatch("connectionId"))
    );
    assert_eq!(
        verify_auth_payload(
            &auth,
            &AuthVerifyParams {
                session_generation: 6,
                ..base
            },
        ),
        Err(SecureError::AuthBindingMismatch("sessionGeneration"))
    );

    let mut wrong_sig = auth.clone();
    wrong_sig.signature.0[0] ^= 0x01;
    assert_eq!(
        verify_auth_payload(&wrong_sig, &base),
        Err(SecureError::SignatureInvalid)
    );
    assert_eq!(
        verify_auth_payload(
            &auth,
            &AuthVerifyParams {
                now_ms: 10_000,
                ..base
            },
        ),
        Err(SecureError::AuthExpired)
    );
    let wrong_hash = [0x99; REMOTE_HANDSHAKE_HASH_LEN];
    assert_eq!(
        verify_auth_payload(
            &auth,
            &AuthVerifyParams {
                handshake_hash: &wrong_hash,
                ..base
            },
        ),
        Err(SecureError::AuthBindingMismatch("noiseHandshakeHash"))
    );
    let wrong_challenge = [0x88; REMOTE_CHALLENGE_LEN];
    assert_eq!(
        verify_auth_payload(
            &auth,
            &AuthVerifyParams {
                challenge: &wrong_challenge,
                ..base
            },
        ),
        Err(SecureError::AuthBindingMismatch("challenge"))
    );
    let rogue_identity = IdentityKeypair::generate().unwrap();
    let mut rogue_peer = peer.clone();
    rogue_peer.identity_public_key = rogue_identity.public_key();
    assert_eq!(
        verify_auth_payload(
            &auth,
            &AuthVerifyParams {
                peer_device: &rogue_peer,
                ..base
            },
        ),
        Err(SecureError::SignatureInvalid)
    );

    assert!(format!("{:?}", fixture.host_noise).contains("REDACTED"));
    assert!(format!("{:?}", fixture.host_identity).contains("REDACTED"));
    assert!(format!("{auth:?}").contains("REDACTED"));
}

#[test]
fn tampered_ciphertext_aad_replay_and_close_zeroize() {
    let fixture = TestFixture::new();
    let (mut client, mut server, _) =
        fixture.handshake([0x22; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let mut ct = client
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, b"secret-payload", 1_000)
        .unwrap();
    let last = ct.len() - 1;
    ct[last] ^= 0x01;
    assert_eq!(server.decrypt_frame(&ct), Err(SecureError::DecryptFailed));
    assert!(server.is_closed());
    assert_eq!(server.session_id(), &[0u8; REMOTE_SESSION_ID_LEN]);
    let follow_up = client
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, b"after-tamper", 1_000)
        .unwrap();
    assert_eq!(
        server.decrypt_frame(&follow_up),
        Err(SecureError::SessionClosed)
    );

    let (mut client2, mut server2, _) =
        fixture.handshake([0x23; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let ct_valid = client2
        .encrypt_frame(RemoteFrameKind::WsText, 0, 3, b"hello", 1_000)
        .unwrap();
    assert_eq!(
        server2.decrypt_expected_control_frame(RemoteFrameKind::WsBinary, &ct_valid),
        Err(SecureError::FrameTypeMismatch)
    );
    assert!(server2.is_closed());
    assert_eq!(server2.session_id(), &[0u8; REMOTE_SESSION_ID_LEN]);

    let (mut client3, mut server3, _) =
        fixture.handshake([0x24; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let ct_first = client3
        .encrypt_frame(RemoteFrameKind::WsText, 0, 3, b"first", 1_000)
        .unwrap();
    assert!(server3.decrypt_frame(&ct_first).is_ok());
    assert_eq!(
        server3.decrypt_frame(&ct_first),
        Err(SecureError::DecryptFailed)
    );
    assert!(server3.is_closed());

    let (mut client4, mut server4, _) =
        fixture.handshake([0x25; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let ct_sess4 = client4
        .encrypt_frame(RemoteFrameKind::WsText, 0, 3, b"cross-session", 1_000)
        .unwrap();
    let (_, mut server5, _) =
        fixture.handshake([0x26; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    assert_eq!(
        server5.decrypt_frame(&ct_sess4),
        Err(SecureError::DecryptFailed)
    );
    assert!(server4.decrypt_frame(&ct_sess4).is_ok());

    let aad_a = TransportAad {
        session_id: [1; REMOTE_SESSION_ID_LEN],
        epoch: 1,
        direction: RemoteDirection::ClientToHost,
    }
    .encode();
    let aad_b = TransportAad {
        session_id: [1; REMOTE_SESSION_ID_LEN],
        epoch: 1,
        direction: RemoteDirection::HostToClient,
    }
    .encode();
    assert_ne!(aad_a, aad_b);
}

#[test]
fn truncated_and_oversized_frames_rejected() {
    let fixture = TestFixture::new();
    let (mut client, mut server, _) =
        fixture.handshake([0x33; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());

    let oversized_chunk = vec![0xaa; REMOTE_INNER_CHUNK_MAX_BYTES + 1];
    assert!(matches!(
        client.encrypt_frame(RemoteFrameKind::HttpData, 0, 1, &oversized_chunk, 1_000),
        Err(SecureError::Wire(_))
    ));

    let oversized_ctrl = vec![0xbb; REMOTE_CONTROL_FRAME_MAX_BYTES + 1];
    assert!(matches!(
        client.encrypt_frame(RemoteFrameKind::Ping, 0, 0, &oversized_ctrl, 1_000),
        Err(SecureError::Wire(_))
    ));

    let max_chunk = vec![0xcc; REMOTE_INNER_CHUNK_MAX_BYTES];
    let ct = client
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, &max_chunk, 1_000)
        .unwrap();
    let pt = server.decrypt_frame(&ct).unwrap();
    assert_eq!(pt.payload.len(), REMOTE_INNER_CHUNK_MAX_BYTES);

    assert_eq!(
        server.decrypt_frame(&ct[..10]),
        Err(SecureError::DecryptFailed)
    );
    assert!(server.is_closed());
}

#[test]
fn deterministic_rekey_and_age_based_rekey_control_frame() {
    let fixture = TestFixture::new();
    let msg_policy = RekeyPolicy {
        max_messages: 2,
        max_bytes: 1_024,
        max_age_secs: 30,
    };
    let (mut client, mut server, _) =
        fixture.handshake([0x44; REMOTE_SESSION_ID_LEN], 100, msg_policy);

    assert_eq!(
        client.encrypt_frame(RemoteFrameKind::Rekey, 0, 0, &2u64.to_be_bytes(), 100),
        Err(SecureError::FrameTypeMismatch)
    );
    assert_eq!(
        SecureError::FrameTypeMismatch.to_string(),
        "unexpected decrypted frame type"
    );

    let m1 = client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"m1", 100)
        .unwrap();
    let m2 = client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"m2", 100)
        .unwrap();
    assert_eq!(
        client.encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"m3", 100),
        Err(SecureError::RekeyRequired)
    );
    assert_eq!(server.decrypt_frame(&m1).unwrap().payload, b"m1");
    assert_eq!(server.decrypt_frame(&m2).unwrap().payload, b"m2");

    let nonce_before = client.sending_nonce();
    let (rekey_msg_ct, epoch2) = client.initiate_rekey(101).unwrap();
    assert_eq!(epoch2, 2);
    assert_eq!(client.sending_nonce(), nonce_before + 1);
    let rekey_msg_frame = server.decrypt_frame(&rekey_msg_ct).unwrap();
    assert_eq!(rekey_msg_frame.header.kind, RemoteFrameKind::Rekey);
    assert_eq!(server.recv_epoch(), 2);

    let m3 = client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"m3", 101)
        .unwrap();
    assert_eq!(server.decrypt_frame(&m3).unwrap().payload, b"m3");

    assert_eq!(
        client.encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"stale-age", 131),
        Err(SecureError::RekeyRequired)
    );

    let (rekey_age_ct, epoch3) = client.initiate_rekey(131).unwrap();
    assert_eq!(epoch3, 3);
    let rekey_age_frame = server.decrypt_frame(&rekey_age_ct).unwrap();
    assert_eq!(rekey_age_frame.header.kind, RemoteFrameKind::Rekey);
    assert_eq!(server.recv_epoch(), 3);
    let after_age_rekey = client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"epoch-3", 132)
        .unwrap();
    assert_eq!(
        server.decrypt_frame(&after_age_rekey).unwrap().payload,
        b"epoch-3"
    );

    let byte_policy = RekeyPolicy {
        max_messages: 100,
        max_bytes: 1_024,
        max_age_secs: 60,
    };
    let (mut bclient, mut bserver, _) =
        fixture.handshake([0x45; REMOTE_SESSION_ID_LEN], 200, byte_policy);
    let chunk_a = vec![0x11u8; 512];
    let chunk_b = vec![0x22u8; 512];
    let b1 = bclient
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, &chunk_a, 200)
        .unwrap();
    let b2 = bclient
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, &chunk_b, 200)
        .unwrap();
    assert_eq!(
        bclient.encrypt_frame(RemoteFrameKind::HttpData, 0, 1, b"x", 200),
        Err(SecureError::RekeyRequired)
    );
    assert_eq!(bserver.decrypt_frame(&b1).unwrap().payload, chunk_a);
    assert_eq!(bserver.decrypt_frame(&b2).unwrap().payload, chunk_b);

    let (rekey_byte_ct, b_epoch2) = bclient.initiate_rekey(201).unwrap();
    assert_eq!(b_epoch2, 2);
    let rekey_byte_frame = bserver.decrypt_frame(&rekey_byte_ct).unwrap();
    assert_eq!(rekey_byte_frame.header.kind, RemoteFrameKind::Rekey);
    assert_eq!(bserver.recv_epoch(), 2);
    let b3 = bclient
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, b"after-bytes", 202)
        .unwrap();
    assert_eq!(bserver.decrypt_frame(&b3).unwrap().payload, b"after-bytes");

    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();
    let permissive = RekeyPolicy {
        max_messages: 10,
        max_bytes: 1_024,
        max_age_secs: 60,
    };
    let strict = RekeyPolicy {
        max_messages: 1,
        max_bytes: 1_024,
        max_age_secs: 60,
    };
    let mut init = NoiseInitiator::new(&fixture.device_noise, fixture.host_pin.clone()).unwrap();
    let msg1 = init.write_msg1().unwrap();
    let resp = NoiseResponder::new(
        &fixture.host_noise,
        fixture.host_id.clone(),
        fixture.host_key_epoch,
    )
    .unwrap();
    let (vresp, _) = resp.read_msg1(&msg1, &fixture.allowlist).unwrap();
    let (msg2, s_unauth, s_hash) = vresp
        .write_msg2([0x46; REMOTE_SESSION_ID_LEN], 1, 300, strict)
        .unwrap();
    let (c_unauth, c_hash) = init
        .read_msg2(&msg2, [0x46; REMOTE_SESSION_ID_LEN], 1, 300, permissive)
        .unwrap();
    assert_eq!(c_hash, s_hash);
    let challenge = [0x51; REMOTE_CHALLENGE_LEN];
    let auth = fixture.signed_auth(c_hash, "conn-asym", 1, challenge);
    let mut strict_server = s_unauth
        .complete_auth(
            &auth,
            &AuthExpectation {
                host_id: &fixture.host_id,
                host_key_epoch: fixture.host_key_epoch,
                connection_id: "conn-asym",
                session_generation: 1,
                challenge: &challenge,
                peer_device: peer,
                now_ms: 5_000,
            },
        )
        .unwrap();
    let auth_ok = RemoteAuthOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        host_key_epoch: fixture.host_key_epoch,
        device_id: fixture.device_id.clone(),
        device_key_epoch: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-1".to_owned()],
        project_scope_restricted: true,
        connection_generation: 1,
        server_seq: 0,
        resumption_ticket: None,
    };
    let auth_ok_ct = strict_server
        .encrypt_frame(
            RemoteFrameKind::AuthOk,
            0,
            0,
            &auth_ok.encode().unwrap(),
            300,
        )
        .unwrap();
    let (mut perm_client, _) = c_unauth
        .complete_initiator_auth_ok(
            &auth_ok_ct,
            &fixture.host_id,
            fixture.host_key_epoch,
            &fixture.device_id,
            1,
        )
        .unwrap();
    let f1 = perm_client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"first", 300)
        .unwrap();
    assert_eq!(strict_server.decrypt_frame(&f1).unwrap().payload, b"first");
    let f2 = perm_client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"no-rekey", 300)
        .unwrap();
    assert_eq!(
        strict_server.decrypt_frame(&f2),
        Err(SecureError::RekeyRequired)
    );
    assert!(strict_server.is_closed());
    assert_eq!(strict_server.session_id(), &[0u8; REMOTE_SESSION_ID_LEN]);
}

#[test]
fn resumption_ticket_epochs_cap_clock_rollback_and_handover() {
    let fixture = TestFixture::new();
    let raw_key = [0x4f; 32];
    let key = ResumptionTicketKey::from_bytes(raw_key).unwrap();
    let mut issuer = ResumptionTicketIssuer::new(
        fixture.host_id.clone(),
        key,
        REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap()
    .with_max_consumed(2)
    .unwrap();

    let scope = TicketScope {
        device_id: &fixture.device_id,
        host_id: &fixture.host_id,
        host_key_epoch: fixture.host_key_epoch,
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::MobileStandard,
    };

    let ticket = issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 10,
            server_seq: 25,
            now_ms: 1_000,
        })
        .unwrap();

    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &TicketScope {
                host_id: "other-host",
                ..scope
            },
            2_000
        ),
        Err(SecureError::TicketMismatch("hostId"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &TicketScope {
                host_key_epoch: fixture.host_key_epoch + 1,
                ..scope
            },
            2_000
        ),
        Err(SecureError::TicketMismatch("hostKeyEpoch"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &TicketScope {
                device_id: "other-device",
                ..scope
            },
            2_000
        ),
        Err(SecureError::TicketMismatch("deviceId"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &TicketScope {
                device_key_epoch: 2,
                ..scope
            },
            2_000
        ),
        Err(SecureError::TicketMismatch("deviceKeyEpoch"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &TicketScope {
                permission_epoch: 2,
                ..scope
            },
            2_000
        ),
        Err(SecureError::TicketMismatch("permissionEpoch"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &TicketScope {
                role: RemoteRole::MobileReadonly,
                ..scope
            },
            2_000
        ),
        Err(SecureError::TicketMismatch("role"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &scope,
            1_000 + REMOTE_RESUMPTION_TICKET_TTL_SECS * 1_000
        ),
        Err(SecureError::TicketExpired)
    );
    assert_eq!(
        issuer.consume_ticket(&ticket, &scope, 2_000),
        Err(SecureError::TicketExpired)
    );

    let mut fresh_issuer = ResumptionTicketIssuer::new(
        fixture.host_id.clone(),
        ResumptionTicketKey::from_bytes(raw_key).unwrap(),
        REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap()
    .with_max_consumed(2)
    .unwrap();

    let t1 = fresh_issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 10,
            server_seq: 25,
            now_ms: 1_000,
        })
        .unwrap();
    let t2 = fresh_issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 11,
            server_seq: 26,
            now_ms: 2_000,
        })
        .unwrap();
    let t3 = fresh_issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 12,
            server_seq: 27,
            now_ms: 3_000,
        })
        .unwrap();

    let mut swapped_id = t1.clone();
    swapped_id.ticket_id.0[0] ^= 0xff;
    assert_eq!(
        fresh_issuer.consume_ticket(&swapped_id, &scope, 2_000),
        Err(SecureError::TicketInvalid)
    );

    let verified1 = fresh_issuer.consume_ticket(&t1, &scope, 2_000).unwrap();
    assert_eq!(verified1.client_seq, 10);
    assert_eq!(verified1.server_seq, 25);

    fresh_issuer.rotate_key(ResumptionTicketKey::from_bytes(raw_key).unwrap());
    assert_eq!(
        fresh_issuer.consume_ticket(&t1, &scope, 2_500),
        Err(SecureError::TicketReplayed)
    );

    fresh_issuer.consume_ticket(&t2, &scope, 3_000).unwrap();
    assert_eq!(fresh_issuer.consumed_count(), 2);
    assert_eq!(
        fresh_issuer.consume_ticket(&t3, &scope, 3_500),
        Err(SecureError::TicketCacheFull)
    );

    let t1_exp = 1_000 + REMOTE_RESUMPTION_TICKET_TTL_SECS * 1_000;
    let t4 = fresh_issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 12,
            server_seq: 28,
            now_ms: t1_exp,
        })
        .unwrap();
    fresh_issuer.consume_ticket(&t4, &scope, t1_exp).unwrap();
    assert_eq!(fresh_issuer.consumed_count(), 2);

    let (_, _, resume_hash) =
        fixture.handshake([0x55; REMOTE_SESSION_ID_LEN], 3_000, RekeyPolicy::default());
    let mut resume_payload = RemoteResumePayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        host_key_epoch: fixture.host_key_epoch,
        device_id: fixture.device_id.clone(),
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::MobileStandard,
        ticket: t3.clone(),
        last_client_seq: 12,
        last_server_seq: 28,
        noise_handshake_hash: RedactedArray(resume_hash),
        signature: RedactedBytes(Vec::new()),
    };
    let r_transcript = resume_signing_transcript(&resume_payload).unwrap();
    resume_payload.signature = RedactedBytes(
        fixture
            .device_identity
            .sign(&r_transcript)
            .unwrap()
            .to_vec(),
    );
    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();
    verify_resume_signature(
        &resume_payload,
        &fixture.host_id,
        fixture.host_key_epoch,
        &resume_hash,
        peer,
    )
    .unwrap();

    let mut handover = HandoverCoordinator::new(41);
    handover.advance_client_seq(41, 12).unwrap();
    handover.advance_server_seq(41, 30).unwrap();
    assert!(handover.is_write_allowed(41));
    assert_eq!(
        handover.activate_candidate(40, 42),
        Err(SecureError::StaleGeneration)
    );
    assert_eq!(
        handover.activate_candidate(41, 41),
        Err(SecureError::StaleGeneration)
    );
    assert_eq!(handover.activate_candidate(41, 42).unwrap(), 42);
    assert!(!handover.is_write_allowed(41));
    assert_eq!(
        handover.advance_client_seq(41, 13),
        Err(SecureError::StaleGeneration)
    );
    handover.advance_client_seq(42, 13).unwrap();
    assert!(!handover.apply_resumed_cursor(&verified1, 13, 30).unwrap());
    assert!(handover.apply_resumed_cursor(&verified1, 12, 28).unwrap());
    assert!(handover.apply_resumed_cursor(&verified1, 14, 30).unwrap());
    assert_eq!(
        handover.apply_resumed_cursor(&verified1, 13, 31),
        Err(SecureError::SequenceOutOfWindow)
    );
    assert_eq!(
        handover.apply_resumed_cursor(&verified1, 9, 28),
        Err(SecureError::SequenceOutOfWindow)
    );

    fresh_issuer.invalidate_all().unwrap();
    assert_eq!(
        fresh_issuer.consume_ticket(&t3, &scope, t1_exp + 1),
        Err(SecureError::TicketInvalid)
    );
}

#[test]
fn sequence_tracker_rejects_replay_and_out_of_window() {
    let mut tracker = SequenceTracker::new();
    tracker.accept(1).unwrap();
    tracker.accept(2).unwrap();
    assert_eq!(tracker.accept(2), Err(SecureError::ReplayDetected));
    assert_eq!(tracker.accept(1), Err(SecureError::ReplayDetected));

    tracker.accept(100).unwrap();
    assert_eq!(
        tracker.accept(100 - REMOTE_REPLAY_WINDOW_SIZE),
        Err(SecureError::SequenceOutOfWindow)
    );
    tracker.accept(100 - REMOTE_REPLAY_WINDOW_SIZE + 1).unwrap();
    assert_eq!(
        tracker.accept(100 - REMOTE_REPLAY_WINDOW_SIZE + 1),
        Err(SecureError::ReplayDetected)
    );
}

#[test]
fn typestate_resume_consumes_ticket_and_initiator_decrypts_server_ok() {
    let fixture = TestFixture::new();
    let key = ResumptionTicketKey::from_bytes([0x61; 32]).unwrap();
    let mut issuer = ResumptionTicketIssuer::new(
        fixture.host_id.clone(),
        key,
        REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap();
    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();

    let ticket = issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 4,
            server_seq: 9,
            now_ms: 1_000,
        })
        .unwrap();

    let (mut bad_sig_c, bad_sig_s, bad_sig_hash) = fixture.unauthenticated_handshake(
        [0x71; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let mut bad_sig_resume = fixture.signed_resume(bad_sig_hash, ticket.clone(), 4, 9);
    bad_sig_resume.signature.0[0] ^= 0xff;
    let bad_sig_ct = bad_sig_c
        .encrypt_control_frame(
            RemoteFrameKind::Resume,
            &bad_sig_resume.encode().unwrap(),
            1_000,
        )
        .unwrap();
    assert_eq!(
        bad_sig_s
            .complete_resume(
                &bad_sig_ct,
                &fixture.host_id,
                fixture.host_key_epoch,
                peer,
                &mut issuer,
                2_000,
            )
            .unwrap_err(),
        SecureError::SignatureInvalid
    );
    assert_eq!(issuer.consumed_count(), 0);

    let (mut client_unauth, server_unauth, resume_hash) = fixture.unauthenticated_handshake(
        [0x72; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let resume = fixture.signed_resume(resume_hash, ticket.clone(), 4, 9);
    let resume_ct = client_unauth
        .encrypt_control_frame(RemoteFrameKind::Resume, &resume.encode().unwrap(), 1_000)
        .unwrap();
    let (mut server, decoded_resume, verified_ticket) = server_unauth
        .complete_resume(
            &resume_ct,
            &fixture.host_id,
            fixture.host_key_epoch,
            peer,
            &mut issuer,
            2_000,
        )
        .unwrap();
    assert_eq!(decoded_resume.last_client_seq, 4);
    assert_eq!(verified_ticket.server_seq, 9);
    assert_eq!(issuer.consumed_count(), 1);

    let next_ticket = issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 5,
            server_seq: 10,
            now_ms: 2_000,
        })
        .unwrap();
    let resume_ok = RemoteResumeOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        connection_generation: 2,
        acked_client_seq: 4,
        server_seq: 9,
        resync_required: false,
        next_ticket: next_ticket.clone(),
    };
    let resume_ok_ct = server
        .encrypt_frame(
            RemoteFrameKind::ResumeOk,
            0,
            0,
            &resume_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    let (mut client, verified_resume_ok) = client_unauth
        .complete_initiator_resume_ok(
            &resume_ok_ct,
            &ResumeOkExpectation {
                host_id: &fixture.host_id,
                host_key_epoch: fixture.host_key_epoch,
                device_id: &fixture.device_id,
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
            },
        )
        .unwrap();
    assert_eq!(verified_resume_ok.payload(), &resume_ok);
    assert_eq!(verified_resume_ok.handshake_hash(), &resume_hash);
    assert_eq!(
        verified_resume_ok.host_noise_pubkey(),
        fixture.host_noise.public_key()
    );
    assert_eq!(
        verified_resume_ok.resumed_ticket_id(),
        ticket.ticket_id.as_bytes()
    );
    let data_ct = client
        .encrypt_frame(RemoteFrameKind::Ping, 0, 0, b"resumed-ping", 1_001)
        .unwrap();
    assert_eq!(
        server.decrypt_frame(&data_ct).unwrap().payload,
        b"resumed-ping"
    );

    let (mut replay_c, replay_s, replay_hash) = fixture.unauthenticated_handshake(
        [0x73; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let replay_resume = fixture.signed_resume(replay_hash, ticket.clone(), 4, 9);
    let replay_ct = replay_c
        .encrypt_control_frame(
            RemoteFrameKind::Resume,
            &replay_resume.encode().unwrap(),
            1_000,
        )
        .unwrap();
    assert_eq!(
        replay_s
            .complete_resume(
                &replay_ct,
                &fixture.host_id,
                fixture.host_key_epoch,
                peer,
                &mut issuer,
                2_500,
            )
            .unwrap_err(),
        SecureError::TicketReplayed
    );

    let (mut epoch_c, epoch_s, epoch_hash) = fixture.unauthenticated_handshake(
        [0x74; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let epoch_resume = fixture.signed_resume(epoch_hash, next_ticket.clone(), 5, 10);
    let epoch_ct = epoch_c
        .encrypt_control_frame(
            RemoteFrameKind::Resume,
            &epoch_resume.encode().unwrap(),
            1_000,
        )
        .unwrap();
    let mut bumped_peer = peer.clone();
    bumped_peer.permission_epoch = 2;
    assert_eq!(
        epoch_s
            .complete_resume(
                &epoch_ct,
                &fixture.host_id,
                fixture.host_key_epoch,
                &bumped_peer,
                &mut issuer,
                2_600,
            )
            .unwrap_err(),
        SecureError::PermissionEpochMismatch
    );

    let (missing_c, _missing_s, _) = fixture.unauthenticated_handshake(
        [0x75; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    assert_eq!(
        missing_c
            .complete_initiator_auth_ok(
                &[],
                &fixture.host_id,
                fixture.host_key_epoch,
                &fixture.device_id,
                1,
            )
            .unwrap_err(),
        SecureError::DecryptFailed
    );

    let (wrong_kind_c, mut wrong_kind_s, _) = fixture.unauthenticated_handshake(
        [0x76; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let wrong_ok_ct = wrong_kind_s
        .encrypt_control_frame(
            RemoteFrameKind::ResumeOk,
            &resume_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    assert_eq!(
        wrong_kind_c
            .complete_initiator_auth_ok(
                &wrong_ok_ct,
                &fixture.host_id,
                fixture.host_key_epoch,
                &fixture.device_id,
                1,
            )
            .unwrap_err(),
        SecureError::FrameTypeMismatch
    );

    let (tampered_c, mut tampered_s, _) = fixture.unauthenticated_handshake(
        [0x77; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let mut tampered_ct = tampered_s
        .encrypt_control_frame(
            RemoteFrameKind::ResumeOk,
            &resume_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    let tail = tampered_ct.len() - 1;
    tampered_ct[tail] ^= 0x01;
    assert_eq!(
        tampered_c
            .complete_initiator_resume_ok(
                &tampered_ct,
                &ResumeOkExpectation {
                    host_id: &fixture.host_id,
                    host_key_epoch: fixture.host_key_epoch,
                    device_id: &fixture.device_id,
                    device_key_epoch: 1,
                    permission_epoch: 1,
                    role: RemoteRole::MobileStandard,
                },
            )
            .unwrap_err(),
        SecureError::DecryptFailed
    );

    let (unsolicited_c, mut unsolicited_s, _) = fixture.unauthenticated_handshake(
        [0x78; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let unsolicited_ok_ct = unsolicited_s
        .encrypt_control_frame(
            RemoteFrameKind::ResumeOk,
            &resume_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    assert_eq!(
        unsolicited_c
            .complete_initiator_resume_ok(
                &unsolicited_ok_ct,
                &ResumeOkExpectation {
                    host_id: &fixture.host_id,
                    host_key_epoch: fixture.host_key_epoch,
                    device_id: &fixture.device_id,
                    device_key_epoch: 1,
                    permission_epoch: 1,
                    role: RemoteRole::MobileStandard,
                },
            )
            .unwrap_err(),
        SecureError::TicketInvalid
    );

    let (mismatch_epoch_c, mut mismatch_epoch_s, _) = fixture.unauthenticated_handshake(
        [0x79; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let mismatch_auth_ok = RemoteAuthOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        host_key_epoch: fixture.host_key_epoch + 1,
        device_id: fixture.device_id.clone(),
        device_key_epoch: 1,
        role: RemoteRole::MobileStandard,
        allowed_project_ids: vec!["proj-1".to_owned()],
        project_scope_restricted: true,
        connection_generation: 1,
        server_seq: 0,
        resumption_ticket: None,
    };
    let mismatch_auth_ok_ct = mismatch_epoch_s
        .encrypt_control_frame(
            RemoteFrameKind::AuthOk,
            &mismatch_auth_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    assert_eq!(
        mismatch_epoch_c
            .complete_initiator_auth_ok(
                &mismatch_auth_ok_ct,
                &fixture.host_id,
                fixture.host_key_epoch + 1,
                &fixture.device_id,
                1,
            )
            .unwrap_err(),
        SecureError::AuthBindingMismatch("hostKeyEpoch")
    );
}

#[test]
fn duplicate_resume_payload_rejected_per_handshake() {
    let fixture = TestFixture::new();
    let key = ResumptionTicketKey::from_bytes([0x62; 32]).unwrap();
    let mut issuer = ResumptionTicketIssuer::new(
        fixture.host_id.clone(),
        key,
        REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap();
    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();

    let ticket_a = issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 1,
            server_seq: 2,
            now_ms: 1_000,
        })
        .unwrap();
    let ticket_b = issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 3,
            server_seq: 4,
            now_ms: 1_000,
        })
        .unwrap();
    let next_ticket = issuer
        .issue_ticket(TicketIssueRequest {
            device_id: &fixture.device_id,
            host_key_epoch: fixture.host_key_epoch,
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            client_seq: 5,
            server_seq: 6,
            now_ms: 2_000,
        })
        .unwrap();

    let (mut client_unauth, server_unauth, resume_hash) = fixture.unauthenticated_handshake(
        [0x80; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );
    let resume_a = fixture.signed_resume(resume_hash, ticket_a.clone(), 1, 2);
    let resume_b = fixture.signed_resume(resume_hash, ticket_b, 3, 4);
    let resume_a_ct = client_unauth
        .encrypt_control_frame(RemoteFrameKind::Resume, &resume_a.encode().unwrap(), 1_000)
        .unwrap();
    assert_eq!(
        client_unauth
            .encrypt_control_frame(RemoteFrameKind::Resume, &resume_b.encode().unwrap(), 1_000)
            .unwrap_err(),
        SecureError::ProtocolViolation("duplicate_resume")
    );

    let (mut server, _, _) = server_unauth
        .complete_resume(
            &resume_a_ct,
            &fixture.host_id,
            fixture.host_key_epoch,
            peer,
            &mut issuer,
            2_000,
        )
        .unwrap();
    let resume_ok = RemoteResumeOkPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        connection_generation: 2,
        acked_client_seq: 1,
        server_seq: 2,
        resync_required: false,
        next_ticket,
    };
    let resume_ok_ct = server
        .encrypt_frame(
            RemoteFrameKind::ResumeOk,
            0,
            0,
            &resume_ok.encode().unwrap(),
            1_000,
        )
        .unwrap();
    let (_client, verified_resume_ok) = client_unauth
        .complete_initiator_resume_ok(
            &resume_ok_ct,
            &ResumeOkExpectation {
                host_id: &fixture.host_id,
                host_key_epoch: fixture.host_key_epoch,
                device_id: &fixture.device_id,
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
            },
        )
        .unwrap();
    assert_eq!(
        verified_resume_ok.resumed_ticket_id(),
        ticket_a.ticket_id.as_bytes()
    );
}

#[test]
fn zero_alloc_encrypt_and_decrypt_into_reuses_buffers_and_clears_on_error() {
    let fixture = TestFixture::new();
    let (mut client, mut server, _) = fixture.handshake(
        [0x44u8; REMOTE_SESSION_ID_LEN],
        1_000,
        RekeyPolicy::default(),
    );

    let mut cipher_buf = Vec::with_capacity(REMOTE_INNER_CHUNK_MAX_BYTES + 64);
    let mut plain_buf = Vec::with_capacity(REMOTE_INNER_CHUNK_MAX_BYTES);
    let initial_cipher_cap = cipher_buf.capacity();
    let initial_plain_cap = plain_buf.capacity();

    for idx in 0u8..32 {
        let payload = if idx == 0 {
            vec![0x11u8; 64]
        } else if idx == 31 {
            vec![0x22u8; 48]
        } else {
            vec![idx.wrapping_mul(17); REMOTE_INNER_CHUNK_MAX_BYTES]
        };
        client
            .encrypt_frame_into(
                RemoteFrameKind::HttpData,
                0x0001,
                7,
                &payload,
                1_000,
                &mut cipher_buf,
            )
            .unwrap();
        let header = server
            .decrypt_frame_into(&cipher_buf, &mut plain_buf)
            .unwrap();
        assert_eq!(header.kind, RemoteFrameKind::HttpData);
        assert_eq!(header.flags, 0x0001);
        assert_eq!(header.stream_id, 7);
        assert_eq!(header.sequence, u64::from(idx) + 1);
        assert_eq!(plain_buf, payload);
    }

    assert_eq!(cipher_buf.capacity(), initial_cipher_cap);
    assert_eq!(plain_buf.capacity(), initial_plain_cap);

    let slice_payload = b"borrowed-slice-check";
    client
        .encrypt_frame_into(
            RemoteFrameKind::WsBinary,
            0,
            9,
            slice_payload,
            1_000,
            &mut cipher_buf,
        )
        .unwrap();
    let (slice_header, slice_bytes) = server.decrypt_frame_slice(&cipher_buf).unwrap();
    assert_eq!(slice_header.kind, RemoteFrameKind::WsBinary);
    assert_eq!(slice_header.stream_id, 9);
    assert_eq!(slice_bytes, slice_payload);

    let oversized = vec![0xEEu8; REMOTE_INNER_CHUNK_MAX_BYTES + 1];
    assert!(
        client
            .encrypt_frame_into(
                RemoteFrameKind::HttpData,
                0,
                1,
                &oversized,
                1_000,
                &mut cipher_buf,
            )
            .is_err()
    );
    assert!(cipher_buf.is_empty());

    let mut tampered = vec![0xFFu8; 64];
    tampered[0] ^= 0x01;
    assert_eq!(
        server.decrypt_frame_into(&tampered, &mut plain_buf),
        Err(SecureError::DecryptFailed)
    );
    assert!(plain_buf.is_empty());
    assert!(server.is_closed());
}
