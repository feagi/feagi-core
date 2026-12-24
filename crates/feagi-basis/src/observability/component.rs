//! Names that say which part of FEAGI a log message comes from.
//!
//! These are fixed names rather than module paths, so filters keep working when code moves.
//! Add a name together with its first log call.

/// The burst engine
pub const BURST: &str = "feagi::burst";

/// Genome loading and conversion
pub const GENOME: &str = "feagi::genome";
