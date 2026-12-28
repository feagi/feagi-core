//! Modulators of a loaded genome, in an engine whose bursts the test runs itself, one by one, with edits in between

use super::super::modulators::LeftOut;
use crate::feagi_genome::data::genomes::file::GenomeFileKind;
use super::*;
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditEnum;

/// Clock fires every so many bursts
const PERIOD: usize = 10;
/// The first burst in which Clock fires: Gear does in burst 1, and gives it a charge of 1 per burst
const FIRST: usize = PERIOD + 1;

/// A step that the stand in connectome is told to refuse, as if it had no memory left
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    AreaRemoval,
    AreaResize,
    MappingRemoval,
    MappingAdd,
    MemoryInputRemoval,
    LearnedMappingRemoval,
    Plasticity,
    Modulators,
}

fn step_of(edit: &ConnectomeEditEnum<F>) -> Option<Refused> {
    let ConnectomeEditEnum::EditConnectomeStep(step) = edit else {
        return None;
    };
    match step {
        ConnectomeReshapeStepEnum::CorticalAreaRemove(_) => Some(Refused::AreaRemoval),
        ConnectomeReshapeStepEnum::CorticalAreaResize(_) => Some(Refused::AreaResize),
        ConnectomeReshapeStepEnum::AxonBundleRemove(_) => Some(Refused::MappingRemoval),
        ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntryAdd(_) | ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntriesAdd(_) => Some(Refused::MappingAdd),
        ConnectomeReshapeStepEnum::MemoryInputRemove(_) => Some(Refused::MemoryInputRemoval),
        ConnectomeReshapeStepEnum::LearnedMappingRemove(_) => Some(Refused::LearnedMappingRemoval),
        ConnectomeReshapeStepEnum::AxonBundlePlasticityReplace(_) => Some(Refused::Plasticity),
        ConnectomeReshapeStepEnum::ModulationReplace(_) => Some(Refused::Modulators),
        _ => None,
    }
}

/// The designer on a stand in connectome that runs a burst when it is asked nothing
struct Rig {
    designer: GenomeDesigner<F>,
    frames: AllocVisualizationReceiver<F>,
    /// Steps to refuse, one after the other: the second is looked for once the first was refused
    refusals: Sender<Vec<Refused>>,
    /// What each modulator says, after every burst
    signals: Receiver<Vec<f32>>,
    last_signals: Vec<f32>,
}

impl Rig {
    fn new(genome: GenomeStorageLite<F>) -> Self {
        let (transmitter, frames) = FeagiChannelAllocBuilder::create_channels(2);
        let mut engine = block_on_thread(<FiringEngine as BurstEngine<
            F,
            BurstEngineVisualizationFull<F, AllocVisualizationTransmitter<F>>,
        >>::init_burst_engine(
            CPURayonBurstEngineInitParameters::default(), BurstEngineIndex(0), transmitter
        ))
        .unwrap();
        let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
        let (refusals, to_refuse) = channel();
        let (send_signals, signals) = channel();
        std::thread::spawn(move || {
            let mut pending: Vec<Refused> = Vec::new(); // The next one last
            while block_on_thread(responder.async_process_next(async |request| match request {
                NeuralProcessingUnitRequest::Nothing => {
                    engine.run_burst(true).await;
                    let (_, data) = engine.get_connectome_allocator_and_connectome_data();
                    let _ = send_signals.send(data.modulation.signals().iter().map(|signal| signal.signal).collect());
                    NeuralProcessingUnitResultant::Nothing
                }
                NeuralProcessingUnitRequest::BurstRate(_) => NeuralProcessingUnitResultant::BurstRate,
                NeuralProcessingUnitRequest::VisualizationRate(_) => NeuralProcessingUnitResultant::VisualizationRate,
                NeuralProcessingUnitRequest::Pause => NeuralProcessingUnitResultant::Paused,
                NeuralProcessingUnitRequest::Resume => NeuralProcessingUnitResultant::Resumed,
                NeuralProcessingUnitRequest::ConnectomeEdit(index, edit) => {
                    pending.extend(to_refuse.try_iter().flat_map(|steps: Vec<Refused>| steps.into_iter().rev()));
                    let result = match pending.pop_if(|refused| step_of(&edit) == Some(*refused)) {
                        Some(_) => Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
                            needed_bytes: 2,
                            most_bytes: 1,
                        })),
                        None => engine.run_connectome_edit(edit).await,
                    };
                    NeuralProcessingUnitResultant::ConnectomeEdit(index, result)
                }
            }))
            .is_ok()
            {}
        });
        let mut designer = block_on_thread(GenomeDesigner::new_from_lite_or_full(GenomeStorageLiteOrFull::Lite(genome), requester)).unwrap();
        block_on_thread(designer.resume_connectome()).unwrap();
        Self {
            designer,
            frames,
            refusals,
            signals,
            last_signals: Vec::new(),
        }
    }

    /// Runs one burst, and gives the areas in which the first neuron fired
    fn burst(&mut self) -> Vec<CorticalIdentifier> {
        assert!(
            !matches!(self.designer.state, DesignerGenomeState::Paused),
            "an edit left the connectome paused"
        );
        block_on_thread(self.designer.connectome.make_request(NeuralProcessingUnitRequest::Nothing)).unwrap();
        self.last_signals = self.signals.recv().unwrap();
        let frame = self.frames.try_recv().expect("a frame after every burst");
        assert_eq!(frame.change_counter, self.designer.visualization_change_counter);
        let is_firing = |(_, (_, context)): &(&CorticalIdentifier, &(_, CorticalAreaDesignerContext<F>))| {
            let CorticalAreaVisualizationContext::DimensionalVoxelIndex(start) = &context.visualization_array_read_start_index;
            frame.bit_data.store()[start.quant_to_usize()] & 1 == 1
        };
        let mut firing: Vec<CorticalIdentifier> = self.designer.cortical_areas.iter().filter(is_firing).map(|(id, _)| *id).collect();
        firing.sort_by_key(|area| area.to_bytes());
        firing
    }

    /// Has the connectome refuse the next of the first of these steps, then the next of the second after that
    fn refuse(&self, steps: &[Refused]) {
        self.refusals.send(steps.to_vec()).unwrap();
    }

    /// What a modulator says since the last burst
    fn signal(&self, modulator: ModulatorID) -> f32 {
        self.last_signals[self.designer.modulator_places[&modulator]]
    }

    /// Runs bursts, and gives those in which the area fired, counted from the first of them
    fn fires_of(&mut self, area: CorticalIdentifier, bursts: usize) -> Vec<usize> {
        (0..bursts).filter(|_| self.burst().contains(&area)).collect()
    }
}

