//! The modulators on a whole engine: the golden traces of the previous engine through real bursts, duration and rest,
//! edits of the plan, refusals, and the same result whatever the number of threads

use super::*;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::burst_cpu::modulator_dynamics::MappingModulation;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::MemoryModulation;
use crate::connectome_basis::modulation::{ModulatorKind, ModulatorTiming};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::NeuronModelNeuronQuantIndex;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisStartData;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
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
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;

type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Engine = CPURayonBurstEngine<Fiq, Visualization>;
type Area = EngineCorticalIndex<u16>;
type Bundle = EngineAxonBundleIndex<u16>;
type Placement = ModulatorPlacement<Fiq>;
type Replace = ConnectomeReshapeStepModulationReplace<Fiq>;

/// The first burst a driver of the rig can fire in: the power neuron fires in burst 0, and the neuron that plays the
/// input fires in the one after it at the earliest
const FIRST_DRIVER_BURST: usize = 2;
/// A refractory period longer than any test
const NEVER_AGAIN: f32 = 1_000_000.0;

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

/// What a legacy area is made of. Neurons of one area differ only by a threshold that rises along x
#[derive(Clone, Copy)]
struct Legacy {
    neurons: usize,
    threshold: f32,
    increment_x: f32,
    psp: f32,
    refractory: f32,
    leak: f32,
    accumulating: bool,
}

impl Default for Legacy {
    fn default() -> Self {
        Self {
            neurons: 1,
            threshold: 1.0,
            increment_x: 0.0,
            psp: 1.0,
            refractory: 0.0,
            leak: 0.0,
            accumulating: false,
        }
    }
}

/// An engine and what is needed to look into it
struct Rig {
    engine: Engine,
    _receiver: AllocVisualizationReceiver<Fiq>,
    /// How many neurons each area has, by area index
    neurons: Vec<usize>,
    /// Fires every burst with a potential of 1, once there is a driver
    power: Option<Area>,
}

impl Rig {
    fn new(seed: u64) -> Self {
        let (transmitter, receiver): (_, AllocVisualizationReceiver<Fiq>) = FeagiChannelAllocBuilder::create_channels(2);
        let engine = block_on_thread(<Engine as BurstEngine<Fiq, Visualization>>::init_burst_engine(
            CPURayonBurstEngineInitParameters { run_seed: seed, ..Default::default() },
            BurstEngineIndex(0),
            transmitter,
        ))
        .unwrap();
        Self {
            engine,
            _receiver: receiver,
            neurons: Vec::new(),
            power: None,
        }
    }

    fn edit(
        &mut self,
        edit: crate::burst_basis::connectome_editing::ConnectomeEditEnum<Fiq>,
    ) -> Result<ConnectomeEditResultantEnum<Fiq>, ConnectomeEditError<Fiq>> {
        block_on_thread(self.engine.run_connectome_edit(edit))
    }

