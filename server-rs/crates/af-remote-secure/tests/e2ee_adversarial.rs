use af_protocol::{
    REMOTE_CHALLENGE_LEN, REMOTE_CONTROL_FRAME_MAX_BYTES, REMOTE_HANDSHAKE_HASH_LEN,
    REMOTE_INNER_CHUNK_MAX_BYTES, REMOTE_PROTOCOL_VERSION, REMOTE_REPLAY_WINDOW_SIZE,
    REMOTE_RESUMPTION_TICKET_TTL_SECS, REMOTE_SESSION_ID_LEN, RedactedArray, RedactedBytes,
    RemoteAuthPayload, RemoteDirection, RemoteFrameKind, RemoteResumePayload, RemoteRole,
};
use af_remote_secure::{
    DeviceAllowlist, HandoverCoordinator, HostPin, IdentityKeypair, NoiseInitiator, NoiseResponder,
    NoiseStaticKeypair, PairedDeviceRecord, RekeyPolicy, ResumptionTicketIssuer,
    ResumptionTicketKey, SecureError, SecureTransport, SequenceTracker, TransportAad,
    auth_signing_transcript, build_prologue, resume_signing_transcript, verify_auth_payload,
    verify_resume_signature,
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
        let mut initiator = NoiseInitiator::new(&self.device_noise, self.host_pin.clone()).unwrap();
        let msg1 = initiator.write_msg1().unwrap();
        let mut responder =
            NoiseResponder::new(&self.host_noise, self.host_id.clone(), self.host_key_epoch)
                .unwrap();
        let verified_peer = responder.read_msg1(&msg1, &self.allowlist).unwrap();
        assert_eq!(verified_peer.device.device_id, self.device_id);
        let (msg2, server_transport, server_hash) = responder
            .write_msg2(session_id, 1, now_secs, policy)
            .unwrap();
        let (client_transport, client_hash) = initiator
            .read_msg2(&msg2, session_id, 1, now_secs, policy)
            .unwrap();
        assert_eq!(client_hash, server_hash);
        (client_transport, server_transport, client_hash)
    }
}

#[test]
fn mutual_noise_ik_handshake_and_bidirectional_transport() {
    let fixture = TestFixture::new();
    let (mut client, mut server, handshake_hash) =
        fixture.handshake([0x11; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());

    let challenge = [0x42; REMOTE_CHALLENGE_LEN];
    let mut auth = RemoteAuthPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        host_key_epoch: fixture.host_key_epoch,
        device_id: fixture.device_id.clone(),
        device_key_epoch: 1,
        noise_handshake_hash: RedactedArray(handshake_hash),
        connection_id: "conn-1".to_owned(),
        session_generation: 1,
        challenge: RedactedArray(challenge),
        expires_at_ms: 10_000,
        signature: RedactedBytes(Vec::new()),
    };
    let transcript = auth_signing_transcript(&auth).unwrap();
    auth.signature = RedactedBytes(fixture.device_identity.sign(&transcript).unwrap().to_vec());

    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();
    verify_auth_payload(
        &auth,
        &fixture.host_id,
        fixture.host_key_epoch,
        &handshake_hash,
        &challenge,
        peer,
        5_000,
    )
    .unwrap();

    assert_eq!(client.sending_nonce(), 0);
    let ct1 = client
        .encrypt_frame(RemoteFrameKind::HttpOpen, 0, 1, b"GET /api/snapshot", 1_000)
        .unwrap();
    assert_eq!(client.sending_nonce(), 1);
    let ct2 = client
        .encrypt_frame(RemoteFrameKind::Ping, 0, 0, b"ping-1", 1_000)
        .unwrap();
    assert_eq!(client.sending_nonce(), 2);

    let pt1 = server
        .decrypt_frame(RemoteFrameKind::HttpOpen, &ct1, 1_000)
        .unwrap();
    assert_eq!(pt1.payload, b"GET /api/snapshot");
    assert_eq!(pt1.header.sequence, 1);

    let pt2 = server
        .decrypt_frame(RemoteFrameKind::Ping, &ct2, 1_000)
        .unwrap();
    assert_eq!(pt2.payload, b"ping-1");
    assert_eq!(pt2.header.sequence, 2);

    let reply_ct = server
        .encrypt_frame(RemoteFrameKind::Pong, 0, 0, b"pong-1", 1_000)
        .unwrap();
    let reply_pt = client
        .decrypt_frame(RemoteFrameKind::Pong, &reply_ct, 1_000)
        .unwrap();
    assert_eq!(reply_pt.payload, b"pong-1");
    assert_eq!(reply_pt.header.sequence, 1);
    assert_eq!(server.recv_highest_seq(), Some(2));
    assert_eq!(client.recv_highest_seq(), Some(1));
}

