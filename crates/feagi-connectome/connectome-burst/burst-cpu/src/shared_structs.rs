use std::cmp::max;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseCount;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::{create_wrapped_quantized_decimal, create_wrapped_quantized_unsigned_integer};
use feagi_basis::feagi_basis_proc_common::bit_struct_builder;
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase};
use feagi_basis::SeededRandom;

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