    fn add_area(
        &mut self,
        neurogenesis: NMEnum<crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag<Fiq>>,
        neurons: usize,
    ) -> Area {
        let add = ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: neurogenesis,
        };
        let area = match self.edit(add.into()).unwrap() {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
            _ => panic!("wrong resultant"),
        };
        // It may take the slot of an area that is gone
        if area.quant_to_usize() == self.neurons.len() {
            self.neurons.push(0);
        }
        self.neurons[area.quant_to_usize()] = neurons;
        area
    }

    /// A neuron that fires in every burst, sending `psp`
    fn add_power(&mut self, psp: f32) -> Area {
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(1),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        self.add_area(
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
            1,
        )
    }

    fn add_legacy(&mut self, spec: Legacy, countdowns: Option<Vec<f32>>) -> Area {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let properties = NMFeagiLegacyDataCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
            refractory_period: Period::new(spec.refractory),
            firing_threshold: CorticalAreaNeuronPotential::new(spec.threshold),
            leak_coefficient: CorticalAreaNeuronPotential::new(spec.leak),
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: spec.accumulating,
            constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
            homeostat: None,
        };
        let countdowns = countdowns.unwrap_or_else(|| vec![0.0; spec.neurons]);
        let storage = NeurogenesisByStorage::<Fiq, NMFeagiLegacyQuantStandard32Bit>::new(
            layout(spec.neurons),
            universal(spec.psp),
            properties,
            Default::default(),
            NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: CorticalAreaNeuronPotential::new(spec.increment_x),
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            countdowns
                .into_iter()
                .map(|countdown| NMFeagiLegacyDataNeuronInternal::new(Period::new(countdown)))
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

    /// Every neuron of `source` to every neuron of `destination`, each multiplying with `strength`
    fn connect(&mut self, source: Area, destination: Area, strength: f32) -> Bundle {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(
            layout(self.neurons[source.quant_to_usize()]),
            layout(self.neurons[destination.quant_to_usize()]),
            (),
        )
        .unwrap()
        .into_enum();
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
        match self.edit(add.into()).unwrap() {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => {
                added.mapping_axon_index
            }
            _ => panic!("wrong resultant"),
        }
    }

    /// An area of one neuron that fires in exactly these bursts (each at least [`FIRST_DRIVER_BURST`]) with a charge of
    /// `potential`. It is driven by a neuron that fires once in each of them
    fn add_driver_that_fires_in(&mut self, bursts: &[usize], potential: f32) -> Area {
        assert!(bursts.iter().all(|burst| *burst >= FIRST_DRIVER_BURST));
        let power = match self.power {
            Some(power) => power,
            None => {
                let power = self.add_power(1.0);
                self.power = Some(power);
                power
            }
        };
        // A neuron with a countdown of `c` fires in burst `c`, as the countdown ends in the burst after power reached it, and its output makes the driver fire in the next one
        let countdowns = bursts.iter().map(|burst| (*burst - 1) as f32).collect();
        let player = self.add_legacy(
            Legacy {
                neurons: bursts.len(),
                refractory: NEVER_AGAIN,
                ..Legacy::default()
            },
            Some(countdowns),
        );
        self.connect(power, player, 1.0);
        let driver = self.add_legacy(
            Legacy {
                threshold: 0.01,
                ..Legacy::default()
            },
            None,
        );
        self.connect(player, driver, potential);
        driver
    }

    /// A driver that fires in every burst from the second on, if nothing else decides, with a timing of its own or not
    fn add_driver_fed_by_power(&mut self) -> Area {
        let power = match self.power {
            Some(power) => power,
            None => {
                let power = self.add_power(1.0);
                self.power = Some(power);
                power
            }
        };
        let driver = self.add_legacy(Legacy::default(), None);
        self.connect(power, driver, 1.0);
        driver
    }

    fn run_burst(&mut self) {
        block_on_thread(self.engine.run_burst(false));
    }

    fn replace(&mut self, step: Replace) -> Result<(), ConnectomeReshapeError<Fiq>> {
        match self.edit(step.into()) {
            Ok(_) => Ok(()),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            Err(other) => panic!("not a reshape error: {other:?}"),
        }
    }

    /// Whether each neuron of the area fired in the burst that ran last
    fn fires(&self, area: Area) -> Vec<bool> {
        let start = self
            .engine
            .rayon_data
            .table_cortical
            .cortical_lookups
            .get(area)
            .unwrap()
            .engine_neuron_start
            .quant_to_usize();
        (0..self.neurons[area.quant_to_usize()])
            .map(|local| {
                let index = EngineNeuronIndex::<u32>::quant_from_usize_unchecked(start + local);
                self.engine
                    .rayon_data
                    .phase_2_neuron_dynamics
                    .neuron_flags
                    .get(index)
                    .unwrap()
                    .scratch_is_firing()
            })
            .collect()
    }

    /// What the first neuron of a legacy area holds after the burst that ran last
    fn charge(&self, area: Area) -> f32 {
        let table = self.engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap();
        let index = NeuronModelNeuronQuantIndex::<u32>::quant_from_usize_unchecked(table.model_neuron_quant_start.quant_to_usize());
        self.engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.get(index).unwrap().deref()
    }

    /// The signal of the modulator at a position
    fn signal(&self, modulator: usize) -> f32 {
        self.engine.rayon_data.modulation.signals()[modulator].signal
    }

    /// Makes one neuron of an area fire in the next burst
    fn make_fire(&mut self, area: Area, neuron: usize) {
        let data = &mut self.engine.rayon_data;
        let start = data.table_cortical.cortical_lookups.get(area).unwrap().engine_neuron_start.quant_to_usize();
        let index = EngineNeuronIndex::quant_from_usize_unchecked(start + neuron);
        data.phase_2_neuron_dynamics.neuron_flags.get_mut(index).unwrap().set_scratch_is_forced_to_fire(true);
    }

    fn mapping_level(&self, list: u16) -> MappingModulation {
        self.engine
            .rayon_data
            .modulation
            .levels()
            .mapping(ModulatorListIndex::<u16>::new(list))
    }

    /// Everything an edit that was refused must leave as it was
    fn fingerprint(&self) -> String {
        let data = &self.engine.rayon_data;
        let mut text = format!(
            "{:?} {:?} {:?} {:?}",
            data.modulation.modulators, data.modulation.signals, data.modulation.list_starts, data.modulation.entries
        );
        for area in data.table_cortical.cortical_lookups.iter() {
            text += &format!(" {:?}", area.modulation);
        }
        for mapping in data.table_axon_bundle.axon_bundle_lookups.iter() {
            text += &format!(" {:?}", mapping.modulation);
        }
        text
    }
}

