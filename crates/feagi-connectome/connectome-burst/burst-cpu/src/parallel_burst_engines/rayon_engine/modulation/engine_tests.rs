//! The modulators on a whole engine: the golden traces of the previous engine through real bursts, duration and rest,
//! edits of the plan, refusals, and the same result whatever the number of threads

use super::*;
use crate::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditResultantEnum};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use connectome_basis::modulation::{ModulatorKind, ModulatorTiming, SubscriptionError};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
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
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;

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
            CPURayonBurstEngineInitParameters { run_seed: seed },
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
        edit: burst_basis::connectome_editing::ConnectomeEditEnum<Fiq>,
    ) -> Result<ConnectomeEditResultantEnum<Fiq>, ConnectomeEditError<Fiq>> {
        block_on_thread(self.engine.run_connectome_edit(edit))
    }

    fn add_area(
        &mut self,
        neurogenesis: NMEnum<connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag<Fiq>>,
        neurons: usize,
    ) -> Area {
        let add = ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: neurogenesis,
            draw_key: self.neurons.len() as u64,
        };
        let area = match self.edit(add.into()).unwrap() {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
            _ => panic!("wrong resultant"),
        };
        assert_eq!(area.quant_to_usize(), self.neurons.len());
        self.neurons.push(neurons);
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
                .map(|countdown| NMFeagiLegacyDataNeuronInternal {
                    refractory_countdown: Period::new(countdown),
                })
                .collect(),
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

    fn mapping_level(&self, list: u16) -> MappingModulation {
        self.engine
            .rayon_data
            .modulation
            .levels()
            .mapping(MappingModulationIndex::<u16>::quant_from_usize_unchecked(list as usize))
    }

    /// Everything an edit that was refused must leave as it was
    fn fingerprint(&self) -> String {
        let data = &self.engine.rayon_data;
        let mut text = format!(
            "{:?} {:?} {:?} {:?} {:?} {:?}",
            data.modulation.modulators,
            data.modulation.subscriptions,
            data.modulation.mapping_levels,
            data.modulation.neuron_levels,
            data.modulation.memory_levels,
            data.modulation.drivers
        );
        for area in data.table_cortical.cortical_lookups.iter() {
            text += &format!(" {:?} {:?}", area.neuron_modulation, area.memory_modulation);
        }
        for mapping in data.table_axon_bundle.axon_bundle_lookups.iter() {
            text += &format!(" {:?}", mapping.modulation);
        }
        text
    }
}

fn settings(kind: ModulatorKind, magnitude: f32, strength: ModulatorStrength, timing: ModulatorTiming) -> ModulatorSettings {
    ModulatorSettings::new(kind, magnitude, strength, timing, None).unwrap()
}

fn placement(settings: ModulatorSettings, driver: Area, previous: Option<u16>) -> Placement {
    ModulatorPlacement {
        settings,
        driver,
        previous: previous.map(ModulatorIndex::new),
    }
}

fn subscription(list: u16, modulator: u16) -> Subscription<u16> {
    Subscription {
        list,
        modulator: ModulatorIndex::new(modulator),
    }
}

fn plan(modulators: Vec<Placement>, subscriptions: Vec<Subscription<u16>>, mappings: Vec<(Bundle, u16)>) -> Replace {
    Replace {
        modulators,
        subscriptions,
        neuron_areas: vec![],
        memory_areas: vec![],
        mappings: mappings
            .into_iter()
            .map(|(bundle, list)| (bundle, MappingModulationIndex::new(list)))
            .collect(),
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

/// The traces played through bursts: drivers are neurons that fire at the recorded bursts, and the target of the
/// mapping holds what it received. The recorded burst `b` is burst `b + FIRST_DRIVER_BURST` here, since nothing can fire
/// before it. In the bursts before, no driver fires, as in the first rows of every trace
#[test]
fn the_golden_traces_come_out_bit_for_bit_through_real_bursts() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/modulators-golden-traces.json");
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
                    ModulatorTiming::FollowsDriver,
                ),
                driver,
                None,
            ));
        }
        let subscriptions = (0..placements.len() as u16).map(|modulator| subscription(1, modulator)).collect();
        rig.replace(plan(placements, subscriptions, vec![(bundle, 1)])).unwrap();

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