/// Power makes Gear fire in every burst, and that makes Clock fire every `PERIOD` bursts. Clock makes the driver of the gate fire a burst later, and Power reaches Gated only while
/// that gate is open. Power makes Held fire, unless its threshold is doubled, which a modulator does that watches Clock itself
struct Scene {
    builder: GenomeBuilder<F>,
    region: BrainRegionID,
    gear: CorticalIdentifier,
    clock: CorticalIdentifier,
    gated: CorticalIdentifier,
    held: CorticalIdentifier,
    gate_driver: CorticalIdentifier,
    gate: ModulatorID,
    hold: ModulatorID,
    /// From Power to Gated
    gated_entry: MappingEntryID,
    power: CorticalIdentifier,
}

/// How long the gate stays open
const OPEN: usize = 4;

fn area_number(number: u8) -> CorticalIdentifier {
    id::<CSTProcessingInterconnect>(number)
}

fn settings(kind: ModulatorKind, percent: f32, duration_bursts: u16, pause_bursts: u16) -> ModulatorSettings {
    ModulatorSettings::new(
        kind,
        percent,
        ModulatorStrength::Fixed,
        ModulatorTiming {
            duration_bursts,
            pause_bursts,
        },
    )
    .unwrap()
}

/// What Power gives each of its targets. It shares its output among its synapses, so they get 4/3. With one synapse more or less it is still
/// enough to fire, and too little for a doubled threshold
const FEED: f32 = 4.0;

/// Between single neurons
fn connect(builder: &mut GenomeBuilder<F>, from: CorticalIdentifier, to: CorticalIdentifier, multiplier: f32) -> MappingEntryID {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, 1]), layout([1, 1, 1]), ())
        .unwrap()
        .into_enum();
    let generator = VoxelToVoxelSynaptogenesisGenerator::<F, SMV2VMultiplierFloat32Definition>::new(
        mapper,
        VoxelToVoxelSynaptogenesisGeneratorParameters {
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
                multiplier: V2VMultiplier::new(multiplier),
            },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    let data = SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(from, to, ConnectivityRuleIdentifier::AllToAll, data, None, SynapticDelay::SHORTEST)
        .unwrap()
}

