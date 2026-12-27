use super::{AreaInputs, S3Row, S3SynapseDynamics, SynapseS3Dynamics};
use crate::burst_esp32::esp_32_s3::neuron_block::{mark_neuron, mark_neurons, NeuronMask};
use crate::burst_esp32::esp_32_s3::potential_loops::PotentialLoops;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierDefinition, SMV2VMultiplierQuantDefinition,
};
use core::ops::Range;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};

impl<FIQ: FeagiIndexQuantization, SM: SMV2VMultiplierDefinition> SynapseS3Dynamics<FIQ, SM>
    for S3SynapseDynamics<FIQ, SMV2VMultiplierQuantDefinition>
{
    /// Most rows have a single neuron, which gets its input without going through the loops for rows. A function of its own, as
    /// the values it needs for each neuron then fit the registers of the chip
    #[inline(never)]
    fn process_model_synapses_in_rows<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: PotentialLoops>(
        source_potentials: &[CorticalAreaNeuronPotential<SourceQuant>],
        firing: NeuronMask,
        rows: &[S3Row<FIQ>],
        inputs: &mut AreaInputs<'_, DestinationQuant>,
        axon_bundle_properties: &SMV2VMultiplierDataAxonBundleProperties<SM>,
    ) {
        let multiplier = multiplier(axon_bundle_properties);
        let AreaInputs { sums, got_input } = inputs;
        for neuron in firing.neurons() {
            let passed_on = passed_on(&source_potentials[neuron], multiplier);
            if passed_on == CorticalAreaNeuronPotential::QUANT_ZERO {
                continue;
            }
            let row = &rows[neuron];
            let first = row.first_destination.quant_to_usize();
            if row.count == CorticalAreaNeuronCount::QUANT_ONE {
                sums[first] += passed_on;
                mark_neuron(got_input, first);
            } else {
                add_to_row(sums, got_input, first..first + row.count.quant_to_usize(), passed_on);
            }
        }
    }

    fn process_model_synapses_listed<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: PotentialLoops>(
        source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
        destinations: &[CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>],
        inputs: &mut AreaInputs<'_, DestinationQuant>,
        axon_bundle_properties: &SMV2VMultiplierDataAxonBundleProperties<SM>,
    ) {
        let passed_on = passed_on(source_potential, multiplier(axon_bundle_properties));
        if passed_on == CorticalAreaNeuronPotential::QUANT_ZERO {
            return;
        }
        for destination in destinations {
            let destination = destination.quant_to_usize();
            inputs.sums[destination] += passed_on;
            mark_neuron(inputs.got_input, destination);
        }
    }

    fn process_model_synapses_one_to_one<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: PotentialLoops>(
        source_potentials: &[CorticalAreaNeuronPotential<SourceQuant>],
        firing: NeuronMask,
        destination_sums: &mut [CorticalAreaNeuronPotential<DestinationQuant>],
        axon_bundle_properties: &SMV2VMultiplierDataAxonBundleProperties<SM>,
    ) -> NeuronMask {
        let multiplier = multiplier(axon_bundle_properties);
        let mut got_input = NeuronMask::NONE;
        for neuron in firing.neurons() {
            let passed_on = passed_on(&source_potentials[neuron], multiplier);
            destination_sums[neuron] += passed_on;
            if passed_on != CorticalAreaNeuronPotential::QUANT_ZERO {
                got_input.insert(neuron);
            }
        }
        got_input
    }
}

#[inline(never)]
fn add_to_row<DestinationQuant: PotentialLoops>(
    sums: &mut [CorticalAreaNeuronPotential<DestinationQuant>],
    got_input: &mut [NeuronMask],
    destinations: Range<usize>,
    passed_on: CorticalAreaNeuronPotential<DestinationQuant>,
) {
    PotentialLoops::add_to_all(&mut sums[destinations.clone()], passed_on);
    mark_neurons(got_input, destinations);
}

fn multiplier<SM: SMV2VMultiplierDefinition, DestinationQuant: QuantizedDecimalUnwrappedTrait>(
    axon_bundle_properties: &SMV2VMultiplierDataAxonBundleProperties<SM>,
) -> CorticalAreaNeuronPotential<DestinationQuant> {
    CorticalAreaNeuronPotential::from_quantization(axon_bundle_properties.multiplier.dewrap())
}

/// What each synapse of a fired neuron passes on, which is the same for all of them
fn passed_on<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: QuantizedDecimalUnwrappedTrait>(
    source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
    multiplier: CorticalAreaNeuronPotential<DestinationQuant>,
) -> CorticalAreaNeuronPotential<DestinationQuant> {
    CorticalAreaNeuronPotential::from_quantization(*source_potential) * multiplier
}
