//! Stores what a memory neuron's window looked like, so a twin area can play it again
//!
//! The neurons of a window go into blocks from a pool with a free list. Everything is a borrowed slice, so the same code runs
//! on a chip, where the pool never grows, and on a desktop, where the caller may give it a larger slice and link the new blocks in.
use crate::neuron_model_dynamics::memory_fire_hashing::record_pool::{PoolRecord, RecordPool, NO_RECORD};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::SpikeTrain;
use feagi_basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use serde::{Deserialize, Serialize};

/// How many neurons one block holds. 6 fills the block to 32 bytes with `u32` neuron indexes, with its link, burst, source and count
pub const REPLAY_NEURONS_PER_BLOCK: usize = 6;

/// What a link holds when there is no next block, and what a slot holds when it has no blocks
pub const NO_REPLAY_BLOCK: u32 = NO_RECORD;

/// A piece of a stored window: some neurons of one source, seen at one position of the window. 32 bytes with `u32` neuron indexes
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayBlock<FIQ: FeagiIndexQuantization> {
    /// The next block of the same slot, or of the free list
    next: u32,
    /// The position in the window, 0 being the oldest burst
    burst: u16,
    /// Which source of the memory area the neurons belong to
    source: u8,
    /// How many of `neurons` are valid
    used: u8,
    /// The neurons, as indexes into the source area
    neurons: [FIQ::NeuronIndexCountQuant; REPLAY_NEURONS_PER_BLOCK],
}

impl<FIQ: FeagiIndexQuantization> ReplayBlock<FIQ> {
    /// A block that holds nothing and links nowhere
    pub const EMPTY: Self = Self {
        next: NO_REPLAY_BLOCK,
        burst: 0,
        source: 0,
        used: 0,
        neurons: [<FIQ::NeuronIndexCountQuant as QuantizedElementBase>::QUANT_ZERO; REPLAY_NEURONS_PER_BLOCK],
    };
}

impl<FIQ: FeagiIndexQuantization> PoolRecord for ReplayBlock<FIQ> {
    const EMPTY: Self = Self::EMPTY;

    fn next(&self) -> u32 {
        self.next
    }

    fn set_next(&mut self, next: u32) {
        self.next = next;
    }
}

impl<FIQ: FeagiIndexQuantization> Default for ReplayBlock<FIQ> {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Which of up to 32 neurons fired at each position of a window of `out.len()` bursts, 0 being the oldest: bit `i` of a word is the
/// neuron `i`. `newest` is that word for the last burst. `trains` holds `words_per_neuron` words of spike train for each neuron, and is
/// empty for neurons without, which count as silent before the last burst
pub fn pack_fired(newest: u32, trains: &[u32], words_per_neuron: usize, out: &mut [u32]) {
    let depth = out.len();
    out.fill(0);
    for (bit, words) in trains.chunks_exact(words_per_neuron.max(1)).enumerate() {
        let train = SpikeTrain::new(words);
        for age in 1..depth {
            out[depth - 1 - age] |= u32::from(train.fired_ago(age as u32)) << bit;
        }
    }
    if let Some(last) = out.last_mut() {
        *last = newest;
    }
}

/// The pool has no free block left for what `store` was asked to keep
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayPoolFull;

/// The blocks of one memory area. `first_free` must start as `NO_REPLAY_BLOCK` and every entry of `first_of_slot` too, and
/// `link_new_blocks(0)` puts the blocks into the free list
pub struct ReplayPool<'a, FIQ: FeagiIndexQuantization> {
    blocks: RecordPool<'a, ReplayBlock<FIQ>>,
    first_of_slot: &'a mut [u32],
}

impl<'a, FIQ: FeagiIndexQuantization> ReplayPool<'a, FIQ> {
    /// Borrows the parts of a pool
    pub fn new(blocks: &'a mut [ReplayBlock<FIQ>], first_free: &'a mut u32, first_of_slot: &'a mut [u32]) -> Self {
        Self {
            blocks: RecordPool::new(blocks, first_free),
            first_of_slot,
        }
    }

    /// Puts the blocks from `from` to the end into the free list: for the first use (0), and after the caller gave the pool a longer
    /// slice (the old length). Blocks before `from` are not touched
    pub fn link_new_blocks(&mut self, from: usize) {
        self.blocks.link_new_records(from as u32);
    }

    /// How many blocks `neurons` neurons of one burst and source take
    pub const fn blocks_for(neurons: usize) -> usize {
        neurons.div_ceil(REPLAY_NEURONS_PER_BLOCK)
    }

