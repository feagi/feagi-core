//! What happens in a burst, in the order of `burst-cpu`: neurons fire, spike trains move on, synapses pass on, and neurons
//! get what their inputs add up to

use super::connectome::{place, S3Connectome, S3NeuronModel, S3NeuronModelCollection, S3SynapsesShape};
use super::neuron_block::{NeuronMask, NEURONS_PER_BLOCK};
use super::neuron_model_dynamics::{BlockRandom, BlockSpikeTrains, NeuronBlock, NeuronS3Dynamics};
use super::potential_loops::PotentialLoops;
use super::seeded_random::SeededRandom;
use super::spike_train::add_burst;
use super::synapse_dynamics::{AreaInputs, S3SynapseDynamics, SynapseS3Dynamics};
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantDefinition;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::{BurstDelta, BurstIndex};

type SynapseModel = SMV2VMultiplierFloat32Definition;
type SynapseRules<FIQ> = S3SynapseDynamics<FIQ, SMV2VMultiplierQuantDefinition>;

impl<FIQ: FeagiIndexQuantization> S3Connectome<FIQ> {
    /// Runs a burst. `run_random` is what everything that neurons leave to chance starts from
    pub fn run_burst(&mut self, run_random: &SeededRandom) {
        // Chance goes round with the burst index, as in `burst-cpu`
        let burst = BurstDelta::from_burst_indexes(&self.burst_index, &BurstIndex::HALF_WAY);
        let burst_random = run_random.with(*burst.get_u32());

        // One neuron model after another, so nothing asks for the model of an area. The order of areas decides nothing here
        self.burst_phase_neuron_dynamics::<NMExclusivePowerQuantFloat32>(burst_random);
        self.burst_phase_neuron_dynamics::<NMFeagiLegacyQuantStandard32Bit>(burst_random);
        self.burst_phase_spike_trains();
        self.burst_phase_synapse_dynamics();
        self.burst_phase_synapse_consolidation::<NMExclusivePowerQuantFloat32>();
        self.burst_phase_synapse_consolidation::<NMFeagiLegacyQuantStandard32Bit>();

        if self.burst_index.increment_with_rollover() {
            self.burst_index_started_over = true;
        }
    }

    fn burst_phase_neuron_dynamics<NM: S3NeuronModel<FIQ>>(&mut self, burst_random: SeededRandom) {
        let Self { neurons, models, .. } = self;
        let S3NeuronModelCollection { areas, internal, variance } = NM::collection_mut(models);
        for element in areas.iter() {
            let area = &neurons.table_cortical[element.cortical_index];
            let potentials = &mut neurons.potentials[area.potentials()];
            let mut internal = place(element.first_internal, area.neurons()).map(|place| &mut internal[place]);
            let variance = place(element.first_variance, area.neurons()).map(|place| &variance[place]);
            let shares = place(area.first_share, area.neurons()).map(|place| &neurons.shares[place]);
            let spike_trains = &neurons.spike_trains[area.spike_train_words()];
            let words_per_neuron = area.spike_train_words_per_neuron.quant_to_usize();
            let first_engine_neuron = area.first_engine_neuron.quant_to_usize();

            for (block, block_neurons) in area.blocks_with_neurons() {
                let got_input = core::mem::take(&mut neurons.got_input[block]);
                let busy = &mut neurons.busy[block];
                if (got_input | *busy).is_empty() {
                    neurons.fired[block] = NeuronMask::NONE;
                    continue;
                }
                let words = block_neurons.start * words_per_neuron..block_neurons.end * words_per_neuron;
                let mut data = NeuronBlock::<NM> {
                    potentials: &mut potentials[block_neurons.clone()],
                    internal: internal.as_deref_mut().map(|internal| &mut internal[block_neurons.clone()]),
                    variance: variance.map(|variance| &variance[block_neurons.clone()]),
                    inverse_outgoing_connection_counts: shares.map(|shares| &shares[block_neurons.clone()]),
                    busy,
                    spike_trains: BlockSpikeTrains::new(&spike_trains[words], words_per_neuron),
                    random: BlockRandom::new(burst_random, first_engine_neuron + block_neurons.start),
                };
                neurons.fired[block] = NM::Dynamics::process_block_dynamics_for_psp(
                    &mut data,
                    got_input,
                    &element.properties.cortical_properties,
                    &element.area_values,
                    &element.properties.universal_properties,
                );
            }
        }
    }

