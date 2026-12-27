//! What the engine of the ESP32-S3 can't run is refused when a brain is loaded, so that no brain runs in another way than on `burst-cpu`
//! without anyone knowing. Both get the same steps
#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::*;
use crate::burst_basis::connectome_reshaping::*;
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::burst_esp32::esp_32_s3::engine::S3BurstEngine;
use crate::burst_esp32::esp_32_s3::on_computer::{S3ConnectomeFiller, S3FillingError};
use crate::connectome_basis::modulation::{ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
    NMFeagiLegacyMemoryDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseV2VModelDefinition};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Fiq = FeagiIndexQuantizationLow;
type Area = EngineCorticalIndex<<Fiq as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>;
type Mapping = SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<Fiq>>;
type Cpu = CPURayonBurstEngine<Fiq, ()>;
type S3 = S3BurstEngine<Fiq>;
type Edit = ConnectomeEditEnum<Fiq>;

const RUN_SEED: u64 = 11;
const NEURONS: usize = 40;
const BURSTS: usize = 60;

//region Parts of brains

fn area(index: usize) -> Area {
    Area::quant_from_usize_unchecked(index)
}

fn layout() -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        NEURONS, 1, 1, 1,
    ]))
}

/// Keeps what it is charged with until it fires
fn plain() -> Neurogenesis {
    leaking(0.0)
}

fn leaking(constant_leak: f32) -> Neurogenesis {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(1.0),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(0.0),
            firing_threshold: CorticalAreaNeuronPotential::new(1.5),
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::new(1.0),
            consecutive_fire_count_max: 0,
            snooze_period: Period::new(0.0),
            is_accumulating_charge: true,
            constant_leak: CorticalAreaNeuronPotential::new(constant_leak),
            homeostat: None,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::new(0.0),
        },
    };
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
        generator,
    )))
}

fn memory() -> Neurogenesis {
    let (one, zero) = (CorticalAreaNeuronPotential::QUANT_ONE, CorticalAreaNeuronPotential::QUANT_ZERO);
    let period = memory_wrapped::Period::new;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: one,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: NeuronLayoutLinear::<Fiq>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(50)),
        cortical_properties: NMFeagiLegacyMemoryDataCorticalProperties::new(
            core::num::NonZeroU16::MIN,
            period(100.0),
            period(1.0),
            period(1.0),
            None,
            true,
            one,
            one,
            zero,
            period(0.0),
            0,
            period(0.0),
        ),
        cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
    };
    NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
        generator,
    )))
}

fn add_area(cortical_area_neurogenesis: Neurogenesis) -> Edit {
    ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis }.into()
}

/// From every neuron to every neuron
fn fixed() -> Mapping {
    let rule = ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ())
        .unwrap()
        .into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(rule);
    SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into()
}

fn what_it_learns(is_associative: bool) -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 1.0,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(2).unwrap(),
            constant: 1,
            ltp_multiplier: 1,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 10,
            max_weight: Some(20.0),
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative,
        },
    }
}

fn learning() -> Mapping {
    let rule = ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ())
        .unwrap()
        .into_enum();
    let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(what_it_learns(false)).unwrap();
    let generator = VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VPlasticFloat32Definition>::new(rule, parameters);
    SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()
}

fn map(source: usize, destination: usize, synaptogenesis: Mapping, bursts: u32) -> Edit {
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: area(source),
        destination_index: area(destination),
        synaptogenesis,
        delay: SynapticDelay::new(bursts as _).unwrap(),
    }
    .into()
}

/// While `driver` fires, no neuron of `of` does
fn silence(driver: usize, of: usize) -> Edit {
    let settings = ModulatorSettings::new(
        ModulatorKind::FiringProbability,
        -100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::EVERY_FIRE,
    )
    .unwrap();
    let modulator = ModulatorPlacement {
        settings,
        driver: Some(area(driver)),
        previous: None,
    };
    ConnectomeReshapeStepModulationReplace {
        modulators: vec![modulator],
        lists: vec![vec![ModulatorIndex::quant_from_usize_unchecked(0)]],
        areas: vec![(area(of), ModulatorListIndex::quant_from_usize_unchecked(1))],
        mappings: vec![],
        learned_mappings: vec![],
    }
    .into()
}

//endregion

/// One brain, loaded into both engines
struct Both {
    cpu: Cpu,
    /// Gets every step, to see what it refuses
    asked: S3ConnectomeFiller<Fiq>,
    /// Gets only the steps that weren't refused, so that there is a brain
    filler: S3ConnectomeFiller<Fiq>,
}

impl Both {
    fn new() -> Self {
        let parameters = CPURayonBurstEngineInitParameters {
            run_seed: RUN_SEED,
            ..Default::default()
        };
        let cpu = block_on_thread(<Cpu as BurstEngine<Fiq, ()>>::init_burst_engine(parameters, BurstEngineIndex(0), ())).unwrap();
        Self {
            cpu,
            asked: S3ConnectomeFiller::default(),
            filler: S3ConnectomeFiller::default(),
        }
    }

