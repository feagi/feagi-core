//! Replays circuits recorded with the old engine (`RustNPU`). Old driver fires are compared with the signal here, other areas' fires with
//! fires; files are `modulators-*.json`.

use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd, ConnectomeReshapeStepCorticalAreaAdd,
    ConnectomeReshapeStepModulationReplace,
    ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::connectome_basis::modulation::{
    ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming,
};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisStartData;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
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
    /// Fires in a row before it has to pause (0: no limit), and the bursts it pauses on top of its refractory period
    #[serde(default)]
    pub fire_limit: u32,
    #[serde(default)]
    pub snooze: u16,
    /// What a fire passes on, before the strength of a mapping
    #[serde(default = "one")]
    pub output: f32,
    #[serde(default)]
    pub leak: f32,
    #[serde(default)]
    pub constant_leak: f32,
    #[serde(default)]
    pub homeostat: Option<HomeostatSpec>,
}

fn one() -> f32 {
    1.0
}

/// A leak that regulates itself
#[derive(Clone, Serialize, Deserialize)]
pub struct HomeostatSpec {
    pub counter: bool,
    pub current: bool,
    pub per_neuron: bool,
    pub unregulated: bool,
    pub target_rate: f32,
    pub tau: f32,
    pub gain: f32,
    pub min: f32,
    pub max: f32,
    pub every_n: u32,
    pub arm_bursts: u32,
    pub min_target: f32,
    pub levels: u32,
    pub timeout: u32,
}

impl HomeostatSpec {
    fn settings(&self) -> LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit> {
        LeakHomeostatSettings {
            rule: if self.counter { LeakRule::Counter } else { LeakRule::Proportional },
            target: if self.current { LeakTarget::Current } else { LeakTarget::Coefficient },
            set_point: if self.per_neuron { LeakSetPoint::PerNeuron } else { LeakSetPoint::Area },
            silent_neurons: if self.unregulated { SilentNeurons::Unregulated } else { SilentNeurons::OneSided },
            target_firing_per_burst: self.target_rate,
            rate_ema_tau_bursts: self.tau,
            gain: self.gain,
            min: self.min,
            max: self.max,
            update_every_n_bursts: self.every_n as f32,
            arm_bursts: self.arm_bursts as f32,
            arm_tau_bursts: None,
            min_target_firing_per_burst: self.min_target,
            leak_levels: self.levels as f32,
            counter_timeout_bursts: self.timeout as f32,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MappingSpec {
    pub source: usize,
    pub destination: usize,
    /// For one that learns, the weight it starts with
    pub strength: f32,
    /// It learns, and waits for reward
    #[serde(default)]
    pub learning: Option<LearningSpec>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LearningSpec {
    pub window: u16,
    pub constant: i64,
    pub ltp_multiplier: i8,
    pub ltd_multiplier: i8,
    pub decay_bursts: u32,
    pub learning_rate: f32,
    pub max_weight: Option<f32>,
    pub ignores_one_sided_firing: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ModulatorSpec {
    /// See `kind_of`
    pub kind: String,
    pub magnitude_percent: f32,
    /// Duration and rest of the driver, or none
    pub timing: Option<(u16, u16)>,
    /// The bursts (relative) in which the driver gets a strong input
    pub driver_input_bursts: Vec<usize>,
    /// The mappings that list it
    pub mappings: Vec<usize>,
    #[serde(default)]
    pub areas: Vec<usize>,
    /// The charge of its driver at which it has its full strength, if it follows that
    #[serde(default)]
    pub full_scale: Option<f32>,
    /// The charge of each of the inputs. Without them it is a strong one
    #[serde(default)]
    pub driver_potentials: Vec<f32>,
}

fn kind_of(name: &str) -> ModulatorKind {
    match name {
        "gate" => ModulatorKind::Gate,
        "gain" => ModulatorKind::TransmissionGain,
        "threshold" => ModulatorKind::FiringThreshold,
        "excitability" => ModulatorKind::FiringProbability,
        "leak" => ModulatorKind::Leak,
        "constant_leak" => ModulatorKind::ConstantLeak,
        "reward" => ModulatorKind::Reward,
        "learning_rate" => ModulatorKind::LearningRate,
        _ => panic!("unknown kind {name}"),
    }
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
    /// For a circuit whose mapping learns, instead of the fires: the bits of the weight and trace of every synapse, every 25 bursts
    #[serde(default)]
    pub old_weights: Vec<Vec<(u32, u32)>>,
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
        let spec = AreaSpec {
            neurons,
            threshold,
            accumulate,
            refractory: 0,
            fire_limit: 0,
            snooze: 0,
            output: 1.0,
            leak: 0.0,
            constant_leak: 0.0,
            homeostat: None,
        };
        self.area(&spec, refractory, countdowns)
    }

    fn area(&mut self, spec: &AreaSpec, refractory: f32, countdowns: Vec<f32>) -> Area {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let properties = NMFeagiLegacyDataCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
            refractory_period: Period::new(refractory),
            firing_threshold: CorticalAreaNeuronPotential::new(spec.threshold),
            leak_coefficient: CorticalAreaNeuronPotential::new(spec.leak),
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: spec.fire_limit,
            snooze_period: Period::new(spec.snooze as f32),
            is_accumulating_charge: spec.accumulate,
            constant_leak: CorticalAreaNeuronPotential::new(spec.constant_leak),
            homeostat: spec.homeostat.as_ref().map(HomeostatSpec::settings),
        };
        let storage = NeurogenesisByStorage::<Fiq, NMFeagiLegacyQuantStandard32Bit>::new(
            layout(spec.neurons),
            universal(spec.output),
            properties,
            Default::default(),
            NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            countdowns
                .into_iter()
                .map(|c| NMFeagiLegacyDataNeuronInternal::new(Period::new(c)))
                .collect(),
            NeurogenesisStartData {
                cortical_internal: Default::default(),
                neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ONE },
            },
        );
        self.add_area(
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))),
            spec.neurons,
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
        self.map_data(source, destination, SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into())
    }

