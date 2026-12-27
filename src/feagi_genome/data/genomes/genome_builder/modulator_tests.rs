//! Tests of modulators in the genome builder: every refusal, and that a refusal changes nothing

use super::tests::{add_interconnect, add_memory_area, builder_with_region, id_of, memory_generator, meta, Fiq};
use super::*;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorStrength, ModulatorTiming};
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticQuantEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;

type Legacy = NMFeagiLegacyQuantStandard32Bit;
type Generator = NeurogenesisGeneratorUniformDefault<Fiq, Legacy>;

fn settings(kind: ModulatorKind) -> ModulatorSettings {
    ModulatorSettings::new(
        kind,
        50.0,
        ModulatorStrength::Fixed,
        ModulatorTiming {
            duration_bursts: 3,
            pause_bursts: 1,
        },
    )
    .unwrap()
}

fn driver_neurogenesis(change: impl FnOnce(&mut Generator)) -> CorticalTypedStorageOrGenerator<Fiq> {
    let mut generator = <Legacy as CorticalSubTypeNM<CSTProcessingModulatorDriver>>::spawn_neurogenesis_generator::<
        Fiq,
        <CSTProcessingModulatorDriver as CorticalSubType>::NeuronLayoutDefault<Fiq>,
    >();
    change(&mut generator);
    let wrapped = <Legacy as CorticalSubTypeNM<CSTProcessingModulatorDriver>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
    CSTProcessingModulatorDriver::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(wrapped, ()).export_internal_neurogenesis()
}

struct Scene {
    builder: GenomeBuilder<Fiq>,
    region: BrainRegionID,
    from: CorticalIdentifier,
    to: CorticalIdentifier,
    watched: CorticalIdentifier,
    memory: CorticalIdentifier,
}

fn scene() -> Scene {
    let (mut builder, region) = builder_with_region();
    let [from, to, watched] = [1, 2, 3].map(|number| add_interconnect(&mut builder, region, &format!("Area {number}"), number, [1, 1, 1], [0, 0, 0]));
    let memory = add_memory_area(&mut builder, region, 4, memory_generator(8)).unwrap();
    Scene {
        builder,
        region,
        from,
        to,
        watched,
        memory,
    }
}

impl Scene {
    fn modulator(&mut self, kind: ModulatorKind, driver: Option<CorticalIdentifier>) -> ModulatorID {
        self.builder
            .add_modulator(None, format!("Modulator {}", self.builder.modulators.len()), settings(kind), driver)
            .unwrap()
    }

    fn own_driver(
        &mut self,
        number: u16,
        name: &str,
        region: BrainRegionID,
        neurogenesis: CorticalTypedStorageOrGenerator<Fiq>,
    ) -> Result<ModulatorID, GenomeBuilderError> {
        let id = id_of::<CSTProcessingModulatorDriver>(number);
        let settings = settings(ModulatorKind::Reward);
        self.builder.add_modulator_with_own_driver(
            None,
            name.to_string(),
            settings,
            id,
            meta("Driver"),
            Default::default(),
            region,
            neurogenesis,
        )
    }

    /// A mapping entry from one area to another, which learns or not
    fn connect(&mut self, from: CorticalIdentifier, to: CorticalIdentifier, learns: bool) -> Result<MappingEntryID, GenomeBuilderError> {
        let layout = || {
            NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
                1, 1, 1, 1,
            ]))
        };
        let mapper = self.builder.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll]
            .spawn_mapper(layout(), layout())
            .unwrap();
        let data = if learns {
            let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(learning(false)).unwrap();
            SMV2VPlasticQuantEnum::Float32(
                VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VPlasticFloat32Definition>::new(mapper, parameters).into_storage_or_generator_enum(),
            )
            .into()
        } else {
            SMV2VMultiplierQuantEnum::Float32(
                SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum(),
            )
            .into()
        };
        self.builder
            .add_cortical_mapping_entry_voxel_to_voxel(from, to, ConnectivityRuleIdentifier::AllToAll, data, None, SynapticDelay::SHORTEST)
    }
}

fn learning(is_associative: bool) -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 1.0,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::SHORTEST,
            constant: 1,
            ltp_multiplier: 1,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 1,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative,
        },
    }
}

