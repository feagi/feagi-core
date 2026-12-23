//! What the synapses of each model pass on in a burst. Follows `synapse_cpu_parallel_dynamics` of `burst-cpu`, but a call is
//! for all synapses of one fired neuron or of a block of them, and they add to the input sum of their neuron directly. That
//! is safe as the engine runs on one core. Sums start each burst at 0 and are kept apart from the charges

pub mod voxel_multiplier;

use super::neuron_block::NeuronMask;
use super::potential_loops::PotentialLoops;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::QuantizedDecimalUnwrappedTrait;

/// Marker type the rules of each synapse model are implemented on. `Kind` is the `SM*QuantDefinition` of the model
pub struct S3SynapseDynamics<FIQ: FeagiIndexQuantization, Kind>(core::marker::PhantomData<(FIQ, Kind)>);

/// Neurons in a row that one source neuron reaches
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)] // Read from a saved brain where it is
pub struct S3Row<FIQ: FeagiIndexQuantization> {
    pub first_destination: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    pub count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
}

/// The inputs a destination area gets in a burst
pub struct AreaInputs<'a, DestinationQuant: QuantizedDecimalUnwrappedTrait> {
    /// One per neuron
    pub sums: &'a mut [CorticalAreaNeuronPotential<DestinationQuant>],
    /// One per block. A neuron counts as having got input if any of its synapses passed on something else than 0, also if
    /// they add up to 0
    pub got_input: &'a mut [NeuronMask],
}

pub trait SynapseS3Dynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    /// From each fired neuron of a block to the neurons in a row that it reaches, one row per neuron of the block
    fn process_model_synapses_in_rows<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: PotentialLoops>(
        source_potentials: &[CorticalAreaNeuronPotential<SourceQuant>],
        firing: NeuronMask,
        rows: &[S3Row<FIQ>],
        inputs: &mut AreaInputs<'_, DestinationQuant>,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
    );

    /// From one fired neuron to the neurons of a list
    fn process_model_synapses_listed<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: PotentialLoops>(
        source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
        destinations: &[CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>],
        inputs: &mut AreaInputs<'_, DestinationQuant>,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
    );

    /// From each fired neuron of a block to the one at the same place in a block of the destination. Both blocks have the same
    /// length. Gives which neurons got input
    fn process_model_synapses_one_to_one<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: PotentialLoops>(
        source_potentials: &[CorticalAreaNeuronPotential<SourceQuant>],
        firing: NeuronMask,
        destination_sums: &mut [CorticalAreaNeuronPotential<DestinationQuant>],
        axon_bundle_properties: &SM::AxonBundleDataProperties,
    ) -> NeuronMask;
}