fn settings(kind: ModulatorKind, magnitude: f32, strength: ModulatorStrength, timing: ModulatorTiming) -> ModulatorSettings {
    ModulatorSettings::new(kind, magnitude, strength, timing).unwrap()
}

fn placement(settings: ModulatorSettings, driver: Area, previous: Option<u16>) -> Placement {
    ModulatorPlacement {
        settings,
        driver: Some(driver),
        previous: previous.map(ModulatorIndex::new),
    }
}

/// `lists` start with list 1, and hold the positions of modulators
fn plan(modulators: Vec<Placement>, lists: Vec<Vec<u16>>, mappings: Vec<(Bundle, u16)>) -> Replace {
    Replace {
        modulators,
        lists: lists.into_iter().map(|list| list.into_iter().map(ModulatorIndex::new).collect()).collect(),
        areas: vec![],
        mappings: mappings.into_iter().map(|(bundle, list)| (bundle, ModulatorListIndex::new(list))).collect(),
        learned_mappings: vec![],
    }
}

//region Golden traces

#[derive(serde::Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

#[derive(serde::Deserialize)]
struct Trace {
    name: String,
    settings: TraceSettings,
    rows: Vec<Row>,
}

#[derive(serde::Deserialize)]
struct TraceSettings {
    source_psp: f32,
    modulators: Vec<TraceModulator>,
}

#[derive(serde::Deserialize)]
struct TraceModulator {
    kind: String,
    magnitude_percent: f32,
    graded: bool,
    full_scale_potential: f32,
    driver_potential: f32,
    fire_bursts: Vec<usize>,
}

#[derive(serde::Deserialize)]
struct Row {
    transmission_factor: f32,
    reward: f32,
    learning_factor: f32,
    contribution: f32,
}

fn kind_of(name: &str) -> ModulatorKind {
    match name {
        "synaptic.gate" => ModulatorKind::Gate,
        "synaptic.transmission_gain" => ModulatorKind::TransmissionGain,
        "synaptic.reward" => ModulatorKind::Reward,
        "synaptic.learning_rate" => ModulatorKind::LearningRate,
        other => panic!("unsupported modulator kind {other}"),
    }
}

/// The golden traces bit for bit through real bursts; recorded burst `b` is burst `b + FIRST_DRIVER_BURST` here.
#[test]
fn the_golden_traces_come_out_bit_for_bit_through_real_bursts() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/feagi_connectome/tests/data/modulators-golden-traces.json");
    let golden: Golden = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(golden.traces.len(), 4);
    let mut compared = 0;
    for trace in &golden.traces {
        let mut rig = Rig::new(1);
        let source = rig.add_power(trace.settings.source_psp);
        let target = rig.add_legacy(
            Legacy {
                threshold: 1.0e9,
                ..Legacy::default()
            },
            None,
        );
        let bundle = rig.connect(source, target, 1.0);
        let mut placements = Vec::new();
        for modulator in &trace.settings.modulators {
            let bursts: Vec<usize> = modulator.fire_bursts.iter().map(|burst| burst + FIRST_DRIVER_BURST).collect();
            let driver = rig.add_driver_that_fires_in(&bursts, modulator.driver_potential);
            let strength = if modulator.graded {
                ModulatorStrength::Graded {
                    full_scale: modulator.full_scale_potential,
                }
            } else {
                ModulatorStrength::Fixed
            };
            placements.push(placement(
                settings(
                    kind_of(&modulator.kind),
                    modulator.magnitude_percent,
                    strength,
                    ModulatorTiming::EVERY_FIRE,
                ),
                driver,
                None,
            ));
        }
        let list = (0..placements.len() as u16).collect();
        rig.replace(plan(placements, vec![list], vec![(bundle, 1)])).unwrap();

        for _ in 0..FIRST_DRIVER_BURST {
            rig.run_burst();
        }
        for (burst, row) in trace.rows.iter().enumerate() {
            // What is in force in this burst was made by the step of the one before
            let level = rig.mapping_level(1);
            let context = format!("{} burst {burst}", trace.name);
            assert_eq!(
                level.transmission().factor().to_bits(),
                row.transmission_factor.to_bits(),
                "transmission, {context}"
            );
            assert_eq!(level.reward().unwrap_or(0.0).to_bits(), row.reward.to_bits(), "reward, {context}");
            assert_eq!(
                level.learning_rate().factor().to_bits(),
                row.learning_factor.to_bits(),
                "learning rate, {context}"
            );
            rig.run_burst();
            assert_eq!(
                rig.charge(target).to_bits(),
                row.contribution.to_bits(),
                "what the target received, {context}"
            );
            compared += 4;
        }
    }
    assert_eq!(compared, 4 * 16 * 4);
}

