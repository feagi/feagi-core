//! Fixed names of the parts of FEAGI that log, so filters keep working when code moves. Add a name together with its first log call.

/// The burst engine
pub const BURST: &str = "feagi::burst";

/// Genome loading and conversion
pub const GENOME: &str = "feagi::genome";
/// Opening connections and listening for them
pub const NETWORK: &str = "feagi::network";
