//! Circuits recorded with the old engine (`RustNPU`, in the comparison program), replayed on the new one. Each file holds the circuit,
//! what plays into it, and the fires of the old engine
//!
//! The old engine made a driver fire for as long as the effect lasted. Here it fires as its input makes it, and the modulator counts. So the
//! fires of the old driver are compared with the signal, burst by burst, and those of all other areas with the fires here
//!
//! 1. `modulators-gate.json`: a gate whose driver follows its input
//! 2. `modulators-gain-with-gate.json`: a gain and a gate, on mappings of the same circuit
//! 3. `modulators-duration-5.json`: a gate whose driver fires for a duration of 5 bursts

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepModulationReplace,
    ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::modulation::{
    ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming,
};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const PREROLL: usize = 2;
const DRIVER_POTENTIAL: f32 = 10.0;

type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Engine = CPURayonBurstEngine<Fiq, Visualization>;
type Area = EngineCorticalIndex<u16>;

#[derive(Clone, Serialize, Deserialize)]
pub struct AreaSpec {
    pub neurons: usize,
    pub threshold: f32,
    pub accumulate: bool,
    pub refractory: u16,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MappingSpec {
    pub source: usize,
    pub destination: usize,
    pub strength: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ModulatorSpec {
    /// "gate" or "gain"
    pub kind: String,
    pub magnitude_percent: f32,
    /// Duration and rest of the driver, or none
    pub timing: Option<(u16, u16)>,
    /// The bursts (relative) in which the driver gets a strong input
    pub driver_input_bursts: Vec<usize>,
    /// The mappings that list it
    pub mappings: Vec<usize>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct InputSpec {
    pub burst: usize,
    pub area: usize,
    pub neuron: usize,
    pub potential: f32,
}

/// A circuit, what plays into it, and (when saved) what the old engine fired: per burst the fired neurons as
/// (area, neuron), the drivers being areas numbered after those of the circuit
#[derive(Clone, Serialize, Deserialize)]
pub struct Spec {
    pub name: String,
    pub bursts: usize,
    pub areas: Vec<AreaSpec>,
    pub mappings: Vec<MappingSpec>,
    pub modulators: Vec<ModulatorSpec>,
    pub inputs: Vec<InputSpec>,
    pub old_fires: Vec<Vec<(usize, usize)>>,
}

/// Neurons are numbered area after area, then one per modulator driver. Gives where each area starts, and the total
/// of the circuit's own
fn neuron_numbers(spec: &Spec) -> (Vec<usize>, usize) {
    let mut starts = Vec::new();
    let mut next = 0;
    for area in &spec.areas {
        starts.push(next);
        next += area.neurons;
    }
    (starts, next)
}

//region New engine

fn layout(x: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

fn universal(psp: f32) -> NeuronModelUniversalCorticalProperties<NMFeagiLegacyQuantStandard32Bit> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
        is_psp_uniform: true,
        is_psp_using_neuron_potential: false,
    }
}

struct New {
    engine: Engine,
    receiver: AllocVisualizationReceiver<Fiq>,
    neurons: Vec<usize>,
    /// First byte of the visualization of each area
    bytes: Vec<usize>,
}

impl New {
    fn edit(&mut self, edit: ConnectomeEditEnum<Fiq>) -> ConnectomeEditResultantEnum<Fiq> {
        block_on_thread(self.engine.run_connectome_edit(edit)).unwrap_or_else(|e| panic!("edit refused: {e:?}"))
    }

    fn add_area(&mut self, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>, neurons: usize) -> Area {
        let add = ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: neurogenesis,
        };
        match self.edit(add.into()) {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
                self.neurons.push(neurons);
                self.bytes.push(added.visualization_start_index.quant_to_usize());
                added.new_cortical_index
            }
            _ => panic!("wrong resultant"),
        }
    }