//endregion

//region Duration and rest

/// A gate whose driver gets input in every burst from burst 1 on, as the power neuron reaches it at the end of burst 0. Gives what the
/// driver fired, whether the modulator was in effect, and what the target behind the gate got, by burst
fn gate_with_timing(duration: u16, pause: u16, bursts: usize) -> (Vec<bool>, Vec<bool>, Vec<f32>) {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(
        Legacy {
            threshold: 1.0e9,
            ..Legacy::default()
        },
        None,
    );
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_fed_by_power();
    let gate = settings(
        ModulatorKind::Gate,
        100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming {
            duration_bursts: duration,
            pause_bursts: pause,
        },
    );
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 1)])).unwrap();
    let (mut fired, mut in_effect, mut received) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..bursts {
        rig.run_burst();
        fired.push(rig.fires(driver)[0]);
        in_effect.push(rig.engine.rayon_data.modulation.signals()[0].signal == 1.0);
        received.push(rig.charge(target));
    }
    (fired, in_effect, received)
}

#[test]
fn an_effect_lasts_for_its_duration_then_pauses_and_the_driver_fires_on() {
    for (duration, pause) in [(1, 0), (1, 1), (1, 3), (5, 0), (5, 1), (5, 3), (20, 1), (20, 3)] {
        let bursts = 100;
        let (fired, in_effect, received) = gate_with_timing(duration, pause, bursts);
        let mut expected = vec![false]; // burst 0: the power neuron fires, nothing reached the driver yet
        while expected.len() < bursts {
            expected.extend(std::iter::repeat_n(true, duration as usize));
            expected.extend(std::iter::repeat_n(false, pause as usize));
        }
        expected.truncate(bursts);
        assert_eq!(in_effect, expected, "duration {duration}, pause {pause}");
        // Only its input decides what the driver does
        assert_eq!(fired, (0..bursts).map(|burst| burst >= 1).collect::<Vec<_>>(), "duration {duration}, pause {pause}");
        // The gate is open in the burst after each burst of effect, and the target gets the power's 0.5 then
        for burst in 1..bursts {
            let expect = if expected[burst - 1] { 0.5f32 } else { 0.0 };
            assert_eq!(received[burst].to_bits(), expect.to_bits(), "received in burst {burst}, duration {duration}, pause {pause}");
        }
    }
}

