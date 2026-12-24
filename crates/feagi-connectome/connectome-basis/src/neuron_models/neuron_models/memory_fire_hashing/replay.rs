//! What the genome and every engine agree on about the replay of a memory in twin areas

/// How many twins a memory area can have, as the replay of an engine names the source of a stored neuron in one byte
pub const MOST_REPLAY_TWINS: u16 = u8::MAX as u16 + 1;
