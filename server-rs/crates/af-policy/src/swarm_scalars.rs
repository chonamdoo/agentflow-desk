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

pub const SLICE_DRAFT: u8 = 0;
pub const SLICE_SCOPED: u8 = 1;
pub const SLICE_APPROVED: u8 = 2;
pub const SLICE_SUBMITTING: u8 = 3;
pub const SLICE_SUBMITTED: u8 = 4;
pub const SLICE_WITHDRAWN: u8 = 5;
pub const SLICE_UNKNOWN: u8 = 6;

pub fn slice_edge_allowed(from: u8, to: u8) -> bool {
    if from == SLICE_DRAFT {
        (to == SLICE_SCOPED) | (to == SLICE_WITHDRAWN)
    } else if from == SLICE_SCOPED {
        (to == SLICE_APPROVED) | (to == SLICE_WITHDRAWN)
    } else if from == SLICE_APPROVED || from == SLICE_UNKNOWN {
        to == SLICE_WITHDRAWN
    } else {
        (from == SLICE_SUBMITTING) & (to == SLICE_UNKNOWN)
    }
}

pub const fn narrow_elevation_grant_rank(previous: u8, current: u8) -> u8 {
    if previous < current {
        previous
    } else {
        current
    }
}