fn scene() -> Scene {
    let name = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<F>::init_void(
        name("Modulators"),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(name("Inner"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    let power = CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(());
    let power = builder
        .add_cortical_area_with_spawning_request(name("Power"), Default::default(), root, power)
        .unwrap();
    let mut add = |of: &str, number: u8, threshold: usize| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                name(of),
                Default::default(),
                region,
                area_number(number),
                one_neuron(threshold as f32),
            )
            .unwrap()
    };
    let (gear, clock, gated, held) = (add("Gear", 5, 1), add("Clock", 1, PERIOD), add("Gated", 2, 1), add("Held", 3, 1));
    let gate_driver = id::<CSTProcessingModulatorDriver>(4);
    let driver =
        CSTProcessingModulatorDriver::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
    let gate = settings(ModulatorKind::Gate, 100.0, OPEN as u16, 1);
    let gate = builder
        .add_modulator_with_own_driver(
            None,
            "Gate".to_string(),
            gate,
            gate_driver,
            name("Gate driver"),
            Default::default(),
            root,
            driver,
        )
        .unwrap();
    let hold = builder
        .add_modulator(
            None,
            "Hold".to_string(),
            settings(ModulatorKind::FiringThreshold, 100.0, 1, 0),
            Some(clock),
        )
        .unwrap();
    connect(&mut builder, power, gear, FEED);
    connect(&mut builder, gear, clock, 1.0);
    connect(&mut builder, clock, gate_driver, 1.0);
    let gated_entry = connect(&mut builder, power, gated, FEED);
    connect(&mut builder, power, held, FEED);
    builder.set_mapping_entry_modulators(power, gated, gated_entry, vec![gate]).unwrap();
    builder.set_area_modulators(held, vec![hold]).unwrap();
    // Power and the driver of the gate are outside of Inner, so every area of it is a port
    let ported = vec![gear, clock, gated, held];
    builder
        .set_region_ports(region, RegionPorts::new(ported.clone(), ported, Vec::new()))
        .unwrap();
    Scene {
        builder,
        region,
        gear,
        clock,
        gated,
        held,
        gate_driver,
        gate,
        hold,
        gated_entry,
        power,
    }
}

impl Scene {
    /// Through the bytes of a file, so that what is judged is what a file holds
    fn load(self) -> Rig {
        let bytes = GenomeStorageLiteOrFull::Lite(self.builder.export_as_storage_genome_lite())
            .to_file_bytes()
            .unwrap();
        let GenomeStorageLiteOrFull::Lite(loaded) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&bytes).unwrap() else {
            panic!("not a lite genome")
        };
        Rig::new(loaded)
    }
}

/// The bursts in which Gated fires. Clock fires from `FIRST` on, the driver a burst later, and the gate is open in the bursts after those of
/// the effect. What gets through then makes Gated fire one more burst later
fn gated_fires(bursts: usize) -> Vec<usize> {
    let is_open = |burst: &usize| *burst >= FIRST + 3 && (burst - FIRST - 3) % PERIOD < OPEN;
    (0..bursts).filter(is_open).collect()
}

#[test]
fn the_modulators_of_a_loaded_genome_act_as_worked_out_by_hand() {
    const BURSTS: usize = 60;
    let scene = scene();
    let (clock, gated, held, gate_driver) = (scene.clock, scene.gated, scene.held, scene.gate_driver);
    let mut rig = scene.load();
    let fires: Vec<Vec<CorticalIdentifier>> = (0..BURSTS).map(|_| rig.burst()).collect();
    let bursts_of = |area: CorticalIdentifier| (0..BURSTS).filter(|burst| fires[*burst].contains(&area)).collect::<Vec<_>>();
    assert_eq!(bursts_of(clock), [11, 21, 31, 41, 51]);
    // Only as stimulated, not for as long as the effect lasts
    assert_eq!(bursts_of(gate_driver), [12, 22, 32, 42, 52]);
    assert_eq!(bursts_of(gated), gated_fires(BURSTS));
    // What Clock did acts one burst later
    assert_eq!(
        bursts_of(held),
        (1..BURSTS)
            .filter(|burst| *burst <= FIRST || (burst - FIRST) % PERIOD != 1)
            .collect::<Vec<_>>()
    );
}