#[test]
fn a_modulator_watches_any_area_or_nothing_but_not_the_driver_of_another() {
    let mut scene = scene();
    for driver in [None, Some(scene.watched), Some(scene.memory), Some(scene.watched)] {
        scene.modulator(ModulatorKind::Gate, driver);
    }
    let unknown = id_of::<CSTProcessingInterconnect>(99);
    let error = scene
        .builder
        .add_modulator(None, "New".to_string(), settings(ModulatorKind::Gate), Some(unknown))
        .unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MissingCorticalID(id) if id == unknown), "{error}");
    let root = *scene.builder.get_root_region_id();
    scene.own_driver(7, "Own", root, driver_neurogenesis(|_| {})).unwrap();
    let own = id_of::<CSTProcessingModulatorDriver>(7);
    let error = scene
        .builder
        .add_modulator(None, "New".to_string(), settings(ModulatorKind::Gate), Some(own))
        .unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::ModulatorDriverIsOfAnother(id) if id == own),
        "{error}"
    );
    let same_name = scene
        .builder
        .add_modulator(None, "Own".to_string(), settings(ModulatorKind::Gate), None)
        .unwrap_err();
    assert!(matches!(same_name, GenomeBuilderError::CollidingModulatorName(_)), "{same_name}");
    let id = *scene.builder.modulators.keys().next().unwrap();
    let same_id = scene
        .builder
        .add_modulator(Some(id), "New".to_string(), settings(ModulatorKind::Gate), None)
        .unwrap_err();
    assert!(
        matches!(same_id, GenomeBuilderError::CollidingModulatorID(same) if same == id),
        "{same_id}"
    );
    assert_eq!(scene.builder.modulators.len(), 5);
}

#[test]
fn a_driver_of_its_own_comes_only_with_its_modulator_and_has_no_timing() {
    let mut scene = scene();
    let (root, inner, areas) = (*scene.builder.get_root_region_id(), scene.region, scene.builder.cortical_areas.len());
    let refused: [(&str, fn(&mut Generator)); 4] = [
        ("a fire limit", |generator| generator.cortical_properties.consecutive_fire_count_max = 5),
        ("a pause", |generator| generator.cortical_properties.snooze_period = Period::new(1.0)),
        ("a rest", |generator| generator.cortical_properties.refractory_period = Period::new(1.0)),
        ("two neurons", |generator| {
            generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
                DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([2, 1, 1, 1]),
            );
        }),
    ];
    for (what, change) in refused {
        let error = scene.own_driver(1, "Own", root, driver_neurogenesis(change)).unwrap_err();
        assert!(matches!(error, GenomeBuilderError::ModulatorDriverNotPlain(_)), "{what}: {error}");
    }
    // By the ways for all other areas
    let id = id_of::<CSTProcessingModulatorDriver>(1);
    let error = scene
        .builder
        .add_cortical_area_with_neurogenesis_and_specific_id(meta("Alone"), Default::default(), root, id, driver_neurogenesis(|_| {}))
        .unwrap_err();
    assert!(matches!(error, GenomeBuilderError::ModulatorDriverWithoutModulator(_)), "{error}");
    let request = CSTProcessingModulatorDriver::new_default_spawning_request_for::<Fiq, Legacy>(());
    let error = scene
        .builder
        .add_cortical_area_with_spawning_request(meta("Alone"), Default::default(), root, request)
        .unwrap_err();
    assert!(matches!(error, GenomeBuilderError::ModulatorDriverWithoutModulator(_)), "{error}");
    // An area of another subtype
    let ordinary = id_of::<CSTProcessingInterconnect>(50);
    let error = scene
        .builder
        .add_modulator_with_own_driver(
            None,
            "Own".to_string(),
            settings(ModulatorKind::Gate),
            ordinary,
            meta("Driver"),
            Default::default(),
            root,
            driver_neurogenesis(|_| {}),
        )
        .unwrap_err();
    assert!(matches!(error, GenomeBuilderError::NotAModulatorDriver(_)), "{error}");
    assert_eq!(
        (scene.builder.modulators.len(), scene.builder.cortical_areas.len()),
        (0, areas),
        "nothing of a refused one stays"
    );
    // The root region and an inner one
    scene.own_driver(1, "In the root region", root, driver_neurogenesis(|_| {})).unwrap();
    scene.own_driver(2, "In an inner region", inner, driver_neurogenesis(|_| {})).unwrap();
}

