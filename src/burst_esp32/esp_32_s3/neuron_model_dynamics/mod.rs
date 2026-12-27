//! What the neurons of each model do in a burst. Follows `neuron_model_dynamics` of `burst-cpu`, but a call is for a block
//! of neurons, and what an area's settings decide is decided once, when they are set

pub mod exclusive_power;
pub mod feagi_legacy;

use super::neuron_block::{NeuronMask, NEURONS_PER_BLOCK};
use super::potential_loops::PotentialLoops;
use super::seeded_random::SeededRandom;
use crate::burst_basis::neuron_io::NeuronSignal;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::basis::create_wrapped_quantized_decimal;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};

create_wrapped_quantized_decimal!(
    /// What a neuron multiplies its outgoing potential with where its synapses share it: 1 divided by how many it has
    pub InverseOutgoingConnectionCount
);

impl<Q: QuantizedDecimalUnwrappedTrait> InverseOutgoingConnectionCount<Q> {
    /// A neuron without synapses counts as having one
    pub fn new_from_count<FIQ: FeagiIndexQuantization>(number_connections: FIQ::SynapseIndexCountQuant) -> Self {
        let at_least_one = if number_connections == FIQ::SynapseIndexCountQuant::QUANT_ZERO {
            FIQ::SynapseIndexCountQuant::QUANT_ONE
        } else {
            number_connections
        };
        Self(Q::from_quantized_unsigned_integer(at_least_one).reciprocal())
    }
}

/// Adds signals from outside to what the neurons of an area hold or to their sums, in the order they came
fn add_signals<FIQ: FeagiIndexQuantization, Q: QuantizedDecimalUnwrappedTrait>(
    to: &mut [CorticalAreaNeuronPotential<Q>],
    signals: &[NeuronSignal<FIQ>],
) {
    for signal in signals {
        to[signal.neuron.quant_to_usize()] += CorticalAreaNeuronPotential::new(Q::from_quantization(signal.potential));
    }
}

/// The spike trains of a block, one after another and all of the same number of words
#[derive(Clone, Copy, Debug)]
pub struct BlockSpikeTrains<'a> {
    words: &'a [u32],
    words_per_neuron: usize,
}

impl<'a> BlockSpikeTrains<'a> {
    pub const fn new(words: &'a [u32], words_per_neuron: usize) -> Self {
        Self { words, words_per_neuron }
    }

    fn of_neuron(&self, neuron: usize) -> SpikeTrain<'a> {
        let start = neuron * self.words_per_neuron;
        SpikeTrain::new(&self.words[start..start + self.words_per_neuron])
    }

    /// One word per neuron. None where they have another number of them, which is also so in an area whose limit was longer once
    fn single_words(&self) -> Option<&'a [u32]> {
        (self.words_per_neuron == 1).then_some(self.words)
    }
}

/// What the neurons of a block leave to chance in a burst. The same numbers as in every other engine, if each neuron has
/// the same position there
#[derive(Clone, Copy, Debug)]
pub struct BlockRandom {
    burst: SeededRandom,
    first_neuron: usize,
}

impl BlockRandom {
    /// `first_neuron` is the position of the first neuron of the block among all neurons of the engine
    pub const fn new(burst: SeededRandom, first_neuron: usize) -> Self {
        Self { burst, first_neuron }
    }

    fn of_neuron(&self, neuron: usize) -> SeededRandom {
        self.burst.with_position(self.first_neuron + neuron)
    }
}

/// The data of up to [`NEURONS_PER_BLOCK`] neurons in a row of one area. Slices have one element per neuron
pub struct NeuronBlock<'a, NM: NeuronModel> {
    /// Goes in as the charge kept plus the input. Comes out as the outgoing potential of a neuron that fires, and as the
    /// charge kept by one that doesn't
    pub potentials: &'a mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
    /// None where the settings of the area never change it from the default
    pub internal: Option<&'a mut [NM::NeuronDataInternal]>,
    /// None where all neurons of the area have the default
    pub variance: Option<&'a [NM::NeuronDataVariance]>,
    /// None where the neurons of the area don't share their potential
    pub inverse_outgoing_connection_counts: Option<&'a [InverseOutgoingConnectionCount<NM::MembranePotentialQuant>]>,
    /// Which neurons can change without input. All of them once a brain is loaded or edited, then the rules keep it up to
    /// date. A block with neither input nor busy neurons can be passed over: nothing in it changes and none of it fires
    pub busy: &'a mut NeuronMask,
    /// Up to the burst before
    pub spike_trains: BlockSpikeTrains<'a>,
    pub random: BlockRandom,
}

