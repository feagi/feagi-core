//! What the brain server writes as the old interface did, so that its programs go on working. Nothing else depends on
//! it: the REST server answers as the messages say if it is not given [`OldFormats`]

mod refusals;

/// The old forms of the REST server
pub struct OldFormats;
