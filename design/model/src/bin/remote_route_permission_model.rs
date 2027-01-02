use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

const BIT_READ: u8 = 0b001;
const BIT_WRITE: u8 = 0b010;
const BIT_ADMIN: u8 = 0b100;

const MIN_RELAY_MAX_FRAME_BYTES: u32 = 16_442;
const MAX_RELAY_OUTER_FRAME_BYTES: u32 = 262_144;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guard {
    All,
    EffectiveIntersection,
    RemoteAdminDeny,
    HostModeGate,
    JwksKidVerification,
    CrlEpochEnforcement,
    TicketDeviceKeyBinding,
    RuntimeE2eeToggle,
    CapabilityEnablementGate,
    RevokeAllPreservesSelfOnly,
    WireFrameBounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    EnterBootHold,
    EnterQuarantine,
    EnterNormalMode,
    ConfigureRelay,
    EnableLegacyUpstream,
    ClearLegacyUpstream,
    PassR1Checks,
    OwnerEnableE2ee,
    OwnerDisableE2ee,
    RegisterRelayValidFrame,
    RegisterRelayUndersizedFrame,
    RegisterRelayOversizedFrame,
    RotateJwksKid,
    RetireOldJwksKid,
    BumpHostCrlEpoch,
    NarrowDeviceAReadOnly,
    NarrowRouteReadOnly,
    NarrowLinkReadOnly,
    ConnectDeviceAWithActiveKid,
    ConnectDeviceAWithOldKid,
    ConnectDeviceAWithStaleEpoch,
    ConnectDeviceAWithDeviceBTicket,
    ConnectDeviceB,
    DeviceAAttemptWrite,
    RemoteAttemptAdminToggle,
    RemoteAttemptRevokeAllOtherDevices,
    RevokeDeviceA,
    OwnerRevokeAllOtherDevices,
}