impl<NM: NeuronModel> NeuronBlock<'_, NM> {
    fn all(&self) -> NeuronMask {
        NeuronMask::first(self.potentials.len())
    }
}

/// Marker type the rules of each neuron model are implemented on. `Kind` is the `NM*QuantKind` of the model, so each model
/// gets one implementation for all of its quantizations
pub struct S3NeuronDynamics<FIQ: FeagiIndexQuantization, Kind>(core::marker::PhantomData<(FIQ, Kind)>);

pub trait NeuronS3Dynamics<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    /// What the neurons of an area would otherwise each work out from its properties
    type AreaValues;

    /// Called per area whenever its properties are set
    fn process_model_cortical_area_properties(cortical_properties: &NM::CorticalDataProperties) -> Self::AreaValues;

    /// Called per block. Gives which neurons fire. `got_input` has those that got any input, also if it adds up to nothing
    fn process_model_block_dynamics(
        block: &mut NeuronBlock<'_, NM>,
        got_input: NeuronMask,
        cortical_properties: &NM::CorticalDataProperties,
        area_values: &Self::AreaValues,
    ) -> NeuronMask;

    /// Called per block with what the inputs of its neurons add up to. Adds to each potential what the neuron takes in of it, and
    /// sets the sums back to 0. Those of neurons without input must be 0
    fn process_model_block_inputs(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        sums: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        got_input: NeuronMask,
        cortical_properties: &NM::CorticalDataProperties,
    );

    /// Called per area with signals from outside, all for neurons it has. Adds to each potential what the neuron takes in of them.
    /// The `sums` of the area are 0 before and after it
    fn process_model_outside_signals(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        sums: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        signals: &[NeuronSignal<FIQ>],
        cortical_properties: &NM::CorticalDataProperties,
    );

    /// Called per block. Runs the model, then sets the outgoing potentials of the neurons that fire. DO NOT override
    /// this implementation!
    fn process_block_dynamics_for_psp(
        block: &mut NeuronBlock<'_, NM>,
        got_input: NeuronMask,
        cortical_properties: &NM::CorticalDataProperties,
        area_values: &Self::AreaValues,
        universal_properties: &NeuronModelUniversalCorticalProperties<NM>,
    ) -> NeuronMask
    where
        NM::MembranePotentialQuant: PotentialLoops,
    {
        let neurons = block.potentials.len();
        debug_assert!(neurons <= NEURONS_PER_BLOCK);
        debug_assert!(block.internal.as_ref().is_none_or(|internal| neurons == internal.len()));
        debug_assert!(block.variance.is_none_or(|variance| neurons == variance.len()));
        // An area may have shares that it no longer uses
        let shares = block.inverse_outgoing_connection_counts.filter(|_| !universal_properties.is_psp_uniform);
        debug_assert!(universal_properties.is_psp_uniform || shares.is_some_and(|shares| neurons == shares.len()));

        let firing = Self::process_model_block_dynamics(block, got_input, cortical_properties, area_values);
        let potentials = &mut *block.potentials;
        let of_the_area = universal_properties.cortical_level_psp;
        match (universal_properties.is_psp_using_neuron_potential, shares) {
            (true, None) => {}
            (true, Some(shares)) => PotentialLoops::take_shares(potentials, firing, shares),
            (false, None) => PotentialLoops::set(potentials, firing, of_the_area),
            (false, Some(shares)) => PotentialLoops::set_to_shares(potentials, firing, of_the_area, shares),
        }
        firing
    }
}