/// An area that drives with a duration of 1 and no pause, as every existing area does: each of its fires counts, also those in a row. A
/// pause of even one burst would lose every second one of them
#[test]
fn every_fire_of_a_driver_without_a_pause_counts() {
    let mut rig = Rig::new(1);
    let fires_in = [2, 3, 4, 6, 9, 10, 11, 12, 15, 17, 18, 22];
    let driver = rig.add_driver_that_fires_in(&fires_in, 1.0);
    let reward = settings(ModulatorKind::Reward, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    let with_a_pause = settings(ModulatorKind::Reward, 100.0, ModulatorStrength::Fixed, ModulatorTiming { duration_bursts: 1, pause_bursts: 1 });
    // Both on the same driver, each with a timing of its own
    rig.replace(plan(vec![placement(reward, driver, None), placement(with_a_pause, driver, None)], vec![], vec![])).unwrap();
    let mut in_effect = [vec![], vec![]];
    for burst in 0..25 {
        rig.run_burst();
        assert_eq!(rig.fires(driver)[0], fires_in.contains(&burst), "burst {burst}");
        for (signal, bursts) in rig.engine.rayon_data.modulation.signals().iter().zip(&mut in_effect) {
            if signal.signal > 0.0 {
                bursts.push(burst);
            }
        }
    }
    assert_eq!(in_effect[0], fires_in);
    assert_eq!(in_effect[1], [2, 4, 6, 9, 11, 15, 17, 22]);
}

//endregion

//region Edits

/// A gate whose driver has not fired is closed in the first burst after the plan is set, and while loading
#[test]
fn a_gate_is_closed_in_the_first_burst_after_it_is_set() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(
        Legacy {
            threshold: 1.0e9,
            ..Legacy::default()
        },
        None,
    );
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_that_fires_in(&[1000], 1.0);
    // While loading: the plan is set before any burst
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    assert_eq!(rig.mapping_level(0).transmission(), ModulatedStrength::Open);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 1)]))
        .unwrap();
    assert!(rig.mapping_level(1).transmission().is_closed(), "closed right after the plan was set");
    rig.run_burst();
    assert_eq!(rig.charge(target), 0.0, "closed in the first burst");
    // After an edit in the middle of a run: the mapping was open, runs, and then gets a gate
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(
        Legacy {
            threshold: 1.0e9,
            ..Legacy::default()
        },
        None,
    );
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_that_fires_in(&[1000], 1.0);
    for _ in 0..5 {
        rig.run_burst();
    }
    assert_eq!(rig.charge(target), 0.5, "open without a plan");
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 1)]))
        .unwrap();
    rig.run_burst();
    assert_eq!(rig.charge(target), 0.0, "closed in the first burst after the edit");
}

/// A plan replaced in the middle of an effect, with the modulator naming where it was, goes on as if nothing happened
#[test]
fn a_replace_in_the_middle_of_an_effect_keeps_it_running() {
    let run = |replace_at: Option<usize>| {
        let mut rig = Rig::new(1);
        let source = rig.add_power(0.5);
        let target = rig.add_legacy(
            Legacy {
                threshold: 1.0e9,
                ..Legacy::default()
            },
            None,
        );
        let bundle = rig.connect(source, target, 1.0);
        let other = rig.add_driver_that_fires_in(&[4], 1.0);
        let driver = rig.add_driver_fed_by_power();
        let timed = settings(
            ModulatorKind::Gate,
            100.0,
            ModulatorStrength::Fixed,
            ModulatorTiming {
                duration_bursts: 20,
                pause_bursts: 3,
            },
        );
        rig.replace(plan(vec![placement(timed, driver, None)], vec![vec![0]], vec![(bundle, 1)]))
            .unwrap();
        let mut history = Vec::new();
        for burst in 0..60 {
            if Some(burst) == replace_at {
                // A second modulator in front of it, so the timed one is now number 1
                let extra = settings(
                    ModulatorKind::TransmissionGain,
                    50.0,
                    ModulatorStrength::Fixed,
                    ModulatorTiming::EVERY_FIRE,
                );
                let result = rig.replace(plan(
                    vec![placement(extra, other, None), placement(timed, driver, Some(0))],
                    vec![vec![1], vec![0]],
                    vec![(bundle, 1)],
                ));
                result.unwrap();
            }
            rig.run_burst();
            let in_effect = rig.engine.rayon_data.modulation.signals().last().unwrap().signal > 0.0;
            history.push((in_effect, rig.charge(target).to_bits()));
        }
        history
    };
    let uninterrupted = run(None);
    // Burst 10 is in the middle of the 20 of the effect. The second modulator does not change what the gate does
    let replaced = run(Some(10));
    assert_eq!(
        uninterrupted.iter().map(|(in_effect, _)| *in_effect).collect::<Vec<_>>(),
        replaced.iter().map(|(in_effect, _)| *in_effect).collect::<Vec<_>>()
    );
    assert!(uninterrupted[1..21].iter().all(|(in_effect, _)| *in_effect), "the effect is 20 bursts long");
    assert!(!uninterrupted[21].0, "then it pauses");
    // The gain starts at the burst the other driver fires in, so the target's charge can only differ from there on
    for burst in 0..10 {
        assert_eq!(uninterrupted[burst], replaced[burst], "burst {burst}");
    }
}

