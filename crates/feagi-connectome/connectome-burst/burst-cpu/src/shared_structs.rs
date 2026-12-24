use std::cmp::max;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseCount;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::{create_wrapped_quantized_decimal, create_wrapped_quantized_unsigned_integer};
use feagi_basis::feagi_basis_proc_common::bit_struct_builder;
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase};

//region Cortical Area

bit_struct_builder! {
    u8,
    pub CorticalAreaUbiquitousFlags,
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
    /// Cortical Area Level Boolean Flags. Has genome properties, but also scratch data used during
    /// processing. Used during neuron dynamics, neuron post processing, intra-neuron-synapse phase.
    /// Only modified by configuration / genome logic
    {
        property_is_psp_uniform, // Cortical property, read during neuron processing phase,
        property_is_psp_using_neuron_potential, // Cortical property, read during neuron processing phase
        property_is_visualizer_active, // Cortical property or config set, read during intra-neuron-synapse phase
        scratch_has_neuron_postprocessors, // set by calculation, read during neuron postprocessing
        scratch_has_neuron_spike_trains, // set by calculation, read during intra-neuron-synapse phase
    }
}

//endregion

//region Chance

/// A random looking number that is not drawn but worked out, from the numbers that say what it is for (such
/// as a seed, a burst and a neuron). The same ones always give the same number, on every platform and
/// whatever runs at the same time. Needs no source of random numbers, no state to keep and no memory.
///
/// Start with a seed, then add what sets this number apart from all others. The order matters. Not for
/// anything that has to be secret!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeededRandom(u32);

// The numbers of the PCG hash (RXS-M-XS, 32 bit), as earlier FEAGI versions used them. All numbers here are
// part of every result: changing one changes what a run seed does!
const PCG_MULTIPLIER: u32 = 747_796_405;
const PCG_INCREMENT: u32 = 2_891_336_453;
const PCG_OUTPUT_MULTIPLIER: u32 = 277_803_737;
/// Added before each number, so that a 0 changes the result as well
const STEP: u32 = 0x9E37_79B9;
/// How many different numbers there are
const HOW_MANY: f32 = 4_294_967_296.0;

impl SeededRandom {
    pub const fn from_seed(seed: u64) -> Self {
        Self(pcg_hash(pcg_hash(low_half(seed)) ^ high_half(seed)))
    }

    /// Another number for every value
    pub const fn with(self, value: u32) -> Self {
        Self(pcg_hash(self.0.wrapping_add(STEP) ^ value))
    }

    /// Another number for every position, such as that of a neuron. The same as [`Self::with`] if it
    /// fits 32 bits
    pub const fn with_position(self, position: usize) -> Self {
        let position = position as u64;
        let random = self.with(low_half(position));
        if high_half(position) == 0 {
            random
        } else {
            random.with(high_half(position))
        }
    }

    /// True with the given chance, from 0 (never) to 1 (always)
    pub fn happens(self, chance: f32) -> bool {
        // The highest numbers round up to 1, so without the first part 1 would not be always
        chance >= 1.0 || (self.0 as f32 / HOW_MANY) < chance
    }
}

const fn pcg_hash(input: u32) -> u32 {
    let state = input.wrapping_mul(PCG_MULTIPLIER).wrapping_add(PCG_INCREMENT);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(PCG_OUTPUT_MULTIPLIER);
    (word >> 22) ^ word
}

const fn low_half(value: u64) -> u32 {
    value as u32
}

const fn high_half(value: u64) -> u32 {
    (value >> 32) as u32
}

/// What a neuron leaves to chance in a burst. Two numbers the engine has anyway, and nothing is worked out
/// before a model asks
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeuronRandom {
    /// The same for all neurons of the burst
    burst: SeededRandom,
    /// The number of the neuron in its engine, so that no two neurons of any area are in step
    neuron: usize,
}

impl NeuronRandom {
    pub fn new(burst: SeededRandom, neuron: usize) -> Self {
        Self { burst, neuron }
    }

    /// Gives the same every time for this neuron in this burst. A model that leaves more than one thing to
    /// chance has to tell them apart using [`SeededRandom::with`]
    pub fn get(&self) -> SeededRandom {
        self.burst.with_position(self.neuron)
    }
}