    /// What the S3 engine says to a step that `burst-cpu` takes
    fn load(&mut self, step: Edit) -> Result<(), S3FillingError> {
        let answer = self.asked.take(&step);
        if answer.is_ok() {
            assert_eq!(self.filler.take(&step), Ok(()));
        }
        let resultant = block_on_thread(self.cpu.run_connectome_edit(step)).unwrap_or_else(|error| panic!("burst-cpu: {error:?}"));
        self.asked.answered(&resultant);
        self.filler.answered(&resultant);
        answer
    }

    /// Which neurons of the areas fire in each burst: on `burst-cpu`, where an area is the first number, and here, where it is the second
    fn fired(mut self, areas: &[(usize, usize)]) -> [Vec<Vec<usize>>; 2] {
        let mut s3 = S3::new(self.filler.finish().unwrap(), RUN_SEED, BurstEngineIndex(0)).unwrap();
        let (mut on_cpu, mut on_s3) = (vec![], vec![]);
        for burst in 0..BURSTS {
            let signal = |neuron| NeuronSignal {
                neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                potential: 1.0,
            };
            let signals: Vec<_> = (0..NEURONS).filter(|neuron| (neuron * 7 + burst * 3) % 5 < 2).map(signal).collect();
            let (first_on_cpu, first_on_s3) = areas[0];
            self.cpu.add_neuron_input(area(first_on_cpu), &signals).unwrap();
            s3.add_neuron_input(area(first_on_s3), &signals).unwrap();
            block_on_thread(self.cpu.run_burst(false));
            s3.run_a_burst();
            for (cpu_area, s3_area) in areas {
                let (mut cpu_fired, mut s3_fired) = (vec![], vec![]);
                self.cpu
                    .for_each_fired_neuron(area(*cpu_area), |neuron| cpu_fired.push(neuron.quant_to_usize()))
                    .unwrap();
                s3.for_each_fired_neuron(area(*s3_area), |neuron| s3_fired.push(neuron.quant_to_usize()))
                    .unwrap();
                cpu_fired.sort_unstable();
                on_cpu.push(cpu_fired);
                on_s3.push(s3_fired);
            }
        }
        [on_cpu, on_s3]
    }
}

#[test]
fn what_it_cant_run_is_refused_by_name() {
    use S3FillingError::*;
    let mut both = Both::new();
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(add_area(memory())), Err(UnsupportedNeuronModel));
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(map(0, 2, fixed(), 1)), Ok(()));

    let (source_index, memory_index) = (area(0), area(1));
    let input = ConnectomeReshapeStepMemoryInputAdd {
        source_index,
        memory_index,
        source_key: 7,
    };
    assert_eq!(both.load(input.into()), Err(UnsupportedMemory));
    let replay = ConnectomeReshapeStepMemoryReplayAdd {
        source_index,
        memory_index,
        twin_index: area(3),
    };
    assert_eq!(both.load(replay.into()), Err(UnsupportedMemory));
    let forget = ConnectomeReshapeStepMemoriesForget { memory_area: memory_index };
    assert_eq!(both.load(forget.into()), Err(UnsupportedMemory));
    let learned = ConnectomeReshapeStepLearnedMappingAdd {
        source_index: memory_index,
        destination_index: area(2),
        properties: SMV2VPlasticQuantEnum::Float32(what_it_learns(true)),
        delay: SynapticDelay::SHORTEST,
        most_links: None,
        links_refused: 0,
        was_ever_full: false,
    };
    assert_eq!(both.load(learned.into()), Err(UnsupportedLearnedMapping));
    assert_eq!(both.load(map(0, 2, learning(), 1)), Err(UnsupportedSynapseModel));
    assert_eq!(both.load(map(0, 2, fixed(), 2)), Err(UnsupportedDelay));
    assert_eq!(both.load(add_area(leaking(0.5))), Err(UnsupportedLeakRegulation));
    assert_eq!(both.load(silence(0, 2)), Err(UnsupportedModulators));
}

/// So a program that doesn't look at every answer still can't run a brain with parts missing
#[test]
fn a_brain_it_refused_a_part_of_isnt_finished() {
    let mut both = Both::new();
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(add_area(leaking(0.5))), Err(S3FillingError::UnsupportedLeakRegulation));
    assert_eq!(both.load(map(0, 0, fixed(), 2)), Err(S3FillingError::UnsupportedDelay));
    assert_eq!(both.load(map(0, 0, fixed(), 1)), Ok(()));
    assert_eq!(
        both.asked.finish().err(),
        Some(S3FillingError::UnsupportedLeakRegulation),
        "it is the first one"
    );

    let mut whole = Both::new();
    assert_eq!(whole.load(add_area(plain())), Ok(()));
    assert!(whole.filler.finish().is_ok());
}