/// Two mappings between the same areas, one gated: only that one stops
#[test]
fn only_the_gated_mapping_stops() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(
        Legacy {
            threshold: 1.0e9,
            ..Legacy::default()
        },
        None,
    );
    let gated = rig.connect(source, target, 1.0);
    let _free = rig.connect(source, target, 0.25);
    let driver = rig.add_driver_that_fires_in(&[6], 1.0);
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(gated, 1)]))
        .unwrap();
    let mut received = Vec::new();
    for _ in 0..10 {
        rig.run_burst();
        received.push(rig.charge(target));
    }
    // The driver fires in burst 6, so the gate is open in burst 7 only
    for (burst, charge) in received.iter().enumerate() {
        let expected = if burst == 7 { 0.625 } else { 0.125 };
        assert_eq!(charge.to_bits(), f32::to_bits(expected), "burst {burst}");
    }
}

/// A mapping that was open and sent something in burst t, and is closed in t + 1, delivers 0 then, not what it sent before
#[test]
fn a_mapping_that_closes_delivers_nothing_and_not_the_burst_before() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(Legacy { threshold: 1.0e9, ..Legacy::default() }, None);
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_that_fires_in(&[6], 1.0);
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 1)])).unwrap();
    let received: Vec<f32> = (0..11)
        .map(|_| {
            rig.run_burst();
            rig.charge(target)
        })
        .collect();
    // The driver fires in burst 6, so the gate is open in burst 7 only
    let expected: Vec<f32> = (0..11).map(|burst| if burst == 7 { 0.5 } else { 0.0 }).collect();
    assert_eq!(received.iter().map(|charge| charge.to_bits()).collect::<Vec<_>>(), expected.iter().map(|charge| charge.to_bits()).collect::<Vec<_>>());
}

//endregion

//region Refusals

