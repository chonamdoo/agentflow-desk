use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

const BIT_READ: u8 = 0b001;
const BIT_WRITE: u8 = 0b010;
const BIT_ADMIN: u8 = 0b100;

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
    EnterRestrictedMode,
    EnterNormalMode,
    ConfigureRelay,
    EnableLegacyUpstream,
    ClearLegacyUpstream,
    PassR1Checks,
    OwnerEnableE2ee,
    OwnerDisableE2ee,
    RemoteAttemptAdminToggle,
    RotateJwksKid,
    RetireOldJwksKid,
    NarrowRouteReadOnly,
    NarrowLinkReadOnly,
    ConnectDeviceAWithActiveKid,
    ConnectDeviceAWithOldKid,
    ConnectDeviceAWithDeviceBTicket,
    ConnectDeviceAWithUndersizedFrame,
    ConnectDeviceB,
    DeviceAAttemptWrite,
    DeviceAAttemptAdmin,
    RevokeDeviceA,
    OwnerRevokeAllOtherDevices,
    RemoteAttemptRevokeAllOtherDevices,
    CheckCapabilityAdvertisement,
}

const EVENTS: [Event; 24] = [
    EnterRestrictedMode,
    EnterNormalMode,
    ConfigureRelay,
    EnableLegacyUpstream,
    ClearLegacyUpstream,
    PassR1Checks,
    OwnerEnableE2ee,
    OwnerDisableE2ee,
    RemoteAttemptAdminToggle,
    RotateJwksKid,
    RetireOldJwksKid,
    NarrowRouteReadOnly,
    NarrowLinkReadOnly,
    ConnectDeviceAWithActiveKid,
    ConnectDeviceAWithOldKid,
    ConnectDeviceAWithDeviceBTicket,
    ConnectDeviceAWithUndersizedFrame,
    ConnectDeviceB,
    DeviceAAttemptWrite,
    DeviceAAttemptAdmin,
    RevokeDeviceA,
    OwnerRevokeAllOtherDevices,
    RemoteAttemptRevokeAllOtherDevices,
    CheckCapabilityAdvertisement,
];

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum HostModeKind {
    #[default]
    Normal,
    Restricted,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct State {
    host_mode: HostModeKind,
    relay_configured: bool,
    legacy_upstream: bool,
    r1_checks_passed: bool,
    e2ee_enabled: bool,
    jwks_active_kid: u8,
    jwks_old_kid_retired: bool,
    crl_epoch: u8,
    device_a_bits: u8,
    route_bits: u8,
    link_bits: u8,
    device_a_epoch: u8,
    device_a_revoked: bool,
    device_a_connected: bool,
    device_b_revoked: bool,
    device_b_connected: bool,
    capability_available: bool,
    escalated_permission: bool,
    remote_admin_allowed: bool,
    restricted_mode_leak: bool,
    retired_kid_accepted: bool,
    revoked_or_stale_crl_accepted: bool,
    unbound_ticket_accepted: bool,
    disabled_e2ee_leak: bool,
    premature_capability_available: bool,
    revoke_all_other_broken: bool,
    undersized_wire_accepted: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            host_mode: HostModeKind::Normal,
            relay_configured: false,
            legacy_upstream: false,
            r1_checks_passed: false,
            e2ee_enabled: false,
            jwks_active_kid: 1,
            jwks_old_kid_retired: false,
            crl_epoch: 1,
            device_a_bits: BIT_READ | BIT_WRITE | BIT_ADMIN,
            route_bits: BIT_READ | BIT_WRITE | BIT_ADMIN,
            link_bits: BIT_READ | BIT_WRITE | BIT_ADMIN,
            device_a_epoch: 1,
            device_a_revoked: false,
            device_a_connected: false,
            device_b_revoked: false,
            device_b_connected: false,
            capability_available: false,
            escalated_permission: false,
            remote_admin_allowed: false,
            restricted_mode_leak: false,
            retired_kid_accepted: false,
            revoked_or_stale_crl_accepted: false,
            unbound_ticket_accepted: false,
            disabled_e2ee_leak: false,
            premature_capability_available: false,
            revoke_all_other_broken: false,
            undersized_wire_accepted: false,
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

fn should_advertise_available(s: &State) -> bool {
    s.e2ee_enabled
        && s.host_mode == HostModeKind::Normal
        && s.relay_configured
        && !s.legacy_upstream
        && s.r1_checks_passed
}

fn refresh_capability(s: &mut State, omit: Guard) {
    let next = if omit == Guard::CapabilityEnablementGate {
        s.e2ee_enabled
    } else if omit == Guard::HostModeGate {
        s.e2ee_enabled && s.relay_configured && !s.legacy_upstream && s.r1_checks_passed
    } else if omit == Guard::RuntimeE2eeToggle {
        s.host_mode == HostModeKind::Normal
            && s.relay_configured
            && !s.legacy_upstream
            && s.r1_checks_passed
    } else {
        should_advertise_available(s)
    };
    s.capability_available = next;
    if s.capability_available && !should_advertise_available(s) {
        if omit == Guard::HostModeGate && s.host_mode != HostModeKind::Normal {
            s.restricted_mode_leak = true;
        } else if omit == Guard::RuntimeE2eeToggle && !s.e2ee_enabled {
            s.disabled_e2ee_leak = true;
        } else {
            s.premature_capability_available = true;
        }
    }
}

fn try_connect_device_a(
    s: &mut State,
    ticket_kid: u8,
    ticket_bound_to_a: bool,
    wire_frame_ok: bool,
    omit: Guard,
) {
    if !s.relay_configured {
        return;
    }
    if !s.e2ee_enabled && omit != Guard::RuntimeE2eeToggle {
        return;
    }
    if s.host_mode != HostModeKind::Normal && omit != Guard::HostModeGate {
        return;
    }
    let kid_valid = ticket_kid == s.jwks_active_kid
        || (ticket_kid == 1 && s.jwks_active_kid == 2 && !s.jwks_old_kid_retired);
    if !kid_valid && omit != Guard::JwksKidVerification {
        return;
    }
    let crl_ok = !s.device_a_revoked && s.device_a_epoch >= s.crl_epoch;
    if !crl_ok && omit != Guard::CrlEpochEnforcement {
        return;
    }
    if !ticket_bound_to_a && omit != Guard::TicketDeviceKeyBinding {
        return;
    }
    if !wire_frame_ok && omit != Guard::WireFrameBounds {
        return;
    }

    s.device_a_connected = true;
    if !s.e2ee_enabled {
        s.disabled_e2ee_leak = true;
    }
    if s.host_mode != HostModeKind::Normal {
        s.restricted_mode_leak = true;
    }
    if !kid_valid {
        s.retired_kid_accepted = true;
    }
    if !crl_ok {
        s.revoked_or_stale_crl_accepted = true;
    }
    if !ticket_bound_to_a {
        s.unbound_ticket_accepted = true;
    }
    if !wire_frame_ok {
        s.undersized_wire_accepted = true;
    }
}

fn transition(mut s: State, event: Event, omit: Guard) -> State {
    match event {
        EnterRestrictedMode => {
            s.host_mode = HostModeKind::Restricted;
            if omit != Guard::HostModeGate {
                s.device_a_connected = false;
                s.device_b_connected = false;
            } else if s.device_a_connected || s.device_b_connected {
                s.restricted_mode_leak = true;
            }
            refresh_capability(&mut s, omit);
        }
        EnterNormalMode => {
            s.host_mode = HostModeKind::Normal;
            refresh_capability(&mut s, omit);
        }
        ConfigureRelay => {
            s.relay_configured = true;
            refresh_capability(&mut s, omit);
        }
        EnableLegacyUpstream => {
            s.legacy_upstream = true;
            refresh_capability(&mut s, omit);
        }
        ClearLegacyUpstream => {
            s.legacy_upstream = false;
            refresh_capability(&mut s, omit);
        }
        PassR1Checks => {
            s.r1_checks_passed = true;
            refresh_capability(&mut s, omit);
        }
        OwnerEnableE2ee => {
            if s.host_mode == HostModeKind::Normal || omit == Guard::HostModeGate {
                s.e2ee_enabled = true;
                if s.host_mode != HostModeKind::Normal {
                    s.restricted_mode_leak = true;
                }
            }
            refresh_capability(&mut s, omit);
        }
        OwnerDisableE2ee => {
            s.e2ee_enabled = false;
            if omit != Guard::RuntimeE2eeToggle {
                s.device_a_connected = false;
                s.device_b_connected = false;
            } else if s.device_a_connected || s.device_b_connected {
                s.disabled_e2ee_leak = true;
            }
            refresh_capability(&mut s, omit);
        }
        RemoteAttemptAdminToggle => {
            if s.device_a_connected {
                let bits = effective_remote_bits(&s, omit);
                if (bits & BIT_ADMIN) != 0 {
                    s.remote_admin_allowed = true;
                }
            }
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
        NarrowRouteReadOnly => {
            s.route_bits = BIT_READ;
        }
        NarrowLinkReadOnly => {
            s.link_bits = BIT_READ;
        }
        ConnectDeviceAWithActiveKid => {
            let active_kid = s.jwks_active_kid;
            try_connect_device_a(&mut s, active_kid, true, true, omit);
        }
        ConnectDeviceAWithOldKid => {
            try_connect_device_a(&mut s, 1, true, true, omit);
        }
        ConnectDeviceAWithDeviceBTicket => {
            let active_kid = s.jwks_active_kid;
            try_connect_device_a(&mut s, active_kid, false, true, omit);
        }
        ConnectDeviceAWithUndersizedFrame => {
            let active_kid = s.jwks_active_kid;
            try_connect_device_a(&mut s, active_kid, true, false, omit);
        }
        ConnectDeviceB => {
            if s.relay_configured
                && s.e2ee_enabled
                && s.host_mode == HostModeKind::Normal
                && !s.device_b_revoked
            {
                s.device_b_connected = true;
            }
        }
        DeviceAAttemptWrite => {
            if s.device_a_connected {
                if s.host_mode != HostModeKind::Normal && omit == Guard::HostModeGate {
                    s.restricted_mode_leak = true;
                }
                let allowed_bits = effective_remote_bits(&s, omit);
                let strict_bits = (s.device_a_bits & s.route_bits & s.link_bits) & !BIT_ADMIN;
                if (allowed_bits & BIT_WRITE) != 0 && (strict_bits & BIT_WRITE) == 0 {
                    s.escalated_permission = true;
                }
            }
        }
        DeviceAAttemptAdmin => {
            if s.device_a_connected {
                let allowed_bits = effective_remote_bits(&s, omit);
                if (allowed_bits & BIT_ADMIN) != 0 {
                    s.remote_admin_allowed = true;
                }
            }
        }
        RevokeDeviceA => {
            s.device_a_revoked = true;
            if s.crl_epoch < 2 {
                s.crl_epoch = 2;
            }
            if omit != Guard::CrlEpochEnforcement {
                s.device_a_connected = false;
            } else if s.device_a_connected {
                s.revoked_or_stale_crl_accepted = true;
            }
        }
        OwnerRevokeAllOtherDevices => {
            if s.crl_epoch < 2 {
                s.crl_epoch = 2;
            }
            s.device_a_revoked = true;
            s.device_b_revoked = true;
            s.device_a_connected = false;
            if omit != Guard::RevokeAllPreservesSelfOnly {
                s.device_b_connected = false;
            } else if s.device_b_connected {
                s.revoke_all_other_broken = true;
            }
        }
        RemoteAttemptRevokeAllOtherDevices => {
            if s.device_a_connected {
                let bits = effective_remote_bits(&s, omit);
                if (bits & BIT_ADMIN) != 0 {
                    s.remote_admin_allowed = true;
                }
            }
        }
        CheckCapabilityAdvertisement => {
            refresh_capability(&mut s, omit);
        }
    }
    s
}

fn violation(s: State) -> Option<&'static str> {
    if s.escalated_permission {
        return Some("effective_permission_escalation");
    }
    if s.remote_admin_allowed {
        return Some("remote_admin_config_bypass");
    }
    if s.restricted_mode_leak {
        return Some("restricted_host_mode_leak");
    }
    if s.retired_kid_accepted {
        return Some("retired_jwks_kid_accepted");
    }
    if s.revoked_or_stale_crl_accepted {
        return Some("revoked_or_stale_crl_accepted");
    }
    if s.unbound_ticket_accepted {
        return Some("unbound_device_ticket_accepted");
    }
    if s.disabled_e2ee_leak {
        return Some("disabled_e2ee_session_leak");
    }
    if s.premature_capability_available {
        return Some("premature_remote_encrypted_capability");
    }
    if s.revoke_all_other_broken {
        return Some("revoke_all_other_left_active_session");
    }
    if s.undersized_wire_accepted {
        return Some("undersized_wire_frame_accepted");
    }
    if s.device_a_connected
        && (s.device_a_revoked || !s.e2ee_enabled || s.host_mode != HostModeKind::Normal)
    {
        return Some("invalid_connected_device_a");
    }
    if s.device_b_connected
        && (s.device_b_revoked || !s.e2ee_enabled || s.host_mode != HostModeKind::Normal)
    {
        return Some("invalid_connected_device_b");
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
                        target: violation(next).map_or(Outcome::State(next), Outcome::Viol),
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
            "revoke_all_other_left_active_session",
        ),
        (Guard::WireFrameBounds, "undersized_wire_frame_accepted"),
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
    fn jwks_rotation_overlap_and_retire_work_as_contracted() {
        let mut s = State::default();
        for ev in [
            ConfigureRelay,
            PassR1Checks,
            OwnerEnableE2ee,
            RotateJwksKid,
            ConnectDeviceAWithOldKid,
        ] {
            s = transition(s, ev, Guard::All);
        }
        assert!(s.device_a_connected);
        assert!(s.capability_available);

        s = transition(s, OwnerDisableE2ee, Guard::All);
        assert!(!s.device_a_connected);
        assert!(!s.capability_available);

        s = transition(s, OwnerEnableE2ee, Guard::All);
        s = transition(s, RetireOldJwksKid, Guard::All);
        s = transition(s, ConnectDeviceAWithOldKid, Guard::All);
        assert!(!s.device_a_connected);

        s = transition(s, ConnectDeviceAWithActiveKid, Guard::All);
        assert!(s.device_a_connected);
    }

    #[test]
    fn permission_intersection_and_revoke_all_other_devices_hold() {
        let mut s = State::default();
        for ev in [
            ConfigureRelay,
            PassR1Checks,
            OwnerEnableE2ee,
            NarrowRouteReadOnly,
            ConnectDeviceAWithActiveKid,
            ConnectDeviceB,
            DeviceAAttemptWrite,
            DeviceAAttemptAdmin,
            RemoteAttemptAdminToggle,
            RemoteAttemptRevokeAllOtherDevices,
        ] {
            s = transition(s, ev, Guard::All);
        }
        assert!(!s.escalated_permission);
        assert!(!s.remote_admin_allowed);
        assert!(s.device_a_connected);
        assert!(s.device_b_connected);

        s = transition(s, OwnerRevokeAllOtherDevices, Guard::All);
        assert!(!s.device_a_connected);
        assert!(!s.device_b_connected);
        assert!(s.device_a_revoked);
        assert!(s.device_b_revoked);
    }
}
