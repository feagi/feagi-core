use serde::{Deserialize, Serialize};

pub mod request;

/// A human-readable identifier that identifies a specific controller / agent instance
#[derive(Clone, Debug, PartialEq, Hash, Serialize, Deserialize)]
pub struct FeagiAgentIdentifier(heapless::String<16>);


impl FeagiAgentIdentifier {
    pub const STRING_LENGTH: usize = 16;

    pub const fn from_const(identifier: heapless::String<16>) -> Self {Self(identifier)}

    pub fn new(identifier: heapless::String<16>) -> Self {Self(identifier)}



}

// TODO from 'static str (cant do it in const)

// TODO try from String




