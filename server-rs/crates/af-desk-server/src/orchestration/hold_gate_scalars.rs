pub const HOLD_MODE_NONE: u8 = 0;
pub const HOLD_MODE_CANCEL: u8 = 1;
pub const HOLD_MODE_PAUSE: u8 = 2;

pub const PAUSE_RELEASE_OK: u8 = 0;
pub const PAUSE_RELEASE_ERR_NOT_ACTIVE: u8 = 1;
pub const PAUSE_RELEASE_ERR_CANCEL_NEEDS_DRAIN: u8 = 2;
pub const PAUSE_RELEASE_ERR_STALE_ESTOP: u8 = 3;

pub fn can_activate_generation(last_generation: u64, generation: u64) -> bool {
    if generation <= last_generation {
        false
    } else {
        generation > 0
    }
}

pub fn should_record_estop_observation(has_seen: bool, seen_epoch: u64, estop_epoch: u64) -> bool {
    if !has_seen {
        true
    } else {
        estop_epoch > seen_epoch
    }
}

pub fn should_apply_estop_observation(
    has_seen: bool,
    seen_epoch: u64,
    seen_active: bool,
    has_active_hold: bool,
    active: bool,
    estop_epoch: u64,
) -> bool {
    if !has_seen {
        true
    } else if estop_epoch < seen_epoch {
        false
    } else if estop_epoch == seen_epoch {
        if active {
            if seen_active { !has_active_hold } else { false }
        } else {
            false
        }
    } else {
        true
    }
}

pub fn classify_pause_release(mode_tag: u8, hold_epoch: u64, observed_estop_epoch: u64) -> u8 {
    if mode_tag == HOLD_MODE_NONE {
        PAUSE_RELEASE_ERR_NOT_ACTIVE
    } else if mode_tag == HOLD_MODE_CANCEL {
        PAUSE_RELEASE_ERR_CANCEL_NEEDS_DRAIN
    } else if mode_tag == HOLD_MODE_PAUSE {
        if observed_estop_epoch <= hold_epoch {
            PAUSE_RELEASE_ERR_STALE_ESTOP
        } else {
            PAUSE_RELEASE_OK
        }
    } else {
        PAUSE_RELEASE_ERR_NOT_ACTIVE
    }
}
