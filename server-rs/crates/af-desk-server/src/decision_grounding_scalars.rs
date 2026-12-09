pub const GROUNDING_OK: u8 = 0;
pub const GROUNDING_LINE_OUT_OF_RANGE: u8 = 1;

pub const FILE_ADMIT_CHECK: u8 = 0;
pub const FILE_ADMIT_CACHED: u8 = 1;
pub const FILE_ADMIT_SKIP: u8 = 2;

pub const MAX_GROUNDING_FILES_PER_TURN: u64 = 32;
pub const MAX_GENUI_BLOCKS_PER_ITEM: u64 = 8;
pub const MAX_GENUI_BLOCKS_BYTES: u64 = 262_144;

pub fn classify_line_range(line: u64, line_end: u64, has_line_end: bool, line_count: u64) -> u8 {
    if line > line_count {
        GROUNDING_LINE_OUT_OF_RANGE
    } else if has_line_end {
        if line_end > line_count {
            GROUNDING_LINE_OUT_OF_RANGE
        } else {
            GROUNDING_OK
        }
    } else {
        GROUNDING_OK
    }
}

pub fn fence_closes(
    open_is_backtick: bool,
    open_len: u64,
    close_is_backtick: bool,
    close_len: u64,
) -> bool {
    if open_is_backtick == close_is_backtick {
        close_len >= open_len
    } else {
        false
    }
}

pub fn admit_grounding_file(distinct_files_checked: u64, already_cached: bool) -> u8 {
    if already_cached {
        FILE_ADMIT_CACHED
    } else if distinct_files_checked >= MAX_GROUNDING_FILES_PER_TURN {
        FILE_ADMIT_SKIP
    } else {
        FILE_ADMIT_CHECK
    }
}

pub fn admit_genui_block(blocks_kept: u64, bytes_kept: u64, block_bytes: u64) -> bool {
    if blocks_kept < MAX_GENUI_BLOCKS_PER_ITEM {
        if block_bytes <= MAX_GENUI_BLOCKS_BYTES {
            bytes_kept <= MAX_GENUI_BLOCKS_BYTES - block_bytes
        } else {
            false
        }
    } else {
        false
    }
}