    /// How many blocks are free. Walks the free list, so it is for checks, not for every burst
    pub fn free_blocks(&self) -> usize {
        self.blocks.free_records() as usize
    }

    /// Adds one burst of one source to a slot. `burst` is the position in the window. On `ReplayPoolFull` the slot keeps **nothing**, not
    /// even what was stored before, and all its blocks are free again, so a half stored replay can't play. A slot that doesn't exist has
    /// no room either
    pub fn store(
        &mut self,
        slot: FIQ::NeuronIndexCountQuant,
        burst: u16,
        source: u8,
        neurons: impl Iterator<Item = FIQ::NeuronIndexCountQuant>,
    ) -> Result<(), ReplayPoolFull> {
        let place = slot.quant_to_usize();
        if place >= self.first_of_slot.len() {
            return Err(ReplayPoolFull);
        }
        let mut current = NO_REPLAY_BLOCK;
        for neuron in neurons {
            if current == NO_REPLAY_BLOCK || usize::from(self.blocks.records()[current as usize].used) == REPLAY_NEURONS_PER_BLOCK {
                let Some(taken) = self.blocks.take() else {
                    self.forget(slot);
                    return Err(ReplayPoolFull);
                };
                // New blocks go to the front of the slot's chain, so nothing has to walk it
                let block = &mut self.blocks.records_mut()[taken as usize];
                *block = ReplayBlock::EMPTY;
                block.burst = burst;
                block.source = source;
                block.next = self.first_of_slot[place];
                self.first_of_slot[place] = taken;
                current = taken;
            }
            let block = &mut self.blocks.records_mut()[current as usize];
            block.neurons[usize::from(block.used)] = neuron;
            block.used += 1;
        }
        Ok(())
    }

    /// Calls `on_neuron(source, neuron)` for every neuron stored for position `burst` of the slot's window. The order is not specified (the
    /// latest stored blocks come first), because a twin gets a set of neurons
    pub fn play(&self, slot: FIQ::NeuronIndexCountQuant, burst: u16, mut on_neuron: impl FnMut(u8, FIQ::NeuronIndexCountQuant)) {
        let Some(&first) = self.first_of_slot.get(slot.quant_to_usize()) else {
            return;
        };
        let mut at = first;
        while at != NO_REPLAY_BLOCK {
            let block = &self.blocks.records()[at as usize];
            if block.burst == burst {
                for &neuron in &block.neurons[..usize::from(block.used)] {
                    on_neuron(block.source, neuron);
                }
            }
            at = block.next;
        }
    }

    /// Calls `on_neuron(burst, source, neuron)` for everything stored for a slot, in no specified order
    pub fn for_each_stored(&self, slot: FIQ::NeuronIndexCountQuant, mut on_neuron: impl FnMut(u16, u8, FIQ::NeuronIndexCountQuant)) {
        let Some(&first) = self.first_of_slot.get(slot.quant_to_usize()) else {
            return;
        };
        let mut at = first;
        while at != NO_REPLAY_BLOCK {
            let block = &self.blocks.records()[at as usize];
            for &neuron in &block.neurons[..usize::from(block.used)] {
                on_neuron(block.burst, block.source, neuron);
            }
            at = block.next;
        }
    }

    /// Gives all blocks of a slot back to the free list
    pub fn forget(&mut self, slot: FIQ::NeuronIndexCountQuant) {
        let Some(first) = self.first_of_slot.get_mut(slot.quant_to_usize()) else {
            return;
        };
        let mut at = core::mem::replace(first, NO_REPLAY_BLOCK);
        while at != NO_REPLAY_BLOCK {
            let following = self.blocks.records()[at as usize].next;
            self.blocks.give(at);
            at = following;
        }
    }

    /// Takes a twin out of the list: the blocks stored for it go back to the free list, and the blocks of the twins behind it name their
    /// source one place down. Walks every slot, so it is for edits, not for every burst
    pub fn remove_twin(&mut self, place: u8) {
        for slot in 0..self.first_of_slot.len() {
            let mut previous = NO_REPLAY_BLOCK;
            let mut at = self.first_of_slot[slot];
            while at != NO_REPLAY_BLOCK {
                let following = self.blocks.records()[at as usize].next;
                let source = self.blocks.records()[at as usize].source;
                if source == place {
                    if previous == NO_REPLAY_BLOCK {
                        self.first_of_slot[slot] = following;
                    } else {
                        self.blocks.records_mut()[previous as usize].next = following;
                    }
                    self.blocks.give(at);
                } else {
                    if source > place {
                        self.blocks.records_mut()[at as usize].source -= 1;
                    }
                    previous = at;
                }
                at = following;
            }
        }
    }
}