#[test]
fn a_brain_is_only_built_up() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let bundle = EngineAxonBundleIndex::quant_from_usize_unchecked(0);
    let changes: [Edit; 5] = [
        ConnectomeReshapeStepCorticalAreaRemove { area: area(0) }.into(),
        ConnectomeReshapeStepAxonBundleRemove { bundles: vec![bundle] }.into(),
        ConnectomeEditLearningSwitch {
            target: LearningTarget::AxonBundle(bundle),
            is_frozen: true,
        }
        .into(),
        ConnectomeEditResetWeights {
            target: WeightsTarget::AxonBundle(bundle),
        }
        .into(),
        ConnectomeEditAreaReset { area: area(0) }.into(),
    ];
    for change in changes {
        assert_eq!(filler.take(&change), Err(S3FillingError::UnsupportedEdit));
    }
}

#[test]
fn what_changes_nothing_isnt_refused() {
    let mut both = Both::new();
    assert_eq!(both.load(add_area(plain())), Ok(()));
    let no_modulators = ConnectomeReshapeStepModulationReplace {
        modulators: vec![],
        lists: vec![],
        areas: vec![],
        mappings: vec![],
        learned_mappings: vec![],
    };
    assert_eq!(both.load(no_modulators.into()), Ok(()));
    assert_eq!(both.load(ConnectomeEditNothing.into()), Ok(()));
    assert_eq!(both.load(ConnectomeEditQueryMetrics.into()), Ok(()));
}

/// The refused area shifts the numbers of those after it
#[test]
fn the_rest_fires_as_on_burst_cpu() {
    let mut both = Both::new();
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(add_area(memory())), Err(S3FillingError::UnsupportedNeuronModel));
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(map(0, 2, fixed(), 1)), Ok(()));
    assert_eq!(both.load(map(2, 3, fixed(), 1)), Ok(()));
    let [on_cpu, on_s3] = both.fired(&[(0, 0), (2, 1), (3, 2)]);
    assert!(on_cpu.iter().skip(1).step_by(3).any(|fired| !fired.is_empty()));
    assert!(on_cpu.iter().skip(2).step_by(3).any(|fired| !fired.is_empty()));
    assert_eq!(on_cpu, on_s3);
}

/// If the leak of an area were left out, this is what would happen
#[test]
fn a_leak_changes_what_fires() {
    let is_same_with = |constant_leak: f32| {
        let mut both = Both::new();
        let on_cpu = block_on_thread(both.cpu.run_connectome_edit(add_area(leaking(constant_leak))));
        assert_eq!(both.filler.take(&add_area(plain())), Ok(()));
        both.filler.answered(&on_cpu.unwrap());
        let [on_cpu, on_s3] = both.fired(&[(0, 0)]);
        assert!(on_s3.iter().any(|fired| !fired.is_empty()));
        on_cpu == on_s3
    };
    assert!(is_same_with(0.0));
    assert!(!is_same_with(0.5));
}

/// Why they have to be refused: a brain with them fires in another way here
#[test]
fn a_modulator_changes_what_fires() {
    let is_same_without = |step: Option<(Edit, S3FillingError)>| {
        let mut both = Both::new();
        assert_eq!(both.load(add_area(plain())), Ok(()));
        assert_eq!(both.load(add_area(plain())), Ok(()));
        assert_eq!(both.load(map(0, 1, fixed(), 1)), Ok(()));
        if let Some((step, refusal)) = step {
            assert_eq!(both.load(step), Err(refusal));
        }
        let [on_cpu, on_s3] = both.fired(&[(0, 0), (1, 1)]);
        assert!(on_s3.iter().any(|fired| !fired.is_empty()));
        on_cpu == on_s3
    };
    assert!(is_same_without(None));
    assert!(!is_same_without(Some((silence(0, 0), S3FillingError::UnsupportedModulators))));
}

#[test]
fn a_mapping_says_what_is_wrong_with_its_areas() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let mut both = Both::new();
    assert_eq!(both.load(add_area(plain())), Ok(()));
    assert_eq!(both.load(add_area(memory())), Err(S3FillingError::UnsupportedNeuronModel));
    let mapping = map(1, 0, fixed(), 1);
    assert_eq!(both.asked.take(&mapping), Err(S3FillingError::RefusedCorticalArea));
    assert_eq!(both.asked.take(&map(0, 5, fixed(), 1)), Err(S3FillingError::UnknownCorticalArea));

    // Nobody said which number the first one got, so nothing can be connected to either
    assert_eq!(filler.take(&add_area(plain())), Ok(()));
    assert_eq!(filler.take(&add_area(plain())), Err(S3FillingError::UnansweredCorticalArea));
    assert_eq!(filler.take(&map(0, 0, fixed(), 1)), Err(S3FillingError::UnknownCorticalArea));
}

#[test]
fn neurons_cant_be_forced_to_fire() {
    let (mut both, forced) = (Both::new(), area(0));
    assert_eq!(both.load(add_area(plain())), Ok(()));
    let mut s3 = S3::new(both.filler.finish().unwrap(), RUN_SEED, BurstEngineIndex(0)).unwrap();
    let signal = NeuronSignal {
        neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0),
        potential: 5.0,
    };
    assert_eq!(s3.force_neurons_to_fire(forced, &[signal]), Err(NeuronIoError::NotOffered));
    s3.run_a_burst();
    s3.for_each_fired_neuron(forced, |_| panic!("fired")).unwrap();
}