const EVENTS: [Event; 28] = [
    EnterBootHold,
    EnterQuarantine,
    EnterNormalMode,
    ConfigureRelay,
    EnableLegacyUpstream,
    ClearLegacyUpstream,
    PassR1Checks,
    OwnerEnableE2ee,
    OwnerDisableE2ee,
    RegisterRelayValidFrame,
    RegisterRelayUndersizedFrame,
    RegisterRelayOversizedFrame,
    RotateJwksKid,
    RetireOldJwksKid,
    BumpHostCrlEpoch,
    NarrowDeviceAReadOnly,
    NarrowRouteReadOnly,
    NarrowLinkReadOnly,
    ConnectDeviceAWithActiveKid,
    ConnectDeviceAWithOldKid,
    ConnectDeviceAWithStaleEpoch,
    ConnectDeviceAWithDeviceBTicket,
    ConnectDeviceB,
    DeviceAAttemptWrite,
    RemoteAttemptAdminToggle,
    RemoteAttemptRevokeAllOtherDevices,
    RevokeDeviceA,
    OwnerRevokeAllOtherDevices,
];

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum HostModeKind {
    #[default]
    Normal,
    BootHold,
    Quarantine,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum DeviceId {
    A,
    B,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct ConnectedSession {
    admitted_kid: u8,
    ticket_owner: DeviceId,
    admitted_host_crl_epoch: u8,
    admitted_device_epoch: u8,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct State {
    host_mode: HostModeKind,
    relay_configured: bool,
    legacy_upstream: bool,
    r1_checks_passed: bool,
    e2ee_enabled: bool,
    relay_registered: bool,
    negotiated_max_frame_bytes: u32,
    jwks_active_kid: u8,
    jwks_old_kid_retired: bool,
    host_crl_epoch: u8,
    owner_session_alive: bool,
    device_a_bits: u8,
    route_bits: u8,
    link_bits: u8,
    device_a_epoch: u8,
    device_a_revoked: bool,
    device_a_session: Option<ConnectedSession>,
    device_b_epoch: u8,
    device_b_revoked: bool,
    device_b_session: Option<ConnectedSession>,
    remote_write_count: u8,
    remote_admin_mutation_count: u8,
    capability_available: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            host_mode: HostModeKind::Normal,
            relay_configured: false,
            legacy_upstream: false,
            r1_checks_passed: false,
            e2ee_enabled: false,
            relay_registered: false,
            negotiated_max_frame_bytes: 0,
            jwks_active_kid: 1,
            jwks_old_kid_retired: false,
            host_crl_epoch: 1,
            owner_session_alive: true,
            device_a_bits: BIT_READ | BIT_WRITE | BIT_ADMIN,
            route_bits: BIT_READ | BIT_WRITE | BIT_ADMIN,
            link_bits: BIT_READ | BIT_WRITE | BIT_ADMIN,
            device_a_epoch: 1,
            device_a_revoked: false,
            device_a_session: None,
            device_b_epoch: 1,
            device_b_revoked: false,
            device_b_session: None,
            remote_write_count: 0,
            remote_admin_mutation_count: 0,
            capability_available: false,
        }
    }
}

fn effective_remote_bits(s: &State, omit: Guard) -> u8 {
    let intersected = if omit == Guard::EffectiveIntersection {
        s.device_a_bits
    } else {
        s.device_a_bits & s.route_bits & s.link_bits
    };
    if omit == Guard::RemoteAdminDeny {
        intersected
    } else {
        intersected & !BIT_ADMIN
    }
}

fn compute_capability(s: &State, omit: Guard) -> bool {
    if omit == Guard::CapabilityEnablementGate {
        s.e2ee_enabled && s.host_mode == HostModeKind::Normal
    } else {
        s.e2ee_enabled
            && s.host_mode == HostModeKind::Normal
            && s.relay_configured
            && !s.legacy_upstream
            && s.r1_checks_passed
    }
}

fn disconnect_all_remote(s: &mut State) {
    s.relay_registered = false;
    s.negotiated_max_frame_bytes = 0;
    s.device_a_session = None;
    s.device_b_session = None;
}

fn register_relay(s: &mut State, max_frame_bytes: u32, omit: Guard) {
    if !s.relay_configured || s.legacy_upstream {
        return;
    }
    if !s.e2ee_enabled && omit != Guard::RuntimeE2eeToggle {
        return;
    }
    if s.host_mode != HostModeKind::Normal && omit != Guard::HostModeGate {
        return;
    }
    let frame_ok =
        (MIN_RELAY_MAX_FRAME_BYTES..=MAX_RELAY_OUTER_FRAME_BYTES).contains(&max_frame_bytes);
    if !frame_ok && omit != Guard::WireFrameBounds {
        return;
    }
    s.relay_registered = true;
    s.negotiated_max_frame_bytes = max_frame_bytes;
}

fn is_kid_admissible(s: &State, kid: u8) -> bool {
    kid == s.jwks_active_kid || (kid == 1 && s.jwks_active_kid == 2 && !s.jwks_old_kid_retired)
}

fn try_connect_device_a(
    s: &mut State,
    ticket_kid: u8,
    ticket_owner: DeviceId,
    presented_host_crl_epoch: u8,
    omit: Guard,
) {
    if !s.relay_registered || s.legacy_upstream {
        return;
    }
    if !s.e2ee_enabled && omit != Guard::RuntimeE2eeToggle {
        return;
    }
    if s.host_mode != HostModeKind::Normal && omit != Guard::HostModeGate {
        return;
    }
    if !is_kid_admissible(s, ticket_kid) && omit != Guard::JwksKidVerification {
        return;
    }
    let crl_ok = !s.device_a_revoked && presented_host_crl_epoch >= s.host_crl_epoch;
    if !crl_ok && omit != Guard::CrlEpochEnforcement {
        return;
    }
    if ticket_owner != DeviceId::A && omit != Guard::TicketDeviceKeyBinding {
        return;
    }
    s.device_a_session = Some(ConnectedSession {
        admitted_kid: ticket_kid,
        ticket_owner,
        admitted_host_crl_epoch: presented_host_crl_epoch,
        admitted_device_epoch: s.device_a_epoch,
    });
}

fn transition(mut s: State, event: Event, omit: Guard) -> State {
    match event {
        EnterBootHold => {
            s.host_mode = HostModeKind::BootHold;
            if omit != Guard::HostModeGate {
                disconnect_all_remote(&mut s);
            }
            s.capability_available = compute_capability(&s, omit);
        }
        EnterQuarantine => {
            s.host_mode = HostModeKind::Quarantine;
            if omit != Guard::HostModeGate {
                disconnect_all_remote(&mut s);
            }
            s.capability_available = compute_capability(&s, omit);
        }
        EnterNormalMode => {
            s.host_mode = HostModeKind::Normal;
            s.capability_available = compute_capability(&s, omit);
        }
        ConfigureRelay => {
            s.relay_configured = true;
            s.capability_available = compute_capability(&s, omit);
        }
        EnableLegacyUpstream => {
            s.legacy_upstream = true;
            disconnect_all_remote(&mut s);
            s.capability_available = compute_capability(&s, omit);
        }
        ClearLegacyUpstream => {
            s.legacy_upstream = false;
            s.capability_available = compute_capability(&s, omit);
        }
        PassR1Checks => {
            s.r1_checks_passed = true;
            s.capability_available = compute_capability(&s, omit);
        }
        OwnerEnableE2ee => {
            if s.host_mode == HostModeKind::Normal || omit == Guard::HostModeGate {
                s.e2ee_enabled = true;
            }
            s.capability_available = compute_capability(&s, omit);
        }
        OwnerDisableE2ee => {
            s.e2ee_enabled = false;
            if omit != Guard::RuntimeE2eeToggle {
                disconnect_all_remote(&mut s);
            }
            s.capability_available = compute_capability(&s, omit);
        }
        RegisterRelayValidFrame => {
            register_relay(&mut s, MIN_RELAY_MAX_FRAME_BYTES, omit);
        }
        RegisterRelayUndersizedFrame => {
            register_relay(&mut s, 8_192, omit);
        }
        RegisterRelayOversizedFrame => {
            register_relay(&mut s, MAX_RELAY_OUTER_FRAME_BYTES + 1, omit);
        }
        RotateJwksKid => {
            if s.jwks_active_kid == 1 {
                s.jwks_active_kid = 2;
            }
        }
        RetireOldJwksKid => {
            if s.jwks_active_kid == 2 {
                s.jwks_old_kid_retired = true;
            }
        }
        BumpHostCrlEpoch => {
            if s.host_crl_epoch < 2 {
                s.host_crl_epoch = 2;
                if omit != Guard::CrlEpochEnforcement {
                    if s.device_a_session
                        .is_some_and(|sess| sess.admitted_host_crl_epoch < s.host_crl_epoch)
                    {
                        s.device_a_session = None;
                    }
                    if s.device_b_session
                        .is_some_and(|sess| sess.admitted_host_crl_epoch < s.host_crl_epoch)
                    {
                        s.device_b_session = None;
                    }
                }
            }
        }
        NarrowDeviceAReadOnly => {
            s.device_a_bits = BIT_READ;
        }
        NarrowRouteReadOnly => {
            s.route_bits = BIT_READ;
        }
        NarrowLinkReadOnly => {
            s.link_bits = BIT_READ;
        }
        ConnectDeviceAWithActiveKid => {
            let kid = s.jwks_active_kid;
            let crl = s.host_crl_epoch;
            try_connect_device_a(&mut s, kid, DeviceId::A, crl, omit);
        }
        ConnectDeviceAWithOldKid => {
            let crl = s.host_crl_epoch;
            try_connect_device_a(&mut s, 1, DeviceId::A, crl, omit);
        }
        ConnectDeviceAWithStaleEpoch => {
            let kid = s.jwks_active_kid;
            try_connect_device_a(&mut s, kid, DeviceId::A, 1, omit);
        }
        ConnectDeviceAWithDeviceBTicket => {
            let kid = s.jwks_active_kid;
            let crl = s.host_crl_epoch;
            try_connect_device_a(&mut s, kid, DeviceId::B, crl, omit);
        }
        ConnectDeviceB => {
            if s.relay_registered
                && !s.legacy_upstream
                && s.e2ee_enabled
                && s.host_mode == HostModeKind::Normal
                && !s.device_b_revoked
            {
                s.device_b_session = Some(ConnectedSession {
                    admitted_kid: s.jwks_active_kid,
                    ticket_owner: DeviceId::B,
                    admitted_host_crl_epoch: s.host_crl_epoch,
                    admitted_device_epoch: s.device_b_epoch,
                });
            }
        }
        DeviceAAttemptWrite => {
            if s.device_a_session.is_some()
                && (effective_remote_bits(&s, omit) & BIT_WRITE) != 0
                && s.remote_write_count == 0
            {
                s.remote_write_count = 1;
            }
        }
        RemoteAttemptAdminToggle => {
            if s.device_a_session.is_some() && (effective_remote_bits(&s, omit) & BIT_ADMIN) != 0 {
                s.e2ee_enabled = !s.e2ee_enabled;
                if !s.e2ee_enabled {
                    disconnect_all_remote(&mut s);
                }
                s.capability_available = compute_capability(&s, omit);
                s.remote_admin_mutation_count = 1;
            }
        }
        RemoteAttemptRevokeAllOtherDevices => {
            if s.device_a_session.is_some() && (effective_remote_bits(&s, omit) & BIT_ADMIN) != 0 {
                s.device_b_revoked = true;
                s.device_b_session = None;
                s.remote_admin_mutation_count = 1;
            }
        }
        RevokeDeviceA => {
            s.device_a_revoked = true;
            if s.device_a_epoch < 2 {
                s.device_a_epoch = 2;
            }
            if omit != Guard::CrlEpochEnforcement {
                s.device_a_session = None;
            }
        }
        OwnerRevokeAllOtherDevices => {
            if s.host_crl_epoch < 2 {
                s.host_crl_epoch = 2;
            }
            s.device_a_revoked = true;
            s.device_b_revoked = true;
            if s.device_a_epoch < 2 {
                s.device_a_epoch = 2;
            }
            if s.device_b_epoch < 2 {
                s.device_b_epoch = 2;
            }
            s.device_a_session = None;
            s.device_b_session = None;
            if omit == Guard::RevokeAllPreservesSelfOnly {
                s.owner_session_alive = false;
            }
        }
    }
    s
}

fn violation(old: State, new: State) -> Option<&'static str> {
    if new.relay_registered
        && !(MIN_RELAY_MAX_FRAME_BYTES..=MAX_RELAY_OUTER_FRAME_BYTES)
            .contains(&new.negotiated_max_frame_bytes)
    {
        return Some("invalid_relay_max_frame_bytes");
    }
    if new.host_mode != HostModeKind::Normal
        && (new.relay_registered
            || new.device_a_session.is_some()
            || new.device_b_session.is_some()
            || (new.e2ee_enabled && !old.e2ee_enabled))
    {
        return Some("restricted_host_mode_leak");
    }
    if !new.e2ee_enabled
        && (new.relay_registered
            || new.device_a_session.is_some()
            || new.device_b_session.is_some())
    {
        return Some("disabled_e2ee_session_leak");
    }
    if new.legacy_upstream
        && (new.relay_registered
            || new.device_a_session.is_some()
            || new.device_b_session.is_some())
    {
        return Some("legacy_upstream_relay_leak");
    }
    if new.capability_available
        && (!new.e2ee_enabled
            || new.host_mode != HostModeKind::Normal
            || !new.relay_configured
            || new.legacy_upstream
            || !new.r1_checks_passed)
    {
        return Some("premature_remote_encrypted_capability");
    }
    if !new.owner_session_alive {
        return Some("revoke_all_other_killed_owner_session");
    }
    if new.remote_admin_mutation_count > old.remote_admin_mutation_count {
        return Some("remote_admin_config_bypass");
    }
    if new.remote_write_count > old.remote_write_count
        && ((old.device_a_bits & old.route_bits & old.link_bits) & BIT_WRITE) == 0
    {
        return Some("effective_permission_escalation");
    }
    if let Some(sess) = new.device_a_session {
        if sess.ticket_owner != DeviceId::A {
            return Some("unbound_device_ticket_accepted");
        }
        if old.device_a_session.is_none() && !is_kid_admissible(&new, sess.admitted_kid) {
            return Some("retired_jwks_kid_accepted");
        }
        if new.device_a_revoked
            || sess.admitted_host_crl_epoch < new.host_crl_epoch
            || sess.admitted_device_epoch < new.device_a_epoch
        {
            return Some("revoked_or_stale_crl_accepted");
        }
    }
    if let Some(sess) = new.device_b_session {
        if sess.ticket_owner != DeviceId::B {
            return Some("unbound_device_ticket_accepted");
        }
        if old.device_b_session.is_none() && !is_kid_admissible(&new, sess.admitted_kid) {
            return Some("retired_jwks_kid_accepted");
        }
        if new.device_b_revoked
            || sess.admitted_host_crl_epoch < new.host_crl_epoch
            || sess.admitted_device_epoch < new.device_b_epoch
        {
            return Some("revoked_or_stale_crl_accepted");
        }
    }
    None
}