#[test]
fn a_list_holds_known_modulators_once_that_act_on_what_lists_them() {
    let mut scene = scene();
    let entry = scene.connect(scene.from, scene.to, false).unwrap();
    let (from, to, memory) = (scene.from, scene.to, scene.memory);
    let advanced = scene
        .builder
        .add_cortical_area_with_spawning_request(
            meta("Advanced"),
            Default::default(),
            scene.region,
            CSTProcessingInterconnect::new_default_spawning_request_for::<Fiq, crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit>(()),
        )
        .unwrap();
    scene
        .builder
        .add_learned_mapping(memory, to, learning(true), SynapticDelay::SHORTEST, None)
        .unwrap();
    let kinds = [
        ModulatorKind::FiringThreshold,
        ModulatorKind::Leak,
        ModulatorKind::ConstantLeak,
        ModulatorKind::FiringProbability,
        ModulatorKind::TransmissionGain,
        ModulatorKind::Gate,
        ModulatorKind::Reward,
        ModulatorKind::LearningRate,
        ModulatorKind::MemoryFormation,
        ModulatorKind::MemoryFreeze,
    ];
    for (number, kind) in kinds.into_iter().enumerate() {
        let id = scene.modulator(kind, None);
        let builder = &mut scene.builder;
        let taken = [
            builder.set_area_modulators(from, vec![id]).is_ok(),
            builder.set_area_modulators(advanced, vec![id]).is_ok(),
            builder.set_mapping_entry_modulators(from, to, entry, vec![id]).is_ok(),
            builder.set_learned_mapping_modulators(memory, to, vec![id]).is_ok(),
            builder.set_area_modulators(memory, vec![id]).is_ok(),
        ];
        let on = |first: usize, last: usize| (first..=last).contains(&number);
        assert_eq!(taken, [on(0, 3), false, on(4, 7), on(4, 7), on(8, 9)], "{kind:?}");
    }
    let (gate, gain) = (
        scene.modulator(ModulatorKind::Gate, None),
        scene.modulator(ModulatorKind::TransmissionGain, None),
    );
    let unknown = ModulatorID::new_random();
    scene.builder.set_mapping_entry_modulators(from, to, entry, vec![gain, gate]).unwrap();
    for (list, expected) in [
        (vec![gate, unknown], ModulatorListError::Unknown(unknown)),
        (vec![gate, gain, gate], ModulatorListError::ListedTwice(gate)),
    ] {
        let error = scene.builder.set_mapping_entry_modulators(from, to, entry, list).unwrap_err();
        assert!(
            matches!(error, GenomeBuilderError::ModulatorListRefused(error) if error == expected),
            "{error}"
        );
    }
    let kept = scene.builder.mappings_voxel_to_voxel.values().next().unwrap().get_mappings()[&entry]
        .modulators()
        .to_vec();
    assert_eq!(kept, [gain, gate], "a refusal changes nothing, and the order stays");
    // Things that are not there
    let error = scene.builder.set_mapping_entry_modulators(to, from, entry, vec![gate]).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MissingMappingEntry(_)), "{error}");
    let error = scene.builder.set_learned_mapping_modulators(memory, from, vec![gate]).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MissingLearnedMapping(..)), "{error}");
    let error = scene
        .builder
        .set_area_modulators(id_of::<CSTProcessingInterconnect>(99), vec![])
        .unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MissingCorticalID(_)), "{error}");
}

/// A brain could learn to reward itself. Whichever of the two comes last is refused
#[test]
fn nothing_that_learns_ends_at_the_area_that_gives_the_reward_of_something_that_learns() {
    let refused = |result: Result<(), GenomeBuilderError>, area| {
        let error = result.unwrap_err();
        assert!(matches!(error, GenomeBuilderError::LearningIntoRewardDriver(id) if id == area), "{error}");
    };
    // The list last
    let mut scene = scene();
    let (from, to, watched, memory) = (scene.from, scene.to, scene.watched, scene.memory);
    let (learns, plain) = (scene.connect(from, to, true).unwrap(), scene.connect(from, to, false).unwrap());
    let into_driver = scene.connect(from, watched, true).unwrap();
    let (reward, rate) = (
        scene.modulator(ModulatorKind::Reward, Some(watched)),
        scene.modulator(ModulatorKind::LearningRate, Some(watched)),
    );
    refused(scene.builder.set_mapping_entry_modulators(from, to, learns, vec![rate, reward]), watched);
    refused(
        scene.builder.set_mapping_entry_modulators(from, watched, into_driver, vec![reward]),
        watched,
    );
    scene.builder.set_mapping_entry_modulators(from, to, plain, vec![reward]).unwrap();
    scene.builder.set_mapping_entry_modulators(from, to, learns, vec![rate]).unwrap();
    scene
        .builder
        .add_learned_mapping(memory, to, learning(true), SynapticDelay::SHORTEST, None)
        .unwrap();
    refused(scene.builder.set_learned_mapping_modulators(memory, to, vec![reward]), watched);

    // The connection last
    let mut scene = self::scene();
    let learns = scene.connect(from, to, true).unwrap();
    let reward = scene.modulator(ModulatorKind::Reward, Some(watched));
    scene.builder.set_mapping_entry_modulators(from, to, learns, vec![reward]).unwrap();
    refused(scene.connect(from, watched, true).map(|_| ()), watched);
    refused(
        scene
            .builder
            .add_learned_mapping(memory, watched, learning(true), SynapticDelay::SHORTEST, None),
        watched,
    );
    scene.connect(from, watched, false).unwrap();
}