/// The fires of a driver that gets input in every burst: `D` of them, then `max(rest, 1)` silent, and so on. It fires in
/// burst 1 first, as the power neuron reaches it at the end of burst 0
fn driver_fires_with_timing(duration: u16, rest: u16, bursts: usize) -> (Vec<bool>, Vec<f32>) {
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
        ModulatorTiming::Own {
            duration_bursts: duration,
            rest_bursts: rest,
        },
    );
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)]))
        .unwrap();
    let mut fired = Vec::new();
    let mut received = Vec::new();
    for _ in 0..bursts {
        rig.run_burst();
        fired.push(rig.fires(driver)[0]);
        received.push(rig.charge(target));
    }
    (fired, received)
}

#[test]
fn a_driver_fires_for_the_duration_then_rests_for_at_least_one_burst() {
    for duration in [1u16, 5, 20] {
        for rest in [0u16, 3] {
            let bursts = 100;
            let (fired, received) = driver_fires_with_timing(duration, rest, bursts);
            let mut expected = vec![false]; // burst 0: the power neuron fires, nothing reached the driver yet
            while expected.len() < bursts {
                expected.extend(std::iter::repeat_n(true, duration as usize));
                expected.extend(std::iter::repeat_n(false, rest.max(1) as usize));
            }
            expected.truncate(bursts);
            assert_eq!(fired, expected, "duration {duration}, rest {rest}");
            // The gate is open in the burst after each fire of the driver, and the target gets the power's 0.5 then
            for burst in 1..bursts {
                let expect = if expected[burst - 1] { 0.5f32 } else { 0.0 };
                assert_eq!(
                    received[burst].to_bits(),
                    expect.to_bits(),
                    "received in burst {burst}, duration {duration}, rest {rest}"
                );
            }
        }
    }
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
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver);
    assert_eq!(rig.mapping_level(0).transmission(), ModulatedStrength::Open);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)]))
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
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)]))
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
            ModulatorTiming::Own {
                duration_bursts: 20,
                rest_bursts: 3,
            },
        );
        rig.replace(plan(vec![placement(timed, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)]))
            .unwrap();
        let mut history = Vec::new();
        for burst in 0..60 {
            if Some(burst) == replace_at {
                // A second modulator in front of it, so the timed one is now number 1
                let extra = settings(
                    ModulatorKind::TransmissionGain,
                    50.0,
                    ModulatorStrength::Fixed,
                    ModulatorTiming::FollowsDriver,
                );
                let result = rig.replace(plan(
                    vec![placement(extra, other, None), placement(timed, driver, Some(0))],
                    vec![subscription(1, 1), subscription(2, 0)],
                    vec![(bundle, 1)],
                ));
                result.unwrap();
            }
            rig.run_burst();
            history.push((rig.fires(driver)[0], rig.charge(target).to_bits()));
        }
        history
    };
    let uninterrupted = run(None);
    // Burst 10 is in the middle of the 20 of the effect. The second modulator does not change what the gate does
    let replaced = run(Some(10));
    assert_eq!(
        uninterrupted.iter().map(|(fired, _)| *fired).collect::<Vec<_>>(),
        replaced.iter().map(|(fired, _)| *fired).collect::<Vec<_>>()
    );
    assert!(uninterrupted[1..21].iter().all(|(fired, _)| *fired), "the effect is 20 bursts long");
    assert!(!uninterrupted[21].0, "then it rests");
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
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(gated, 1)]))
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
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver);
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)])).unwrap();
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
    let wide = rig.add_legacy(
        Legacy {
            neurons: 2,
            ..Legacy::default()
        },
        None,
    );
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_that_fires_in(&[3, 9], 1.0);
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver);
    let timed = settings(
        ModulatorKind::Gate,
        100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::Own {
            duration_bursts: 2,
            rest_bursts: 1,
        },
    );
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)]))
        .unwrap();
    rig.run_burst();
    let before = rig.fingerprint();
    let memory_freeze = settings(ModulatorKind::MemoryFreeze, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver);
    let missing_area = Area::quant_from_usize_unchecked(500);
    let missing_bundle = Bundle::quant_from_usize_unchecked(500);

    let mut refused: Vec<(&str, Replace, Box<dyn Fn(&ConnectomeReshapeError<Fiq>) -> bool>)> = Vec::new();
    refused.push((
        "list 0",
        plan(vec![placement(gate, driver, None)], vec![subscription(0, 0)], vec![]),
        Box::new(|e| {
            matches!(
                e,
                ConnectomeReshapeError::ModulationSubscriptionRefused(SubscriptionError::ListZero { index: 0 })
            )
        }),
    ));
    refused.push((
        "a modulator that does not exist",
        plan(vec![placement(gate, driver, None)], vec![subscription(1, 4)], vec![]),
        Box::new(|e| {
            matches!(
                e,
                ConnectomeReshapeError::ModulationSubscriptionRefused(SubscriptionError::ModulatorOutOfRange { index: 0 })
            )
        }),
    ));
    refused.push((
        "a mapping that does not exist",
        plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(missing_bundle, 1)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationUnknownMapping(_))),
    ));
    refused.push((
        "a previous position that does not exist",
        plan(vec![placement(gate, driver, Some(3))], vec![subscription(1, 0)], vec![(bundle, 1)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationUnknownPrevious(_))),
    ));
    refused.push((
        "a previous position named twice",
        plan(
            vec![placement(gate, driver, Some(0)), placement(gate, driver, Some(0))],
            vec![subscription(1, 0)],
            vec![(bundle, 1)],
        ),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationPreviousNamedTwice(_))),
    ));
    refused.push((
        "a timing of its own on a driver of two neurons",
        plan(vec![placement(timed, wide, None)], vec![subscription(1, 0)], vec![(bundle, 1)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationDriverNeedsOneNeuron(_))),
    ));
    refused.push((
        "a mapping on list 0",
        plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 0)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationTargetListIsNone)),
    ));
    refused.push((
        "a mapping on a list nobody is subscribed to",
        plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 2)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationTargetListHasNoSubscription)),
    ));
    let mut memory_area_of_another_model = plan(vec![placement(memory_freeze, driver, None)], vec![subscription(1, 0)], vec![]);
    memory_area_of_another_model.memory_areas = vec![(target, MemoryModulationIndex::new(1))];
    refused.push((
        "a memory area that is not of the memory neuron model",
        memory_area_of_another_model,
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationNeuronModelHasNone(_))),
    ));
    let single = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::Own { duration_bursts: 2, rest_bursts: 1 });
    refused.push((
        "two timings of their own on one driver",
        plan(vec![placement(single, driver, None), placement(timed, driver, None)], vec![subscription(1, 0), subscription(1, 1)], vec![(bundle, 1)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationDriverHasTwoTimings(_))),
    ));
    refused.push((
        "a driver that does not exist",
        plan(vec![placement(gate, missing_area, None)], vec![subscription(1, 0)], vec![(bundle, 1)]),
        Box::new(|e| matches!(e, ConnectomeReshapeError::InvalidCorticalAreaIndex(_))),
    ));
    let mut area_of_another_model = plan(vec![placement(gate, driver, None)], vec![], vec![]);
    let threshold = settings(
        ModulatorKind::FiringThreshold,
        50.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::FollowsDriver,
    );
    area_of_another_model.modulators = vec![placement(threshold, driver, None)];
    area_of_another_model.subscriptions = vec![subscription(1, 0)];
    area_of_another_model.neuron_areas = vec![(power_area, NeuronModulationIndex::new(1))];
    refused.push((
        "a target of a neuron model without modulators",
        area_of_another_model,
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationNeuronModelHasNone(_))),
    ));
    let mut target_that_does_not_exist = plan(vec![placement(threshold, driver, None)], vec![subscription(1, 0)], vec![]);
    target_that_does_not_exist.neuron_areas = vec![(missing_area, NeuronModulationIndex::new(1))];
    refused.push((
        "a target area that does not exist",
        target_that_does_not_exist,
        Box::new(|e| matches!(e, ConnectomeReshapeError::InvalidCorticalAreaIndex(_))),
    ));
    refused.push((
        "a mapping with two lists",
        plan(
            vec![placement(gate, driver, None)],
            vec![subscription(1, 0), subscription(2, 0)],
            vec![(bundle, 1), (bundle, 2)],
        ),
        Box::new(|e| matches!(e, ConnectomeReshapeError::ModulationTargetNamedTwice)),
    ));

    for (what, step, is_expected) in refused {
        let error = rig.replace(step).expect_err(what);
        assert!(is_expected(&error), "{what}: got {error:?}");
        assert!(!error.is_corrupted(), "{what}");
        assert_eq!(rig.fingerprint(), before, "{what} changed something");
    }
    // A modulator without a timing of its own may share the driver of one with a timing
    let shared = plan(vec![placement(gate, driver, None), placement(single, driver, None)], vec![subscription(1, 0), subscription(1, 1)], vec![(bundle, 1)]);
    rig.replace(shared).unwrap();
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)])).unwrap();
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
    let freeze = settings(ModulatorKind::MemoryFreeze, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver);
    rig.replace(plan(vec![placement(freeze, driver, None)], vec![subscription(1, 0)], vec![])).unwrap();
    let frozen: Vec<bool> = (0..7)
        .map(|_| {
            rig.run_burst();
            rig.engine.rayon_data.modulation.levels().memory(MemoryModulationIndex::<u16>::quant_from_usize_unchecked(1)).is_frozen()
        })
        .collect();
    // The driver fires in burst 4, so the level of that burst is frozen
    assert_eq!(frozen, vec![false, false, false, false, true, false, false]);
}

