


// The engine uses rayon (so std threading), and builds on `shared_structs` and neural-basis's engine trait
#[cfg(feature = "burst-cpu")]
pub mod rayon_engine;
