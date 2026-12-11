pub fn policy_access(host_normal: bool, estop: bool, provider_disabled: bool) -> u8 {
    if host_normal && !estop && !provider_disabled {
        1
    } else {
        0
    }
}

pub const fn approval_advances(approval_rejected: bool) -> u8 {
    if approval_rejected { 0 } else { 1 }
}
