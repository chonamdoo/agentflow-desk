pub const APPROVED: u8 = 1;
pub const WITHDRAWN: u8 = 0;
pub const UNAPPROVED: u8 = 2;
pub const SUPERVISED: u8 = 1;

pub fn classify_slice_approval(observed_estop_epoch: u64, batch_estop_epoch: u64) -> u8 {
    if observed_estop_epoch == batch_estop_epoch {
        APPROVED
    } else {
        WITHDRAWN
    }
}

pub fn can_dispatch_slice(state: u8, estop_active: bool, epoch_match: bool) -> bool {
    state == APPROVED && !estop_active && epoch_match
}

pub fn narrow_provenance_autonomy(parent_level: u8, requested_level: u8, is_owner: bool) -> u8 {
    let level = if requested_level < parent_level {
        requested_level
    } else {
        parent_level
    };
    if !is_owner && level > SUPERVISED {
        SUPERVISED
    } else {
        level
    }
}