    fn legacy(&mut self, neurons: usize, threshold: f32, accumulate: bool, refractory: f32, countdowns: Vec<f32>) -> Area {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let properties = NMFeagiLegacyDataCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
            refractory_period: Period::new(refractory),
            firing_threshold: CorticalAreaNeuronPotential::new(threshold),
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: accumulate,
        };
        let storage = NeurogenesisByStorage::<Fiq, NMFeagiLegacyQuantStandard32Bit>::new(
            layout(neurons),
            universal(1.0),
            properties,
            Default::default(),
            NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            countdowns
                .into_iter()
                .map(|c| NMFeagiLegacyDataNeuronInternal {
                    refractory_countdown: Period::new(c),
                })
                .collect(),
        );
        self.add_area(
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))),
            neurons,
        )
    }

    fn map(
        &mut self,
        source: Area,
        destination: Area,
        mapper: ConnectivityRuleMapperEnum<Fiq>,
        strength: f32,
    ) -> ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd<Fiq> {
        let generator = VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VMultiplierFloat32Definition>::new(
            mapper,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
                    multiplier: V2VMultiplier::new(strength),
                },
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            },
        );
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: source,
            destination_index: destination,
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(),
            delay: SynapticDelay::SHORTEST,
        };
        match self.edit(add.into()) {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => added,
            _ => panic!("wrong resultant"),
        }
    }
}

/// Per burst, what fired, with the drivers after the circuit, and which modulators were in effect
fn run_new(spec: &Spec) -> Vec<(Vec<bool>, Vec<bool>)> {
    let (transmitter, receiver): (_, AllocVisualizationReceiver<Fiq>) = FeagiChannelAllocBuilder::create_channels(2);
    let engine = block_on_thread(<Engine as BurstEngine<Fiq, Visualization>>::init_burst_engine(
        CPURayonBurstEngineInitParameters { run_seed: 1, ..Default::default() },
        BurstEngineIndex(0),
        transmitter,
    ))
    .unwrap();
    let mut new = New {
        engine,
        receiver,
        neurons: Vec::new(),
        bytes: Vec::new(),
    };

    // The areas of the circuit first, then the drivers, then what plays into them
    let circuit: Vec<Area> = spec
        .areas
        .iter()
        .map(|a| new.legacy(a.neurons, a.threshold, a.accumulate, a.refractory as f32, vec![0.0; a.neurons]))
        .collect();
    let drivers: Vec<Area> = spec.modulators.iter().map(|_| new.legacy(1, 1.0, false, 0.0, vec![0.0])).collect();
    let bundles: Vec<_> = spec
        .mappings
        .iter()
        .map(|m| {
            let mapper =
                ConnectivityRuleMapperAllToAll::init_generator(layout(spec.areas[m.source].neurons), layout(spec.areas[m.destination].neurons), ())
                    .unwrap()
                    .into_enum();
            new.map(circuit[m.source], circuit[m.destination], mapper, m.strength).mapping_axon_index
        })
        .collect();

    // What plays: (burst, target as an index into the circuit then the drivers, neuron, potential)
    let mut events: Vec<(usize, usize, usize, f32)> = Vec::new();
    for input in &spec.inputs {
        events.push((input.burst, input.area, input.neuron, input.potential));
    }
    for (index, modulator) in spec.modulators.iter().enumerate() {
        for burst in &modulator.driver_input_bursts {
            events.push((*burst, spec.areas.len() + index, 0, DRIVER_POTENTIAL));
        }
    }
    if !events.is_empty() {
        let power_generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(1),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        let power = new.add_area(
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(
                power_generator,
            ))),
            1,
        );
        // A player neuron fires in the burst before its input is due, as its refractory countdown ends then
        let countdowns: Vec<f32> = events.iter().map(|e| (e.0 + PREROLL - 1) as f32).collect();
        let player = new.legacy(events.len(), 1.0, false, 1_000_000.0, countdowns);
        let every_burst = ConnectivityRuleMapperAllToAll::init_generator(layout(1), layout(events.len()), ())
            .unwrap()
            .into_enum();
        new.map(power, player, every_burst, 1.0);
        let mut groups: BTreeMap<(usize, u32), Vec<(CorticalAreaNeuronLocalIndex<u32>, CorticalAreaNeuronLocalIndex<u32>)>> = BTreeMap::new();
        for (index, (_, target, neuron, potential)) in events.iter().enumerate() {
            groups.entry((*target, potential.to_bits())).or_default().push((
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(index),
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(*neuron),
            ));
        }
        for ((target, potential), pairs) in groups {
            let target_area = if target < circuit.len() {
                circuit[target]
            } else {
                drivers[target - circuit.len()]
            };
            let target_neurons = new.neurons[target_area.quant_to_usize()];
            let mapper = ConnectivityRuleMapperKnownList::init_generator(
                layout(events.len()),
                layout(target_neurons),
                ConnectivityRuleKnownListParameters(pairs),
            )
            .unwrap()
            .into_enum();
            new.map(player, target_area, mapper, f32::from_bits(potential));
        }
    }

    let placements: Vec<ModulatorPlacement<Fiq>> = spec
        .modulators
        .iter()
        .enumerate()
        .map(|(index, m)| ModulatorPlacement {
            settings: ModulatorSettings::new(
                if m.kind == "gate" {
                    ModulatorKind::Gate
                } else {
                    ModulatorKind::TransmissionGain
                },
                m.magnitude_percent,
                ModulatorStrength::Fixed,
                match m.timing {
                    // A driver with a duration rested for at least one burst
                    Some((duration_bursts, rest)) => ModulatorTiming {
                        duration_bursts,
                        pause_bursts: rest.max(1),
                    },
                    None => ModulatorTiming::EVERY_FIRE,
                },
            )
            .unwrap(),
            driver: Some(drivers[index]),
            previous: None,
        })
        .collect();
    let mut lists: Vec<Vec<ModulatorIndex<u16>>> = Vec::new();
    let mut mappings = Vec::new();
    for (mapping, bundle) in bundles.iter().enumerate() {
        let listed = spec.modulators.iter().enumerate().filter(|(_, m)| m.mappings.contains(&mapping));
        let listed: Vec<_> = listed.map(|(index, _)| ModulatorIndex::new(index as u16)).collect();
        if !listed.is_empty() {
            lists.push(listed);
            mappings.push((*bundle, ModulatorListIndex::new(lists.len() as u16)));
        }
    }
    let plan = ConnectomeReshapeStepModulationReplace {
        modulators: placements,
        lists,
        areas: vec![],
        mappings,
        learned_mappings: vec![],
    };
    new.edit(plan.into());

    let observed: Vec<Area> = circuit.iter().chain(drivers.iter()).copied().collect();
    let mut out = Vec::new();
    for burst in 0..spec.bursts + PREROLL {
        block_on_thread(new.engine.run_burst(true));
        let data = new.receiver.try_recv().unwrap();
        if burst < PREROLL {
            continue;
        }
        let mut row = Vec::new();
        for area in &observed {
            let start = new.bytes[area.quant_to_usize()];
            for neuron in 0..new.neurons[area.quant_to_usize()] {
                row.push((data.bit_data.store()[start + neuron / 8] >> (neuron % 8)) & 1 == 1);
            }
        }
        let (_, connectome) = new.engine.get_connectome_allocator_and_connectome_data();
        let in_effect = connectome.modulation.signals().iter().map(|signal| signal.signal != 0.0).collect();
        out.push((row, in_effect));
    }
    out
}