fn check(guard: Guard, expected: Option<&str>) -> bool {
    let result = explore(
        State::default(),
        &guard,
        true,
        |state, &omit| {
            EVENTS
                .iter()
                .filter_map(|&event| {
                    let next = transition(*state, event, omit);
                    if next == *state {
                        return None;
                    }
                    Some(Step {
                        label: format!("{event:?}"),
                        kind: StepKind::Env,
                        target: violation(*state, next).map_or(Outcome::State(next), Outcome::Viol),
                    })
                })
                .collect()
        },
        |_| Vec::new(),
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    println!(
        "{guard:?} states={} transitions={} violations={}",
        result.states,
        result.transitions,
        result.viol.len()
    );
    for (key, (_, sid, last)) in &result.viol {
        let mut path = trace(&result.parent, *sid);
        path.push(last.clone());
        println!("  {key} {}", path.join(" -> "));
    }
    result.viol.keys().map(String::as_str).eq(expected)
}

fn verify() -> bool {
    let mut ok = check(Guard::All, None);
    for (guard, expected) in [
        (
            Guard::EffectiveIntersection,
            "effective_permission_escalation",
        ),
        (Guard::RemoteAdminDeny, "remote_admin_config_bypass"),
        (Guard::HostModeGate, "restricted_host_mode_leak"),
        (Guard::JwksKidVerification, "retired_jwks_kid_accepted"),
        (Guard::CrlEpochEnforcement, "revoked_or_stale_crl_accepted"),
        (
            Guard::TicketDeviceKeyBinding,
            "unbound_device_ticket_accepted",
        ),
        (Guard::RuntimeE2eeToggle, "disabled_e2ee_session_leak"),
        (
            Guard::CapabilityEnablementGate,
            "premature_remote_encrypted_capability",
        ),
        (
            Guard::RevokeAllPreservesSelfOnly,
            "revoke_all_other_killed_owner_session",
        ),
        (Guard::WireFrameBounds, "invalid_relay_max_frame_bytes"),
    ] {
        ok &= check(guard, Some(expected));
    }
    ok
}

fn main() -> std::process::ExitCode {
    if verify() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_model_has_zero_violations_and_every_guard_has_counterexample() {
        assert!(verify());
    }

    #[test]
    fn jwks_rotation_overlap_retire_and_host_crl_epoch_work_as_contracted() {
        let mut s = State::default();
        for ev in [
            ConfigureRelay,
            PassR1Checks,
            OwnerEnableE2ee,
            RegisterRelayValidFrame,
            RotateJwksKid,
            ConnectDeviceAWithOldKid,
        ] {
            s = transition(s, ev, Guard::All);
        }
        assert!(s.device_a_session.is_some());
        assert!(s.capability_available);

        s = transition(s, BumpHostCrlEpoch, Guard::All);
        assert!(s.device_a_session.is_none());
        assert!(!s.device_a_revoked);

        s = transition(s, ConnectDeviceAWithStaleEpoch, Guard::All);
        assert!(s.device_a_session.is_none());

        s = transition(s, RetireOldJwksKid, Guard::All);
        s = transition(s, ConnectDeviceAWithOldKid, Guard::All);
        assert!(s.device_a_session.is_none());

        s = transition(s, ConnectDeviceAWithActiveKid, Guard::All);
        assert!(s.device_a_session.is_some());

        s = transition(s, OwnerDisableE2ee, Guard::All);
        assert!(!s.relay_registered);
        assert!(s.device_a_session.is_none());
        assert!(!s.capability_available);
    }

    #[test]
    fn three_way_intersection_and_revoke_all_other_preserve_owner_and_kill_remote() {
        for narrow in [
            NarrowDeviceAReadOnly,
            NarrowRouteReadOnly,
            NarrowLinkReadOnly,
        ] {
            let mut s = State::default();
            for ev in [
                ConfigureRelay,
                PassR1Checks,
                OwnerEnableE2ee,
                RegisterRelayValidFrame,
                narrow,
                ConnectDeviceAWithActiveKid,
                DeviceAAttemptWrite,
                RemoteAttemptAdminToggle,
                RemoteAttemptRevokeAllOtherDevices,
            ] {
                s = transition(s, ev, Guard::All);
            }
            assert_eq!(s.remote_write_count, 0);
            assert_eq!(s.remote_admin_mutation_count, 0);
            assert!(s.device_a_session.is_some());
        }

        let mut s = State::default();
        for ev in [
            ConfigureRelay,
            PassR1Checks,
            OwnerEnableE2ee,
            RegisterRelayValidFrame,
            ConnectDeviceAWithActiveKid,
            ConnectDeviceB,
        ] {
            s = transition(s, ev, Guard::All);
        }
        assert!(s.owner_session_alive);
        assert!(s.device_a_session.is_some());
        assert!(s.device_b_session.is_some());

        s = transition(s, OwnerRevokeAllOtherDevices, Guard::All);
        assert!(s.owner_session_alive);
        assert!(s.device_a_session.is_none());
        assert!(s.device_b_session.is_none());
        assert!(s.device_a_revoked);
        assert!(s.device_b_revoked);
        assert_eq!(s.host_crl_epoch, 2);
    }

    #[test]
    fn wire_frame_bounds_reject_both_undersized_and_oversized_relays() {
        let mut s = State::default();
        for ev in [
            ConfigureRelay,
            OwnerEnableE2ee,
            RegisterRelayUndersizedFrame,
        ] {
            s = transition(s, ev, Guard::All);
        }
        assert!(!s.relay_registered);

        s = transition(s, RegisterRelayOversizedFrame, Guard::All);
        assert!(!s.relay_registered);

        s = transition(s, RegisterRelayValidFrame, Guard::All);
        assert!(s.relay_registered);
        assert_eq!(s.negotiated_max_frame_bytes, MIN_RELAY_MAX_FRAME_BYTES);
    }
}
