use super::swarm_scalars::narrow_provenance_autonomy;

pub const WORKSPACE_AUTO: u8 = 2;

pub fn policy_access(
    host_normal: bool,
    estop: bool,
    scope_paused: bool,
    project_paused: bool,
    provider_disabled: bool,
) -> u8 {
    if host_normal && !estop && !scope_paused && !project_paused && !provider_disabled {
        1
    } else {
        0
    }
}

pub const fn approval_advances(approval_rejected: bool) -> u8 {
    if approval_rejected { 0 } else { 1 }
}

pub fn execution_ceiling(
    owner_cap: u8,
    unattended_cap: u8,
    attended: bool,
    is_blackbox: bool,
) -> u8 {
    let cap = if !attended && unattended_cap < owner_cap {
        unattended_cap
    } else {
        owner_cap
    };
    if is_blackbox && cap > WORKSPACE_AUTO {
        WORKSPACE_AUTO
    } else {
        cap
    }
}

pub fn effective_autonomy_rank(
    requested: u8,
    shape_cap: u8,
    ceiling: u8,
    parent_cap: u8,
    is_owner: bool,
) -> u8 {
    let shaped = if shape_cap < requested {
        shape_cap
    } else {
        requested
    };
    let capped = if ceiling < shaped { ceiling } else { shaped };
    narrow_provenance_autonomy(parent_cap, capped, is_owner)
}