//endregion

fn flat(spec: &Spec, fires: &[(usize, usize)]) -> Vec<bool> {
    let (starts, circuit_neurons) = neuron_numbers(spec);
    let mut row = vec![false; circuit_neurons + spec.modulators.len()];
    for (area, neuron) in fires {
        let index = if *area < spec.areas.len() {
            starts[*area] + neuron
        } else {
            circuit_neurons + (area - spec.areas.len())
        };
        row[index] = true;
    }
    row
}

fn replay(file: &str) {
    let path = format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"));
    let spec: Spec = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let new = run_new(&spec);
    assert_eq!(new.len(), spec.old_fires.len());
    let mut fires = 0;
    for (burst, ((fired, in_effect), old)) in new.iter().zip(&spec.old_fires).enumerate() {
        let old = flat(&spec, old);
        fires += old.iter().filter(|fired| **fired).count();
        let circuit = old.len() - spec.modulators.len();
        assert_eq!(fired[..circuit], old[..circuit], "{file}, burst {burst}: the circuit");
        assert_eq!(in_effect, &old[circuit..], "{file}, burst {burst}: the modulators");
        let stimulated: Vec<bool> = spec.modulators.iter().map(|m| m.driver_input_bursts.contains(&burst)).collect();
        assert_eq!(fired[circuit..], stimulated, "{file}, burst {burst}: the drivers");
    }
    assert!(fires > 100, "the recording does something: {fires} fires");
}

#[test]
fn a_gate_fires_as_the_old_engine_did() {
    replay("modulators-gate.json");
}

#[test]
fn a_gain_with_a_gate_fires_as_the_old_engine_did() {
    replay("modulators-gain-with-gate.json");
}

#[test]
fn a_driver_with_a_duration_of_5_fires_as_the_old_engine_did() {
    replay("modulators-duration-5.json");
}
