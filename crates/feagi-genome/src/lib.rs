// Lets the tests that are shared with other crates name this crate as every other crate does
#[cfg(test)]
extern crate self as feagi_genome;

pub mod basis;

pub mod data;
pub mod genome_worker;
