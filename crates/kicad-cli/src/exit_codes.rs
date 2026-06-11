//! `CLI::EXIT_CODES` (`include/cli/exit_codes.h`).

pub const SUCCESS: i32 = 0;
pub const OK: i32 = 0;
pub const ERR_ARGS: i32 = 1;
pub const ERR_UNKNOWN: i32 = 2;
pub const ERR_INVALID_INPUT_FILE: i32 = 3;
pub const ERR_INVALID_OUTPUT_CONFLICT: i32 = 4;
/// Rules check violation count was greater than 0.
pub const ERR_RC_VIOLATIONS: i32 = 5;
pub const ERR_JOBS_RUN_FAILED: i32 = 6;