    /// Adds this burst to the spike trains that are kept
    fn burst_phase_spike_trains(&mut self) {
        let neurons = &mut self.neurons;
        for area in neurons.table_cortical.iter() {
            let words_per_neuron = area.spike_train_words_per_neuron.quant_to_usize();
            if words_per_neuron == 0 {
                continue;
            }
            let fired = &neurons.fired[area.blocks()];
            let trains = &mut neurons.spike_trains[area.spike_train_words()];
            if words_per_neuron == 1 {
                for (trains, fired) in trains.chunks_mut(NEURONS_PER_BLOCK).zip(fired) {
                    add_burst(trains, *fired);
                }
                continue;
            }
            for (neuron, train) in trains.chunks_exact_mut(words_per_neuron).enumerate() {
                let mut newest = u32::from(fired[neuron / NEURONS_PER_BLOCK].contains(neuron % NEURONS_PER_BLOCK));
                for word in train {
                    let oldest = *word >> (u32::BITS - 1);
                    *word = *word << 1 | newest;
                    newest = oldest;
                }
            }
        }
    }

    /// Axon bundles run in the order they were added, as that decides the last digit of what inputs add up to
    fn burst_phase_synapse_dynamics(&mut self) {
        let Self { neurons, axon_bundles, .. } = self;
        for bundle in axon_bundles.table_axon_bundle.iter() {
            let source = &neurons.table_cortical[bundle.source];
            let destination = &neurons.table_cortical[bundle.destination];
            let source_potentials = &neurons.potentials[source.potentials()];
            let fired = &neurons.fired[source.blocks()];
            let mut inputs = AreaInputs {
                sums: &mut neurons.sums[destination.potentials()],
                got_input: &mut neurons.got_input[destination.blocks()],
            };
            for part in &axon_bundles.parts[bundle.parts()] {
                match part {
                    S3SynapsesShape::OneToOne => {
                        let blocks = source_potentials.chunks(NEURONS_PER_BLOCK).zip(inputs.sums.chunks_mut(NEURONS_PER_BLOCK));
                        for ((potentials, sums), (fired, got_input)) in blocks.zip(fired.iter().zip(inputs.got_input.iter_mut())) {
                            *got_input |= <SynapseRules<FIQ> as SynapseS3Dynamics<FIQ, SynapseModel>>::process_model_synapses_one_to_one(
                                potentials,
                                *fired,
                                sums,
                                &bundle.properties,
                            );
                        }
                    }
                    S3SynapsesShape::Rows(first) => {
                        let first = first.quant_to_usize();
                        let rows = &axon_bundles.rows.store()[first..first + source.neurons()];
                        let blocks = source_potentials.chunks(NEURONS_PER_BLOCK).zip(rows.chunks(NEURONS_PER_BLOCK));
                        for ((potentials, rows), fired) in blocks.zip(fired) {
                            if !fired.is_empty() {
                                <SynapseRules<FIQ> as SynapseS3Dynamics<FIQ, SynapseModel>>::process_model_synapses_in_rows(
                                    potentials,
                                    *fired,
                                    rows,
                                    &mut inputs,
                                    &bundle.properties,
                                );
                            }
                        }
                    }
                    S3SynapsesShape::Lists(first) => {
                        let first = first.quant_to_usize();
                        let starts = &axon_bundles.list_starts.store()[first..=first + source.neurons()];
                        for neuron in fired_neurons(fired) {
                            let list = starts[neuron].quant_to_usize()..starts[neuron + 1].quant_to_usize();
                            <SynapseRules<FIQ> as SynapseS3Dynamics<FIQ, SynapseModel>>::process_model_synapses_listed(
                                &source_potentials[neuron],
                                &axon_bundles.list_destinations.store()[list],
                                &mut inputs,
                                &bundle.properties,
                            );
                        }
                    }
                }
            }
        }
    }

    /// Neurons that fired lose their charge, then all take in what their inputs added up to
    fn burst_phase_synapse_consolidation<NM: S3NeuronModel<FIQ>>(&mut self) {
        let Self { neurons, models, .. } = self;
        for element in NM::collection_mut(models).areas.iter() {
            let area = &neurons.table_cortical[element.cortical_index];
            let potentials = &mut neurons.potentials[area.potentials()];
            let sums = &mut neurons.sums[area.potentials()];
            for (block, block_neurons) in area.blocks_with_neurons() {
                let (fired, got_input) = (neurons.fired[block], neurons.got_input[block]);
                let potentials = &mut potentials[block_neurons.clone()];
                if !fired.is_empty() {
                    PotentialLoops::clear(potentials, fired);
                }
                if !got_input.is_empty() {
                    let properties = &element.properties.cortical_properties;
                    NM::Dynamics::process_model_block_inputs(potentials, &mut sums[block_neurons], got_input, properties);
                }
            }
        }
    }
}

/// The neurons of an area that fired, from the first to the last
pub(super) fn fired_neurons(blocks: &[NeuronMask]) -> impl Iterator<Item = usize> + use<'_> {
    let of_block = |(block, fired): (usize, &NeuronMask)| fired.neurons().map(move |neuron| block * NEURONS_PER_BLOCK + neuron);
    blocks.iter().enumerate().flat_map(of_block)
}