#[test]
fn wrong_and_revoked_static_keys_rejected() {
    let mut fixture = TestFixture::new();
    let rogue_device_noise = NoiseStaticKeypair::generate().unwrap();
    let mut rogue_init =
        NoiseInitiator::new(&rogue_device_noise, fixture.host_pin.clone()).unwrap();
    let rogue_msg1 = rogue_init.write_msg1().unwrap();
    let mut responder = NoiseResponder::new(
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
    let mut responder2 = NoiseResponder::new(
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
    assert_eq!(new_epoch, 2);
    let mut revoked_init =
        NoiseInitiator::new(&fixture.device_noise, fixture.host_pin.clone()).unwrap();
    let revoked_msg1 = revoked_init.write_msg1().unwrap();
    let mut responder3 = NoiseResponder::new(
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
    let mut responder = NoiseResponder::new(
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
    let mut auth = RemoteAuthPayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        host_key_epoch: fixture.host_key_epoch,
        device_id: fixture.device_id.clone(),
        device_key_epoch: 1,
        noise_handshake_hash: RedactedArray(handshake_hash),
        connection_id: "conn-neg".to_owned(),
        session_generation: 1,
        challenge: RedactedArray(challenge),
        expires_at_ms: 10_000,
        signature: RedactedBytes(Vec::new()),
    };
    let transcript = auth_signing_transcript(&auth).unwrap();
    auth.signature = RedactedBytes(fixture.device_identity.sign(&transcript).unwrap().to_vec());
    let peer = fixture.allowlist.get(&fixture.device_id).unwrap();

    let mut wrong_sig = auth.clone();
    wrong_sig.signature.0[0] ^= 0x01;
    assert_eq!(
        verify_auth_payload(
            &wrong_sig,
            &fixture.host_id,
            fixture.host_key_epoch,
            &handshake_hash,
            &challenge,
            peer,
            5_000,
        ),
        Err(SecureError::SignatureInvalid)
    );
    assert_eq!(
        verify_auth_payload(
            &auth,
            &fixture.host_id,
            fixture.host_key_epoch,
            &handshake_hash,
            &challenge,
            peer,
            10_000,
        ),
        Err(SecureError::AuthExpired)
    );
    assert_eq!(
        verify_auth_payload(
            &auth,
            &fixture.host_id,
            fixture.host_key_epoch,
            &[0x99; REMOTE_HANDSHAKE_HASH_LEN],
            &challenge,
            peer,
            5_000,
        ),
        Err(SecureError::AuthBindingMismatch("noiseHandshakeHash"))
    );
    assert_eq!(
        verify_auth_payload(
            &auth,
            &fixture.host_id,
            fixture.host_key_epoch,
            &handshake_hash,
            &[0x88; REMOTE_CHALLENGE_LEN],
            peer,
            5_000,
        ),
        Err(SecureError::AuthBindingMismatch("challenge"))
    );
    let rogue_identity = IdentityKeypair::generate().unwrap();
    let mut rogue_peer = peer.clone();
    rogue_peer.identity_public_key = rogue_identity.public_key();
    assert_eq!(
        verify_auth_payload(
            &auth,
            &fixture.host_id,
            fixture.host_key_epoch,
            &handshake_hash,
            &challenge,
            &rogue_peer,
            5_000,
        ),
        Err(SecureError::SignatureInvalid)
    );

    assert!(format!("{:?}", fixture.host_noise).contains("REDACTED"));
    assert!(format!("{:?}", fixture.host_identity).contains("REDACTED"));
    assert!(format!("{auth:?}").contains("REDACTED"));
}

#[test]
fn tampered_ciphertext_aad_and_replay_fail_closed() {
    let fixture = TestFixture::new();
    let (mut client, mut server, _) =
        fixture.handshake([0x22; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let mut ct = client
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, b"secret-payload", 1_000)
        .unwrap();
    let last = ct.len() - 1;
    ct[last] ^= 0x01;
    assert_eq!(
        server.decrypt_frame(RemoteFrameKind::HttpData, &ct, 1_000),
        Err(SecureError::DecryptFailed)
    );
    assert!(server.is_closed());
    let follow_up = client
        .encrypt_frame(RemoteFrameKind::HttpData, 0, 1, b"after-tamper", 1_000)
        .unwrap();
    assert_eq!(
        server.decrypt_frame(RemoteFrameKind::HttpData, &follow_up, 1_000),
        Err(SecureError::SessionClosed)
    );

    let (mut client2, mut server2, _) =
        fixture.handshake([0x23; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let ct_valid = client2
        .encrypt_frame(RemoteFrameKind::WsText, 0, 3, b"hello", 1_000)
        .unwrap();
    assert_eq!(
        server2.decrypt_frame(RemoteFrameKind::WsBinary, &ct_valid, 1_000),
        Err(SecureError::DecryptFailed)
    );
    assert!(server2.is_closed());

    let (mut client3, mut server3, _) =
        fixture.handshake([0x24; REMOTE_SESSION_ID_LEN], 1_000, RekeyPolicy::default());
    let ct_first = client3
        .encrypt_frame(RemoteFrameKind::WsText, 0, 3, b"first", 1_000)
        .unwrap();
    assert!(
        server3
            .decrypt_frame(RemoteFrameKind::WsText, &ct_first, 1_000)
            .is_ok()
    );
    assert_eq!(
        server3.decrypt_frame(RemoteFrameKind::WsText, &ct_first, 1_000),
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
        server5.decrypt_frame(RemoteFrameKind::WsText, &ct_sess4, 1_000),
        Err(SecureError::DecryptFailed)
    );
    assert!(
        server4
            .decrypt_frame(RemoteFrameKind::WsText, &ct_sess4, 1_000)
            .is_ok()
    );

    let aad_a = TransportAad {
        session_id: [1; REMOTE_SESSION_ID_LEN],
        epoch: 1,
        direction: RemoteDirection::ClientToHost,
        frame_type: RemoteFrameKind::HttpData,
    }
    .encode();
    let aad_b = TransportAad {
        session_id: [1; REMOTE_SESSION_ID_LEN],
        epoch: 1,
        direction: RemoteDirection::HostToClient,
        frame_type: RemoteFrameKind::HttpData,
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
    let pt = server
        .decrypt_frame(RemoteFrameKind::HttpData, &ct, 1_000)
        .unwrap();
    assert_eq!(pt.payload.len(), REMOTE_INNER_CHUNK_MAX_BYTES);

    assert_eq!(
        server.decrypt_frame(RemoteFrameKind::HttpData, &ct[..10], 1_000),
        Err(SecureError::DecryptFailed)
    );
    assert!(server.is_closed());
}

#[test]
fn rekey_threshold_enforced_and_preserves_monotonic_nonce() {
    let fixture = TestFixture::new();
    let policy = RekeyPolicy {
        max_messages: 2,
        max_bytes: 1_024,
        max_age_secs: 30,
    };
    let (mut client, mut server, _) = fixture.handshake([0x44; REMOTE_SESSION_ID_LEN], 100, policy);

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

    assert_eq!(
        server
            .decrypt_frame(RemoteFrameKind::WsText, &m1, 100)
            .unwrap()
            .payload,
        b"m1"
    );
    assert_eq!(
        server
            .decrypt_frame(RemoteFrameKind::WsText, &m2, 100)
            .unwrap()
            .payload,
        b"m2"
    );

    let nonce_before = client.sending_nonce();
    assert_eq!(client.rekey_outgoing(101).unwrap(), 2);
    assert_eq!(client.sending_nonce(), nonce_before);
    let m3 = client
        .encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"m3", 101)
        .unwrap();
    assert_eq!(client.sending_nonce(), nonce_before + 1);

    assert_eq!(
        server.decrypt_frame(RemoteFrameKind::WsText, &m3, 101),
        Err(SecureError::RekeyRequired)
    );
    assert_eq!(server.rekey_incoming(101).unwrap(), 2);
    assert_eq!(
        server
            .decrypt_frame(RemoteFrameKind::WsText, &m3, 101)
            .unwrap()
            .payload,
        b"m3"
    );

    assert_eq!(
        client.encrypt_frame(RemoteFrameKind::WsText, 0, 1, b"stale-age", 131),
        Err(SecureError::RekeyRequired)
    );
}

#[test]
fn resumption_ticket_one_time_ttl_scope_and_handover() {
    let fixture = TestFixture::new();
    let key = ResumptionTicketKey::generate().unwrap();
    let mut issuer = ResumptionTicketIssuer::new(
        fixture.host_id.clone(),
        key,
        REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap();

    let ticket = issuer
        .issue_ticket(&fixture.device_id, 1, 10, 25, 1_000)
        .unwrap();
    let dbg_key = format!("{:?}", ResumptionTicketKey::generate().unwrap());
    assert!(dbg_key.contains("REDACTED"));
    let dbg_issuer = format!("{issuer:?}");
    assert!(!dbg_issuer.contains("key:"));

    assert_eq!(
        issuer.consume_ticket(&ticket, &fixture.device_id, "other-host", 1, 2_000),
        Err(SecureError::TicketMismatch("hostId"))
    );
    assert_eq!(
        issuer.consume_ticket(&ticket, "other-device", &fixture.host_id, 1, 2_000),
        Err(SecureError::TicketMismatch("deviceId"))
    );
    assert_eq!(
        issuer.consume_ticket(&ticket, &fixture.device_id, &fixture.host_id, 2, 2_000),
        Err(SecureError::TicketMismatch("keyEpoch"))
    );
    assert_eq!(
        issuer.consume_ticket(
            &ticket,
            &fixture.device_id,
            &fixture.host_id,
            1,
            1_000 + REMOTE_RESUMPTION_TICKET_TTL_SECS * 1_000
        ),
        Err(SecureError::TicketExpired)
    );

    let mut tampered = ticket.clone();
    tampered.ciphertext.0[0] ^= 0xff;
    assert_eq!(
        issuer.consume_ticket(&tampered, &fixture.device_id, &fixture.host_id, 1, 2_000),
        Err(SecureError::TicketInvalid)
    );

    let verified = issuer
        .consume_ticket(&ticket, &fixture.device_id, &fixture.host_id, 1, 2_000)
        .unwrap();
    assert_eq!(verified.client_seq, 10);
    assert_eq!(verified.server_seq, 25);

    assert_eq!(
        issuer.consume_ticket(&ticket, &fixture.device_id, &fixture.host_id, 1, 2_500),
        Err(SecureError::TicketReplayed)
    );

    let ticket2 = issuer
        .issue_ticket(&fixture.device_id, 1, 10, 25, 3_000)
        .unwrap();
    let (_, _, resume_hash) =
        fixture.handshake([0x55; REMOTE_SESSION_ID_LEN], 3_000, RekeyPolicy::default());
    let mut resume_payload = RemoteResumePayload {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        host_id: fixture.host_id.clone(),
        device_id: fixture.device_id.clone(),
        key_epoch: 1,
        ticket: ticket2.clone(),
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
    verify_resume_signature(&resume_payload, &fixture.host_id, &resume_hash, peer).unwrap();

    let mut handover = HandoverCoordinator::new(41);
    handover.advance_client_seq(41, 12).unwrap();
    handover.advance_server_seq(41, 30).unwrap();
    assert!(handover.is_write_allowed(41));
    assert_eq!(
        handover.activate_candidate(41),
        Err(SecureError::StaleGeneration)
    );
    assert_eq!(handover.activate_candidate(42).unwrap(), 42);
    assert!(!handover.is_write_allowed(41));
    assert_eq!(
        handover.advance_client_seq(41, 13),
        Err(SecureError::StaleGeneration)
    );
    handover.advance_client_seq(42, 13).unwrap();
    let verified2 = issuer
        .consume_ticket(&ticket2, &fixture.device_id, &fixture.host_id, 1, 3_100)
        .unwrap();
    assert!(handover.apply_resumed_cursor(&verified2, 12, 28).unwrap());
    assert_eq!(
        handover.apply_resumed_cursor(&verified2, 9, 28),
        Err(SecureError::SequenceOutOfWindow)
    );

    let ticket3 = issuer
        .issue_ticket(&fixture.device_id, 1, 13, 30, 4_000)
        .unwrap();
    issuer.invalidate_all().unwrap();
    assert_eq!(
        issuer.consume_ticket(&ticket3, &fixture.device_id, &fixture.host_id, 1, 4_100),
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
