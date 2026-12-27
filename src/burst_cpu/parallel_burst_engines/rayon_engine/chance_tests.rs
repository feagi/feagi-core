//! What neurons leave to chance starts from how far the burst index is from its start. These tests need the index
//! set directly, so they live here and not with the other tests of the engine

use super::plastic_synapses_tests::burst_index_before_end;
use super::CPURayonBurstEngine;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Engine = CPURayonBurstEngine<Fiq, Visualization>;

const NEURONS: usize = 2_000;

fn universal_properties<NM: NeuronModel<MembranePotentialQuant = f32>>() -> NeuronModelUniversalCorticalProperties<NM> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
        is_psp_uniform: true,
        is_psp_using_neuron_potential: false,
    }
}

fn layout(x: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

/// An engine with a power neuron reaching an area whose neurons fire with a chance of one half for any input, so
/// that nothing but chance decides what fires. After `idle_bursts` before there was an area
struct Circuit {
    engine: Engine,
    receiver: AllocVisualizationReceiver<Fiq>,
    first_byte: usize,
}

impl Circuit {
    fn new(idle_bursts: usize) -> Self {
        let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(2);
        let mut engine = block_on_thread(<Engine as BurstEngine<Fiq, Visualization>>::init_burst_engine(
            Default::default(),
            BurstEngineIndex(0),
            transmitter,
        ))
        .unwrap();
        for _ in 0..idle_bursts {
            block_on_thread(engine.run_burst(false));
        }
        let power = NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: universal_properties(),
            neuron_layout: layout(1),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        })));
        let (power, _) = Self::add_area(&mut engine, power);

        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let excitable = NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: universal_properties(),
            neuron_layout: layout(NEURONS),
            cortical_properties: NMFeagiLegacyDataCorticalProperties {
                refractory_period: Period::QUANT_ZERO,
                firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
                leak_coefficient: zero,
                leak_variability: zero,
                postsynaptic_current: zero,
                postsynaptic_current_max: zero,
                degeneration: zero,
                firing_threshold_limit: zero,
                excitability: CorticalAreaNeuronPotential::new(0.5),
                consecutive_fire_count_max: 0,
                snooze_period: Period::QUANT_ZERO,
                is_accumulating_charge: false,
                constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
                homeostat: None,
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
        })));
        let (area, first_byte) = Self::add_area(&mut engine, excitable);
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(1), layout(NEURONS), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: power,
            destination_index: area,
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
            delay: SynapticDelay::SHORTEST,
        };
        assert!(block_on_thread(engine.run_connectome_edit(add.into())).is_ok());
        Self { engine, receiver, first_byte }
    }

    fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>) -> (EngineCorticalIndex<u16>, usize) {
        let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
        match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
                (added.new_cortical_index, added.visualization_start_index.quant_to_usize())
            }
            _ => panic!("wrong resultant"),
        }
    }

    /// Sets the burst index that many bursts before the last one there is
    fn before_the_end(mut self, bursts: u32) -> Self {
        self.engine.rayon_data.burst_index = burst_index_before_end(bursts);
        self
    }

    /// Which neurons of the area fire in each of the next bursts
    fn fires(&mut self, bursts: usize) -> Vec<Vec<bool>> {
        (0..bursts)
            .map(|_| {
                block_on_thread(self.engine.run_burst(true));
                let data = self.receiver.try_recv().unwrap();
                let bytes = data.bit_data.store();
                (0..NEURONS).map(|neuron| bytes[self.first_byte + neuron / 8] >> (neuron % 8) & 1 == 1).collect()
            })
            .collect()
    }
}

fn alike(left: &[Vec<bool>], right: &[Vec<bool>]) -> f64 {
    let pairs = || left.iter().flatten().zip(right.iter().flatten());
    pairs().filter(|(left, right)| left == right).count() as f64 / pairs().count() as f64
}

/// After the last burst index, chance is that of the first bursts again
#[test]
fn chance_goes_round_with_the_burst_index() {
    // The last two indexes, then the first ones. The first burst after a count has no input, so compares those
    // from the second on
    let round = Circuit::new(0).before_the_end(1).fires(5);
    let fresh = Circuit::new(0).fires(3);
    assert!(round[3..] == fresh[1..], "bursts after the turn fire other than the first ones");
    // Before the turn it is not, so the comparison above is not empty
    assert!((alike(&round[1..3], &fresh[1..]) - 0.5).abs() < 0.02);
}

/// A new genome starts over with its first area, whatever ran before
#[test]
fn chance_starts_over_with_a_genome_load() {
    let mut circuit = Circuit::new(7);
    assert_eq!(circuit.engine.rayon_data.measurements.metrics.bursts, 0);
    let after_idle = circuit.fires(4);
    assert!(after_idle == Circuit::new(0).fires(4), "7 bursts before the first area changed what fires");
    assert_eq!(circuit.engine.rayon_data.measurements.metrics.bursts, 4);
}