    fn map_learning(
        &mut self,
        source: Area,
        destination: Area,
        mapper: ConnectivityRuleMapperEnum<Fiq>,
        start_weight: f32,
        learning: &LearningSpec,
    ) -> ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd<Fiq> {
        let properties = SMV2VPlasticDataAxonBundleProperties {
            start_weight,
            is_inhibitory: false,
            mode: PlasticityMode::RewardGated,
            rule: PlasticityRuleSettings {
                window: PlasticityWindow::new(learning.window).unwrap(),
                constant: learning.constant,
                ltp_multiplier: learning.ltp_multiplier,
                ltd_multiplier: learning.ltd_multiplier,
                learning_rate: learning.learning_rate,
                trace_decay_bursts: learning.decay_bursts,
                max_weight: learning.max_weight,
                one_sided_firing: if learning.ignores_one_sided_firing {
                    OneSidedFiring::IsIgnored
                } else {
                    OneSidedFiring::Weakens
                },
                is_associative: false,
            },
        };
        let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap();
        let generator = VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VPlasticFloat32Definition>::new(mapper, parameters);
        self.map_data(source, destination, SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into())
    }

    fn map_data(
        &mut self,
        source: Area,
        destination: Area,
        synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<Fiq>>,
    ) -> ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd<Fiq> {
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: source,
            destination_index: destination,
            synaptogenesis,
            delay: SynapticDelay::SHORTEST,
        };
        match self.edit(add.into()) {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => added,
            _ => panic!("wrong resultant"),
        }
    }
}

/// What came out of one burst
struct Burst {
    /// The drivers after the circuit
    fired: Vec<bool>,
    in_effect: Vec<bool>,
    /// The bits of the weight and trace of every synapse that learns
    weights: Vec<(u32, u32)>,
}