/// Every target of every sort is told its list, and a list that several use is sent once
#[test]
fn the_connectome_gets_every_modulator_and_every_list() {
    let mut scene = scene();
    let (builder, region) = (&mut scene.builder, scene.region);
    let memory = CSTProcessingMemory::new_default_spawning_request_for::<F, NMFeagiLegacyMemoryQuantStandard32Bit>(());
    let memory = builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Memory".to_string(), String::new()),
            Default::default(),
            region,
            memory,
        )
        .unwrap();
    builder
        .add_learned_mapping(
            memory,
            scene.gated,
            associative(3, PlasticityMode::CoFiring),
            SynapticDelay::SHORTEST,
            None,
        )
        .unwrap();
    builder.set_learned_mapping_modulators(memory, scene.gated, vec![scene.gate]).unwrap();
    let freeze = builder
        .add_modulator(None, "Freeze".to_string(), settings(ModulatorKind::MemoryFreeze, 100.0, 1, 0), None)
        .unwrap();
    builder.set_area_modulators(memory, vec![freeze]).unwrap();
    let (clock, held, gate_driver) = (scene.clock, scene.held, scene.gate_driver);
    let (gate, hold) = (scene.gate, scene.hold);
    let rig = scene.load();
    let designer = &rig.designer;
    let places = &designer.modulator_places;
    let mut ids = vec![gate, hold, freeze];
    ids.sort_by_key(|id| places[id]);
    let step = designer.modulation_step(&ids, places, LeftOut::Nothing).unwrap();
    let index = |area: CorticalIdentifier| designer.cortical_areas[&area].1.cortical_area_index;
    let placed = |id: ModulatorID| &step.modulators[places[&id]];
    assert_eq!(
        (placed(gate).driver, placed(hold).driver, placed(freeze).driver),
        (Some(index(gate_driver)), Some(index(clock)), None)
    );
    assert!(step
        .modulators
        .iter()
        .enumerate()
        .all(|(place, modulator)| modulator.previous.map(|previous| previous.quant_to_usize()) == Some(place)));
    let holds = |list: usize, id: ModulatorID| step.lists[list - 1].iter().map(|place| place.quant_to_usize()).eq([places[&id]]);
    assert_eq!(step.lists.len(), 3);
    let on = |area: CorticalIdentifier| step.areas.iter().find(|(target, _)| *target == index(area)).unwrap().1.quant_to_usize();
    assert!(step.areas.len() == 2 && holds(on(held), hold) && holds(on(memory), freeze));
    let ([(_, of_mapping)], [learned]) = (&step.mappings[..], &step.learned_mappings[..]) else {
        panic!("one of each")
    };
    assert!(holds(of_mapping.quant_to_usize(), gate) && learned.list.quant_to_usize() == of_mapping.quant_to_usize());
    assert_eq!((learned.source, learned.destination), (index(memory), index(area_number(2))));
}

mod core_signals;
mod edits;

#[test]
fn keeps_learned_forms_signals_in_flight_and_modulator_levels_are_not_in_a_file() {
    const DELAY: usize = 6;
    let name = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<F>::init_void(name("In flight"), TargetFrequency::new_from_frequency(1000.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let power = CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(());
    let power = builder.add_cortical_area_with_spawning_request(name("Power"), Default::default(), root, power).unwrap();
    let region = builder.add_brain_region(name("Inner"), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let mut add = |of: &str, number: u8| {
        builder.add_cortical_area_with_neurogenesis_and_specific_id(name(of), Default::default(), region, area_number(number), one_neuron(1.0)).unwrap()
    };
    let (near, far) = (add("Near", 1), add("Far", 2));
    let level = builder.add_modulator(None, "Level".to_string(), settings(ModulatorKind::FiringThreshold, 1.0, 1, 0), Some(near)).unwrap();
    builder.set_area_modulators(far, vec![level]).unwrap();
    connect(&mut builder, power, near, FEED);
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, 1]), layout([1, 1, 1]), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let data = SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into();
    let delay = SynapticDelay::new(u8::try_from(DELAY).unwrap()).unwrap();
    builder.add_cortical_mapping_entry_voxel_to_voxel(power, far, ConnectivityRuleIdentifier::AllToAll, data, None, delay).unwrap();
    builder.set_region_ports(region, RegionPorts::new(vec![near, far], vec![near, far], Vec::new())).unwrap();
    let mut rig = Rig::new(builder.export_as_storage_genome_lite());
    let files = |rig: &mut Rig| {
        [(GenomeFileKind::GenomePlus, false), (GenomeFileKind::Connectome, true)].map(|(kind, connectome)| {
            block_on_thread(rig.designer.to_storage_full(connectome)).unwrap().to_learned_file_bytes(kind).unwrap()
        })
    };

    // Before the first burst there is nothing under way and no level
    let before = files(&mut rig);
    const BURSTS: usize = 4;
    assert_eq!(rig.fires_of(far, BURSTS), Vec::<usize>::new(), "a delayed signal has arrived");
    assert!(rig.signal(level) != 0.0, "the modulator has no level");
    // Shown by the files being the same, byte for byte, as with nothing under way, in a brain whose stored data no burst changes
    assert!(files(&mut rig) == before, "what is under way is in a file");
    // Arrives sooner than a signal sent after the files were made can, so signals were in flight then
    let arrived = rig.fires_of(far, DELAY);
    assert!(arrived.first().is_some_and(|first| *first < DELAY - 1), "nothing was in flight: {arrived:?}");
}