/// A refused plan changes nothing: not what is stored, and not what the engine does afterwards
#[test]
fn every_refusal_changes_nothing() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let power_area = source;
    let target = rig.add_legacy(
        Legacy {
            threshold: 1.0e9,
            ..Legacy::default()
        },
        None,
    );
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_that_fires_in(&[3, 9], 1.0);
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 1)]))
        .unwrap();
    rig.run_burst();
    let before = rig.fingerprint();
    let memory_freeze = settings(ModulatorKind::MemoryFreeze, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    let missing_area = Area::quant_from_usize_unchecked(500);
    let missing_bundle = Bundle::quant_from_usize_unchecked(500);

    let mut refused: Vec<(&str, Replace, fn(&ConnectomeReshapeError<Fiq>) -> bool)> = Vec::new();
    refused.push((
        "a modulator that does not exist",
        plan(vec![placement(gate, driver, None)], vec![vec![4]], vec![]),
        |e| matches!(e, ConnectomeReshapeError::ModulationListUnknownModulator(unknown) if unknown.quant_to_usize() == 4),
    ));
    refused.push((
        "a mapping that does not exist",
        plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(missing_bundle, 1)]),
        |e| matches!(e, ConnectomeReshapeError::ModulationUnknownMapping(_)),
    ));
    refused.push((
        "a previous position that does not exist",
        plan(vec![placement(gate, driver, Some(3))], vec![vec![0]], vec![(bundle, 1)]),
        |e| matches!(e, ConnectomeReshapeError::ModulationUnknownPrevious(_)),
    ));
    refused.push((
        "a previous position named twice",
        plan(
            vec![placement(gate, driver, Some(0)), placement(gate, driver, Some(0))],
            vec![vec![0]],
            vec![(bundle, 1)],
        ),
        |e| matches!(e, ConnectomeReshapeError::ModulationPreviousNamedTwice(_)),
    ));
    refused.push((
        "a mapping on list 0",
        plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 0)]),
        |e| matches!(e, ConnectomeReshapeError::ModulationTargetListIsNone),
    ));
    refused.push((
        "a mapping on a list that does not exist",
        plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 2)]),
        |e| matches!(e, ConnectomeReshapeError::ModulationTargetListDoesNotFit),
    ));
    refused.push((
        "a mapping on a list that holds no kind that acts on mappings",
        plan(vec![placement(memory_freeze, driver, None)], vec![vec![0]], vec![(bundle, 1)]),
        |e| matches!(e, ConnectomeReshapeError::ModulationTargetListDoesNotFit),
    ));
    let mut ordinary_area_with_a_freeze = plan(vec![placement(memory_freeze, driver, None)], vec![vec![0]], vec![]);
    ordinary_area_with_a_freeze.areas = vec![(target, ModulatorListIndex::new(1))];
    refused.push((
        "an ordinary area on a list for memory areas",
        ordinary_area_with_a_freeze,
        |e| matches!(e, ConnectomeReshapeError::ModulationTargetListDoesNotFit),
    ));
    refused.push((
        "a driver that does not exist",
        plan(vec![placement(gate, missing_area, None)], vec![vec![0]], vec![(bundle, 1)]),
        |e| matches!(e, ConnectomeReshapeError::InvalidCorticalAreaIndex(_)),
    ));
    let mut area_of_another_model = plan(vec![placement(gate, driver, None)], vec![], vec![]);
    let threshold = settings(
        ModulatorKind::FiringThreshold,
        50.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::EVERY_FIRE,
    );
    area_of_another_model.modulators = vec![placement(threshold, driver, None)];
    area_of_another_model.lists = vec![vec![ModulatorIndex::new(0)]];
    area_of_another_model.areas = vec![(power_area, ModulatorListIndex::new(1))];
    refused.push((
        "a target of a neuron model without modulators",
        area_of_another_model,
        |e| matches!(e, ConnectomeReshapeError::ModulationNeuronModelHasNone(_)),
    ));
    let mut target_that_does_not_exist = plan(vec![placement(threshold, driver, None)], vec![vec![0]], vec![]);
    target_that_does_not_exist.areas = vec![(missing_area, ModulatorListIndex::new(1))];
    refused.push((
        "a target area that does not exist",
        target_that_does_not_exist,
        |e| matches!(e, ConnectomeReshapeError::InvalidCorticalAreaIndex(_)),
    ));
    refused.push((
        "a mapping with two lists",
        plan(
            vec![placement(gate, driver, None)],
            vec![vec![0], vec![0]],
            vec![(bundle, 1), (bundle, 2)],
        ),
        |e| matches!(e, ConnectomeReshapeError::ModulationTargetNamedTwice),
    ));

    for (what, step, is_expected) in refused {
        let error = rig.replace(step).expect_err(what);
        assert!(is_expected(&error), "{what}: got {error:?}");
        assert!(!error.is_corrupted(), "{what}");
        assert_eq!(rig.fingerprint(), before, "{what} changed something");
    }
    // And the engine still does what it did: the level of the burst after the driver fired in burst 3 is read after burst 3 ran
    let mut open = Vec::new();
    for _ in 0..5 {
        rig.run_burst();
        open.push(!rig.mapping_level(1).transmission().is_closed());
    }
    assert_eq!(open, vec![false, false, true, false, false]);
    let _ = target;
}

//endregion

/// The memory kinds fill their levels from the subscriptions alone, with no memory area in the connectome
#[test]
fn memory_levels_follow_their_drivers_without_a_memory_area() {
    let mut rig = Rig::new(1);
    let driver = rig.add_driver_that_fires_in(&[4], 1.0);
    let freeze = settings(ModulatorKind::MemoryFreeze, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    rig.replace(plan(vec![placement(freeze, driver, None)], vec![vec![0]], vec![])).unwrap();
    let frozen: Vec<bool> = (0..7)
        .map(|_| {
            rig.run_burst();
            MemoryModulation::of(rig.engine.rayon_data.modulation.levels().list(ModulatorListIndex::<u16>::new(1)).signals()).is_frozen()
        })
        .collect();
    // The driver fires in burst 4, so the level of that burst is frozen
    assert_eq!(frozen, vec![false, false, false, false, true, false, false]);
}

/// A driver of any size starts the effect when any of its neurons fires, and one that is made to fire in the pause starts nothing, while the
/// pause counts on
#[test]
fn a_driver_of_several_neurons_that_is_made_to_fire_in_the_pause_starts_nothing() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(Legacy { threshold: 1.0e9, ..Legacy::default() }, None);
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_legacy(Legacy { neurons: 3, ..Legacy::default() }, None);
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming { duration_bursts: 2, pause_bursts: 3 });
    rig.replace(plan(vec![placement(gate, driver, None)], vec![vec![0]], vec![(bundle, 1)])).unwrap();
    let mut open = Vec::new();
    for burst in 0..14 {
        // Burst 1 starts the effect, 2 is in it, 3 to 5 are the pause with a fire in 4, and 6 starts the next one
        let neuron = match burst {
            1 => Some(2),
            4 => Some(0),
            6 | 13 => Some(1),
            _ => None,
        };
        if let Some(neuron) = neuron {
            rig.make_fire(driver, neuron);
        }
        rig.run_burst();
        assert_eq!(rig.fires(driver).contains(&true), neuron.is_some(), "burst {burst}");
        open.push(!rig.mapping_level(1).transmission().is_closed());
    }
    assert_eq!(open, (0..14).map(|burst| [1, 2, 6, 7, 13].contains(&burst)).collect::<Vec<_>>());
}