fn run_new(spec: &Spec) -> Vec<Burst> {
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
        .map(|a| new.area(a, a.refractory as f32, vec![0.0; a.neurons]))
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
            let (source, destination) = (circuit[m.source], circuit[m.destination]);
            match &m.learning {
                Some(learning) => new.map_learning(source, destination, mapper, m.strength, learning),
                None => new.map(source, destination, mapper, m.strength),
            }
            .mapping_axon_index
        })
        .collect();

    // What plays: (burst, target as an index into the circuit then the drivers, neuron, potential)
    let mut events: Vec<(usize, usize, usize, f32)> = Vec::new();
    for input in &spec.inputs {
        events.push((input.burst, input.area, input.neuron, input.potential));
    }
    for (index, modulator) in spec.modulators.iter().enumerate() {
        for (input, burst) in modulator.driver_input_bursts.iter().enumerate() {
            let potential = modulator.driver_potentials.get(input).copied().unwrap_or(DRIVER_POTENTIAL);
            events.push((*burst, spec.areas.len() + index, 0, potential));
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
                kind_of(&m.kind),
                m.magnitude_percent,
                m.full_scale
                    .map_or(ModulatorStrength::Fixed, |full_scale| ModulatorStrength::Graded { full_scale }),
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
    let mut areas = Vec::new();
    for (area, target) in circuit.iter().enumerate() {
        let listed = spec.modulators.iter().enumerate().filter(|(_, m)| m.areas.contains(&area));
        let listed: Vec<_> = listed.map(|(index, _)| ModulatorIndex::new(index as u16)).collect();
        if !listed.is_empty() {
            lists.push(listed);
            areas.push((*target, ModulatorListIndex::new(lists.len() as u16)));
        }
    }
    let plan = ConnectomeReshapeStepModulationReplace {
        modulators: placements,
        lists,
        areas,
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
        let synapses = connectome.synapse_model_data.voxel_plastic_float_32.store().iter();
        let weights = synapses.map(|synapse| (synapse.internal.weight.to_bits(), synapse.internal.trace.to_bits())).collect();
        out.push(Burst { fired: row, in_effect, weights });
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

fn load(file: &str) -> Spec {
    let path = format!("{}/src/burst_cpu/tests/data/{file}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn replay(file: &str) {
    compare(file, &load(file));
}

fn compare(file: &str, spec: &Spec) {
    let new = run_new(spec);
    assert_eq!(new.len(), spec.old_fires.len());
    let mut fires = 0;
    for (burst, (Burst { fired, in_effect, .. }, old)) in new.iter().zip(&spec.old_fires).enumerate() {
        let old = flat(spec, old);
        fires += old.iter().filter(|fired| **fired).count();
        let circuit = old.len() - spec.modulators.len();
        assert_eq!(fired[..circuit], old[..circuit], "{file}, burst {burst}: the circuit");
        // A modulator with a magnitude of 0 never says anything
        let says: Vec<bool> = spec.modulators.iter().zip(&old[circuit..]).map(|(m, fired)| *fired && m.magnitude_percent != 0.0).collect();
        assert_eq!(in_effect, &says, "{file}, burst {burst}: the modulators");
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

#[test]
fn a_threshold_and_a_chance_to_fire_act_as_in_the_old_engine() {
    replay("modulators-firing.json");
}

#[test]
fn both_leaks_act_as_in_the_old_engine() {
    // A leak modulator acts one burst later than in the old engine, which is intended. So both drivers here fire one
    // burst earlier than recorded, and the fires of all other areas must be those of the old engine
    let mut spec = load("modulators-leak.json");
    for modulator in &mut spec.modulators {
        assert!(matches!(kind_of(&modulator.kind), ModulatorKind::Leak | ModulatorKind::ConstantLeak));
        modulator.driver_input_bursts.iter_mut().for_each(|burst| *burst -= 1);
    }
    let areas = spec.areas.len();
    for burst in 0..spec.old_fires.len() {
        let next = spec.old_fires.get(burst + 1).cloned().unwrap_or_default();
        spec.old_fires[burst].retain(|(area, _)| *area < areas);
        spec.old_fires[burst].extend(next.into_iter().filter(|(area, _)| *area >= areas));
    }
    compare("modulators-leak.json", &spec);
}

/// Every weight and trace, to the last bit
#[test]
fn a_mapping_learns_from_rewards_as_in_the_old_engine() {
    let spec = load("modulators-reward.json");
    let new = run_new(&spec);
    let every = spec.bursts / spec.old_weights.len();
    let mut changes = 0;
    for (number, old) in spec.old_weights.iter().enumerate() {
        assert_eq!(&new[every * (number + 1) - 1].weights, old, "after burst {}", every * (number + 1) - 1);
        changes += usize::from(number > 0 && old != &spec.old_weights[number - 1]);
    }
    assert!(changes > 3, "the recording learns something: {changes} changes");
}