//endregion

//region Neuron Inputs

create_wrapped_quantized_unsigned_integer!(
    /// Index of a slot a single synapse writes its output to, within the slots of the membrane
    /// potential quantization of its destination neuron
    pub NeuronInputSlotIndex
);

/// The slots a neuron sums its incoming potential from, one after another. As every synapse has a
/// slot of its own, they can all be written in parallel
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeuronInputSlots<FIQ: FeagiIndexQuantization> {
    /// Means nothing if `count` is 0
    pub start: NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>,
    pub count: SynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> NeuronInputSlots<FIQ> {
    /// Of a neuron no synapse enters
    pub const NONE: Self = Self {
        start: NeuronInputSlotIndex::QUANT_ZERO,
        count: SynapseCount::QUANT_ZERO,
    };
}

//endregion

//region Neuron

bit_struct_builder! {
    u8,
    pub PerNeuronUbiquitousFlags,
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
    /// Within a single byte, stores various boolean flags about the configuration of post potential
    /// neuron behavior, such as overrides of firing behavior and logic. It also carries a single
    /// final result bit for if the neuron is firing, which is used to retain this context between
    /// burst phases. This is written to by config change (rarely) and during neuron dynamics phase,
    /// and read during cortical post processing phase
    {
        scratch_is_getting_incoming_fire, // 0
        scratch_is_firing, // 1
        property_is_probe_repressing_fire, // 2
        property_is_probe_forcing_fire, // 3
        property_is_psp_uniform, // 4
        property_is_psp_using_neuron_potential, // 5
        scratch_is_forced_to_fire, // 6: fires in the next burst whatever its model says. Cleared when used
        scratch_is_held_silent, // 7: stays silent in the next burst and loses its input. Cleared when used
    }
}

/// What something other than its model has decided for a neuron in this burst. Counts for one burst
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeuronOverride {
    None,
    Fire,
    StaySilent,
}

impl PerNeuronUbiquitousFlags {

    /// Given neuron model firing result, calculates if the final psp is of firing or not, stores
    /// it and returns it as well
    pub fn process_neuron_firing(&mut self, is_neuron_model_firing: bool) -> bool {
        let mut is_firing = is_neuron_model_firing & !self.property_is_probe_repressing_fire();
        is_firing |= self.property_is_probe_forcing_fire();
        self.set_scratch_is_firing(is_firing);
        is_firing
    }

    /// Makes the neuron fire in the next burst with a potential of its own, which the caller then sets in place of the charge. False if
    /// it was forced already: the first one wins, so the potential stays as it is
    #[inline(always)]
    pub(crate) fn force_to_fire(&mut self) -> bool {
        if self.scratch_is_forced_to_fire() {
            return false;
        }
        self.set_scratch_is_forced_to_fire(true);
        // What came through synapses is replaced too. Left on, the model would take the potential for input, and rest after it
        self.set_scratch_is_getting_incoming_fire(false);
        true
    }

    /// Gives what was decided for this burst, and clears it. Firing wins over staying silent
    pub fn take_override(&mut self) -> NeuronOverride {
        let is_forced = self.scratch_is_forced_to_fire();
        let is_held = self.scratch_is_held_silent();
        if !(is_forced || is_held) {
            return NeuronOverride::None;
        }
        self.set_scratch_is_forced_to_fire(false);
        self.set_scratch_is_held_silent(false);
        if is_forced {
            NeuronOverride::Fire
        } else {
            NeuronOverride::StaySilent
        }
    }
}


create_wrapped_quantized_decimal!(
    /// When psp uniformity is DISABLED, we divide the membrane potential by the number of outgoing
    /// connection, for each connection. However, since storing the connection count as an int,
    /// then turning it into a float, then dividing with it is slow, here we precompute that into
    /// this struct. This is read during neuron dynamics phase, modified by external tuning
    // TODO This may actually be bad behavior, as synapses that slowly die will result in sudden
    // jumps in sharing ratios
    pub InverseOutgoingConnectionCount
);

impl<Q: QuantizedDecimalUnwrappedTrait> InverseOutgoingConnectionCount<Q> {
    /// Defines a new inverse count from a number of connections uint. If 0 is supplied, it rounds
    /// up to one
    pub fn new_from_count<FIQ: FeagiIndexQuantization>(number_connections: FIQ::SynapseIndexCountQuant) -> Self {
        // We don't want to end up dividing by 0
        let number_connections = max(FIQ::SynapseIndexCountQuant::QUANT_ONE, number_connections);
        let as_decimal: Q = Q::from_quantized_unsigned_integer(number_connections);
        Self(as_decimal.reciprocal())
    }
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;

    /// A run seed repeats what was left to chance by these numbers, so they must never change
    #[test]
    fn numbers_never_change() {
        assert_eq!(SeededRandom::from_seed(0), SeededRandom(817_759_070));
        assert_eq!(SeededRandom::from_seed(u64::MAX - 1).with(7), SeededRandom(2_970_023_819));
        assert_eq!(
            SeededRandom::from_seed(1).with(0x0506_0708).with(0x0102_0304).with_position(9),
            SeededRandom(2_056_679_925)
        );
    }

    #[test]
    fn every_part_gives_another_number() {
        let random = SeededRandom::from_seed(5);
        let others = [
            random.with(0),
            random.with(1),
            random.with(0).with(1),
            random.with(1).with(0),
            SeededRandom::from_seed(5 + (1 << 32)),
        ];
        for (position, other) in others.iter().enumerate() {
            assert_ne!(*other, random);
            assert!(!others[..position].contains(other), "{other:?}");
        }
    }

    /// Positions above 32 bits, which no area in a test can have
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn both_halves_of_positions_count() {
        let random = SeededRandom::from_seed(1);
        assert_eq!(random.with_position(7), random.with(7));
        assert_eq!(random.with_position((3 << 32) + 7), random.with(7).with(3));
    }

    #[test]
    fn never_and_always_hold_for_every_number() {
        for number in [0, 1, u32::MAX / 2, u32::MAX - 1, u32::MAX] {
            let random = SeededRandom(number);
            assert!(!random.happens(0.0) && !random.happens(-1.0) && !random.happens(f32::NAN), "{number}");
            assert!(random.happens(1.0) && random.happens(2.0), "{number}");
        }
    }

    const SIDE: u32 = 600;

    /// As for a neuron in a burst
    fn of(seed: u64, burst: u32, neuron: u32) -> SeededRandom {
        SeededRandom::from_seed(seed).with(burst).with(neuron)
    }

    fn count(happens: impl Fn(u32, u32) -> bool) -> f64 {
        (0..SIDE)
            .flat_map(|burst| (0..SIDE).map(move |neuron| (burst, neuron)))
            .filter(|(burst, neuron)| happens(*burst, *neuron))
            .count() as f64
    }

    /// Within 4 standard deviations of what independent numbers would give, for what usually tells two apart:
    /// neighbouring neurons and bursts, and seeds that are close to each other
    #[test]
    fn they_happen_as_often_as_they_should_and_not_together() {
        let is_near = |counted: f64, chance: f64| {
            let tried = f64::from(SIDE * SIDE);
            (counted - tried * chance).abs() < 4.0 * (tried * chance * (1.0 - chance)).sqrt()
        };

        for chance in [0.02f32, 0.05, 0.25, 0.5, 0.9] {
            let counted = count(|burst, neuron| of(1, burst, neuron).happens(chance));
            assert!(is_near(counted, f64::from(chance)), "{counted} for a chance of {chance}");
        }
        // Of two independent numbers, both or neither happen half of the time
        let others: [(&str, u64, u32, u32); 4] = [
            ("neuron", 1, 0, 1),
            ("burst", 1, 1, 0),
            ("seed", 2, 0, 0),
            // What the burst index of the engine goes round after
            ("round of the burst index", 1, 32_769, 0),
        ];
        for (what, seed, later, further) in others {
            let same = count(|burst, neuron| of(1, burst, neuron).happens(0.5) == of(seed, burst + later, neuron + further).happens(0.5));
            assert!(is_near(same, 0.5), "{same} of {} alike with another {what}", SIDE * SIDE);
        }
    }
}