//region Threads

/// The same plan, run with 1, 2 and 8 threads, gives the same fires and levels in every burst
#[test]
fn threads_do_not_change_fires_or_levels() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut rig = Rig::new(7);
            let power = rig.add_power(1.0);
            let first = rig.add_legacy(
                Legacy {
                    neurons: 40,
                    threshold: 0.6,
                    increment_x: 0.07,
                    accumulating: true,
                    leak: 0.1,
                    ..Legacy::default()
                },
                None,
            );
            let second = rig.add_legacy(
                Legacy {
                    neurons: 12,
                    threshold: 0.5,
                    increment_x: 0.1,
                    accumulating: true,
                    leak: 0.05,
                    ..Legacy::default()
                },
                None,
            );
            let third = rig.add_legacy(
                Legacy {
                    neurons: 5,
                    threshold: 0.4,
                    accumulating: true,
                    ..Legacy::default()
                },
                None,
            );
            rig.connect(power, first, 1.0);
            let a = rig.connect(first, second, 0.3);
            let b = rig.connect(second, third, 0.5);
            let c = rig.connect(first, third, 0.2);
            let timed_driver = rig.add_driver_fed_by_power();
            let follower = rig.add_legacy(
                Legacy {
                    threshold: 2.0,
                    accumulating: true,
                    ..Legacy::default()
                },
                None,
            );
            rig.connect(first, follower, 0.1);
            let late = rig.add_driver_that_fires_in(&[20, 21, 50, 90, 130], 0.8);
            let plans = vec![
                placement(
                    settings(
                        ModulatorKind::Gate,
                        100.0,
                        ModulatorStrength::Fixed,
                        ModulatorTiming {
                            duration_bursts: 7,
                            pause_bursts: 5,
                        },
                    ),
                    timed_driver,
                    None,
                ),
                placement(
                    settings(
                        ModulatorKind::TransmissionGain,
                        80.0,
                        ModulatorStrength::Graded { full_scale: 1.0 },
                        ModulatorTiming::EVERY_FIRE,
                    ),
                    late,
                    None,
                ),
                placement(
                    settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE),
                    follower,
                    None,
                ),
                placement(
                    settings(ModulatorKind::Reward, -100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE),
                    late,
                    None,
                ),
            ];
            rig.replace(plan(plans, vec![vec![0, 1], vec![2, 1, 3]], vec![(a, 1), (b, 2), (c, 2)])).unwrap();
            let mut history: Vec<Vec<u32>> = Vec::new();
            for _ in 0..200 {
                rig.run_burst();
                let mut row: Vec<u32> = [first, second, third, follower, timed_driver]
                    .iter()
                    .flat_map(|area| rig.fires(*area))
                    .map(u32::from)
                    .collect();
                for list in 0..3u16 {
                    let level = rig.mapping_level(list);
                    row.push(level.transmission().factor().to_bits());
                    row.push(level.reward().unwrap_or(0.0).to_bits());
                }
                row.push(rig.charge(third).to_bits());
                history.push(row);
            }
            history
        })
    };
    let one = run(1);
    let fired: u32 = one.iter().map(|row| row[..57].iter().sum::<u32>()).sum();
    assert!(fired > 200, "the circuit does something: {fired} fires");
    assert_eq!(one, run(2));
    assert_eq!(one, run(8));
}

//endregion

#[allow(dead_code)]
fn _unused(_: CorticalAreaNeuronLocalIndex<u32>) {}

mod drivers;
mod leak;
mod neuron;