/// A driver that rests and is stimulated fires anyway: its signal counts in that burst, no new effect starts and the rest
/// does not count down in it
#[test]
fn a_driver_stimulated_while_it_rests_counts_for_that_burst_only() {
    let mut rig = Rig::new(1);
    let source = rig.add_power(0.5);
    let target = rig.add_legacy(Legacy { threshold: 1.0e9, ..Legacy::default() }, None);
    let bundle = rig.connect(source, target, 1.0);
    let driver = rig.add_driver_fed_by_power();
    let gate = settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::Own { duration_bursts: 2, rest_bursts: 3 });
    rig.replace(plan(vec![placement(gate, driver, None)], vec![subscription(1, 0)], vec![(bundle, 1)])).unwrap();
    let start = rig.engine.rayon_data.table_cortical.cortical_lookups.get(driver).unwrap().engine_neuron_start;
    let mut fired = Vec::new();
    let mut open = Vec::new();
    for burst in 0..11 {
        if burst == 4 {
            let flags = rig.engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.get_mut(start).unwrap();
            flags.set_scratch_is_forced_to_fire(true);
        }
        rig.run_burst();
        fired.push(rig.fires(driver)[0]);
        open.push(!rig.mapping_level(1).transmission().is_closed());
    }
    // Fires in 1 and 2, rests in 3, is stimulated in 4, rests in 5 and 6 (3 bursts of rest, the stimulated one not counted), fires from 7
    assert_eq!(fired, vec![false, true, true, false, true, false, false, true, true, false, false]);
    assert_eq!(open, vec![false, true, true, false, true, false, false, true, true, false, false]);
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
                        ModulatorTiming::Own {
                            duration_bursts: 7,
                            rest_bursts: 5,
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
                        ModulatorTiming::FollowsDriver,
                    ),
                    late,
                    None,
                ),
                placement(
                    settings(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver),
                    follower,
                    None,
                ),
                placement(
                    settings(ModulatorKind::Reward, -100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver),
                    late,
                    None,
                ),
            ];
            let subscriptions = vec![
                subscription(1, 0),
                subscription(1, 1),
                subscription(2, 2),
                subscription(2, 1),
                subscription(2, 3),
            ];
            rig.replace(plan(plans, subscriptions, vec![(a, 1), (b, 2), (c, 2)])).unwrap();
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
