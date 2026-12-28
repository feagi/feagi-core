//! A real burst engine behind a real genome manager, for tests that edit cortical areas through requests. The engine reports how many neurons
//! and synapses it holds, which must be what the genome says
#![allow(dead_code)] // Not every test file uses everything

use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use super::FIQ;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{plastic_generator_parameters, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronSignal};
use crate::feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use crate::feagi_connectome::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::UnitAreasResponder;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

type InnerEngine = CPURayonBurstEngine<FIQ, ()>;
type Worker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;

/// How long a test waits for a condition before it gives up. Only reached if something is broken
pub const WAIT_LIMIT: Duration = Duration::from_secs(60);

pub struct CountingEngineParameters {
    /// How many neurons and synapses it holds, sent after a burst when they changed
    pub counts: Sender<(usize, usize)>,
    /// One for every step that changes the connectome that reaches the engine
    pub steps: Sender<()>,
    /// For every edit of the properties of an area
    pub property_edits: Sender<()>,
    /// For every burst, if any synapse learns: how many there are, and a checksum of every weight and trace before the burst and after it
    pub weights: Sender<WeightsOfBurst>,
    /// Has the engine run only the bursts it is told to. None for a brain that bursts on its own
    pub script: Option<Script>,
}

/// Bursts that run when a test says so, each with another pattern in one area. The engine answers edits and queries also while it is held
pub struct Script {
    /// How many bursts to run now
    pub bursts: Receiver<usize>,
    /// Sent when they are done
    pub done: Sender<()>,
    /// Its index in the engine
    pub area: usize,
    pub neurons: usize,
    /// Once a number is sent, so many bursts run just before every edit of the engine that stops no bursting, so between any two queries
    /// of one reply. A new number replaces it. `done` is not sent for them
    pub between_queries: Option<Receiver<usize>>,
}

impl Script {
    /// The neurons that fire: all but some of the first 16, which tell this burst from others
    fn pattern(&self, number: usize) -> Vec<NeuronSignal<FIQ>> {
        let fires = |neuron: &usize| *neuron >= 16 || number >> neuron & 1 == 1;
        (0..self.neurons).filter(fires).map(|neuron| NeuronSignal { neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron), potential: 100.0 }).collect()
    }
}

/// The learned weights and traces around one burst, as how many synapses learn and checksums of their bits
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightsOfBurst {
    pub synapses: usize,
    pub before: u64,
    pub after: u64,
    /// How many steps that change the connectome the engine had run when the burst started. Tells the bursts before an edit from those
    /// after it, however long the edit took to arrive
    pub steps_run: usize,
}

/// FNV-1a over the bits of every weight and trace of the synapses that learn
fn learned_checksum(data: &<InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeData) -> (usize, u64) {
    let store = data.synapse_model_data.voxel_plastic_float_32.store();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for element in store.iter() {
        for bits in [element.internal.weight.to_bits(), element.internal.trace.to_bits()] {
            hash = (hash ^ u64::from(bits)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    (store.len(), hash)
}

/// The real engine, which reports what it holds
pub struct CountingEngine {
    inner: InnerEngine,
    parameters: CountingEngineParameters,
    last_counts: (usize, usize),
    steps_run: usize,
    /// Bursts of the script still to run
    bursts_left: usize,
    /// Bursts that run before every query
    between: usize,
    is_between: bool,
}

impl BurstEngineNeuronIo<FIQ> for CountingEngine {}

impl BurstEngine<FIQ, ()> for CountingEngine {
    type InitParameters = CountingEngineParameters;
    type InitError = CPURayonBurstEngineInitError;
    type ConnectomeData = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeData;
    type ConnectomeAllocator = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeAllocator;

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualization_transmitter: ()) -> Result<Self, Self::InitError> {
        let inner = <InnerEngine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), engine_index, visualization_transmitter).await?;
        Ok(Self { inner, parameters, last_counts: (usize::MAX, usize::MAX), steps_run: 0, bursts_left: 0, between: 0, is_between: false })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        self.inner.get_connectome_allocator_and_connectome_data()
    }

    async fn run_connectome_edit(&mut self, edit: ConnectomeEditEnum<FIQ>) -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {
        if matches!(edit, ConnectomeEditEnum::CorticalAreaProperties(_)) {
            let _ = self.parameters.property_edits.send(());
        }
        if matches!(edit, ConnectomeEditEnum::EditConnectomeStep(_)) {
            let _ = self.parameters.steps.send(());
            self.steps_run += 1;
        }
        // What the genome manager asks for on its own would run bursts at any time
        let is_own_look = matches!(edit, ConnectomeEditEnum::QueryMetrics(_) | ConnectomeEditEnum::QueryLearnedSynapseCounts(_) | ConnectomeEditEnum::QueryLearnedMapping(_));
        if !edit.pauses_bursting() && !is_own_look {
            let between = self.parameters.script.as_ref().and_then(|script| script.between_queries.as_ref());
            if let Some(number) = between.and_then(|between| between.try_iter().last()) {
                self.between = number;
            }
            if self.between > 0 {
                (self.bursts_left, self.is_between) = (self.between, true);
                while self.bursts_left > 0 {
                    self.run_burst(false).await;
                }
                self.is_between = false;
            }
        }
        self.inner.run_connectome_edit(edit).await
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        if let Some(script) = &self.parameters.script {
            if self.bursts_left == 0 {
                self.bursts_left = script.bursts.try_recv().unwrap_or(0);
            }
            if self.bursts_left == 0 {
                return;
            }
            self.inner.force_neurons_to_fire(EngineCorticalIndex::quant_from_usize_unchecked(script.area), &script.pattern(self.bursts_left)).unwrap();
        }
        let (synapses, before) = learned_checksum(self.inner.get_connectome_allocator_and_connectome_data().1);
        self.inner.run_burst(send_visualization).await;
        let (_, data) = self.inner.get_connectome_allocator_and_connectome_data();
        if synapses > 0 {
            let (after_synapses, after) = learned_checksum(data);
            let _ = self.parameters.weights.send(WeightsOfBurst { synapses: after_synapses, before, after, steps_run: self.steps_run });
        }
        let counts = (data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(), data.phase_5_synapse_dynamics.synapses.len());
        if counts != self.last_counts {
            self.last_counts = counts;
            let _ = self.parameters.counts.send(counts);
        }
        if let Some(script) = &self.parameters.script {
            self.bursts_left -= 1;
            if self.bursts_left == 0 && !self.is_between {
                let _ = script.done.send(());
            }
        }
    }
}

pub fn layout(dimensions: [usize; 3]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([dimensions[0], dimensions[1], dimensions[2], 1]))
}

pub fn id<CST: CorticalSubType>(number: u8, other: u8) -> CorticalIdentifier {
    CorticalIdentifier::try_new_id_from_bytes::<CST>([number, other, 3, 4, 5, number ^ other]).unwrap()
}

/// What a genome of the tests holds, as the ids and sizes the tests refer to
pub struct Layout {
    pub root: BrainRegionID,
    pub region: BrainRegionID,
    pub power: CorticalIdentifier,
    /// With their dimensions
    pub areas: Vec<(CorticalIdentifier, [usize; 3])>,
}

/// A power area, `number_areas` areas of varying small sizes in an inner region, and `number_mappings` all to all mappings between them
/// that the generator `next` picks, onto themselves too
pub fn genome(number_areas: usize, number_mappings: usize, next: impl FnMut(usize) -> usize) -> (GenomeStorageLiteOrFull<FIQ>, Layout) {
    genome_with_learning(number_areas, number_mappings, next, None)
}

/// [`genome`], with a mapping that learns as well between the areas with these numbers, if given
pub fn genome_with_learning(
    number_areas: usize,
    number_mappings: usize,
    next: impl FnMut(usize) -> usize,
    learning: Option<(usize, usize, SMV2VPlasticDataAxonBundleProperties)>,
) -> (GenomeStorageLiteOrFull<FIQ>, Layout) {
    let (builder, layout) = builder_with_learning(number_areas, number_mappings, next, learning);
    (GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()), layout)
}

/// [`genome_with_learning`], before it is exported, so that a test can add to it
pub fn builder_with_learning(
    number_areas: usize,
    number_mappings: usize,
    mut next: impl FnMut(usize) -> usize,
    learning: Option<(usize, usize, SMV2VPlasticDataAxonBundleProperties)>,
) -> (GenomeBuilder<FIQ>, Layout) {
    let mut builder = GenomeBuilder::<FIQ>::init_void(
        GenomeObjectMetadata::new("Test genome".to_string(), String::new()),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let power = builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Power".to_string(), String::new()),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    let mut areas = Vec::new();
    for number in 0..number_areas {
        let dimensions = [1 + next(4), 1 + next(4), 1 + next(3)];
        let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
            FIQ,
            <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
        >();
        generator.neuron_layout = layout(dimensions);
        let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator);
        let area = builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                GenomeObjectMetadata::new(format!("Area {number}"), String::new()),
                Default::default(),
                region,
                id::<CSTProcessingInterconnect>(number as u8, 0),
                CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ()).export_internal_neurogenesis(),
            )
            .unwrap();
        areas.push((area, dimensions));
    }
    // Power feeds the first, so that something fires
    let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<FIQ>::default_neuron_layout();
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(power_layout, layout(areas[0].1), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(power, areas[0].0, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
        .unwrap();
    let mut mapped: Vec<(usize, usize)> = Vec::new();
    while mapped.len() < number_mappings {
        let (from, to) = (next(number_areas), next(number_areas));
        if mapped.contains(&(from, to)) {
            continue;
        }
        mapped.push((from, to));
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(areas[from].1), layout(areas[to].1), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(areas[from].0, areas[to].0, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
            .unwrap();
    }
    if let Some((from, to, properties)) = learning {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(areas[from].1), layout(areas[to].1), ()).unwrap().into_enum();
        let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap();
        let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VPlasticFloat32Definition>::new(mapper, parameters);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(areas[from].0, areas[to].0, ConnectivityRuleIdentifier::AllToAll, SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
            .unwrap();
    }
    // Power is outside of the region, so every area in it is a port, for the edits that connect them across its edge
    let ported: Vec<CorticalIdentifier> = areas.iter().map(|(area, _)| *area).collect();
    builder.set_region_ports(region, RegionPorts::new(ported.clone(), ported, Vec::new())).unwrap();
    (builder, Layout { root, region, power, areas })
}

pub struct RealBrain {
    processor: Worker,
    genome_manager: Worker,
    pub requesters: GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>,
    counts: Receiver<(usize, usize)>,
    last_counts: (usize, usize),
    steps: Receiver<()>,
    property_edits: Receiver<()>,
    /// All steps that [`Self::steps_sent`] has counted so far
    steps_counted: usize,
    weights: Receiver<WeightsOfBurst>,
}

impl RealBrain {
    pub fn start(genome: GenomeStorageLiteOrFull<FIQ>) -> Self {
        Self::start_with(genome, None)
    }

    pub fn start_with(genome: GenomeStorageLiteOrFull<FIQ>, script: Option<Script>) -> Self {
        Self::start_built(genome, script, None)
    }

    /// [`Self::start`], with a genome manager that also finds the areas of units
    pub fn start_with_unit_areas(genome: GenomeStorageLiteOrFull<FIQ>, unit_areas: UnitAreasResponder<FIQ>) -> Self {
        Self::start_built(genome, None, Some(unit_areas))
    }

    fn start_built(genome: GenomeStorageLiteOrFull<FIQ>, script: Option<Script>, unit_areas: Option<UnitAreasResponder<FIQ>>) -> Self {
        let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
        let (counts_sender, counts) = channel();
        let (steps_sender, steps) = channel();
        let (property_edits_sender, property_edits) = channel();
        let (weights_sender, weights) = channel();
        let builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), CountingEngine> {
            initial_target_frequency: frequency,
            initial_visualization_frequency: frequency,
            engine_init_parameters: CountingEngineParameters { counts: counts_sender, steps: steps_sender, property_edits: property_edits_sender, weights: weights_sender, script },
            neuron_io: None,
        };
        let (_visualization, (connectome_requester, connectome_responder)) = builder.spawn_related_channel_pairs();
        let (processor, ()) = builder.build_worker(&FeagiStdThreadSpawner, ((), connectome_responder)).unwrap();
        let mut genome_builder = GenomeManagerWorkerBuilder::with_genome(genome);
        if let Some(unit_areas) = unit_areas {
            genome_builder = genome_builder.with_unit_areas(unit_areas);
        }
        let (requesters, responders) = genome_builder.spawn_related_channel_pairs();
        let (genome_manager, ()) = genome_builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
        Self { processor, genome_manager, requesters, counts, last_counts: (0, 0), steps, property_edits, steps_counted: 0, weights }
    }

    pub fn stop(mut self) {
        block_on_thread(self.genome_manager.stop()).unwrap();
        self.genome_manager.join().unwrap();
        block_on_thread(self.processor.stop()).unwrap();
        self.processor.join().unwrap();
    }

    pub fn burst_count(&mut self) -> u64 {
        let request = BurstEngineRequests::ReadBurstCounter(ReadBurstCounterFeagiRequestMessage {});
        let BurstEngineResponses::ReadBurstCounter(Ok(response)) = block_on_thread(self.requesters.burst_engine.make_request(request)).unwrap() else { panic!("not read") };
        response.burst_count
    }

    pub fn is_paused(&mut self) -> bool {
        let request = BurstEngineRequests::ReadConfig(ReadConfigFeagiRequestMessage {});
        let BurstEngineResponses::ReadConfig(Ok(config)) = block_on_thread(self.requesters.burst_engine.make_request(request)).unwrap() else { panic!("not read") };
        config.is_paused
    }

    /// Whether the engine runs bursts, within a time
    pub fn is_bursting(&mut self) -> bool {
        let before = self.burst_count();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if self.burst_count() > before + 2 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }

    /// What the engine holds, once it burst after the last edit
    pub fn engine_counts(&mut self) -> (usize, usize) {
        assert!(self.is_bursting(), "the engine does not burst");
        while let Ok(counts) = self.counts.try_recv() {
            self.last_counts = counts;
        }
        self.last_counts
    }

    /// How many steps that change the connectome reached the engine since this was last asked
    pub fn property_edits_sent(&mut self) -> usize {
        self.property_edits.try_iter().count()
    }

    pub fn steps_sent(&mut self) -> usize {
        let mut steps = 0;
        while self.steps.try_recv().is_ok() {
            steps += 1;
        }
        self.steps_counted += steps;
        steps
    }

    /// The weights of every burst since this was last asked
    pub fn weights_since_last_asked(&mut self) -> Vec<WeightsOfBurst> {
        let mut bursts = Vec::new();
        while let Ok(burst) = self.weights.try_recv() {
            bursts.push(burst);
        }
        bursts
    }

    /// Waits until at least `count` bursts with learning synapses went by, and gives the weights of them all
    pub fn weights_of_next_bursts(&mut self, count: usize) -> Vec<WeightsOfBurst> {
        let start = Instant::now();
        let mut bursts = Vec::new();
        while bursts.len() < count {
            assert!(start.elapsed() < WAIT_LIMIT, "no learning bursts: {} of {count}", bursts.len());
            bursts.extend(self.weights_since_last_asked());
            std::thread::sleep(Duration::from_millis(1));
        }
        bursts
    }

    /// Waits for `count` learning bursts after the last counted step; returns weights since last asked and where the step counts from.
    pub fn weights_around_last_step(&mut self, count: usize) -> (Vec<WeightsOfBurst>, usize) {
        let start = Instant::now();
        let mut bursts = Vec::new();
        loop {
            bursts.extend(self.weights_since_last_asked());
            let first_after = bursts.iter().position(|burst| burst.steps_run >= self.steps_counted).unwrap_or(bursts.len());
            if bursts.len() - first_after >= count {
                return (bursts, first_after);
            }
            assert!(start.elapsed() < WAIT_LIMIT, "no learning bursts after the step: {} of {count}", bursts.len() - first_after);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The area geometry as JSON, by base 64 ID
    pub fn geometry(&mut self) -> serde_json::Value {
        let request = CorticalAreaRequests::ReadCorticalAreaGeometry(ReadCorticalAreaGeometryFeagiRequestMessage {});
        let CorticalAreaResponses::ReadCorticalAreaGeometry(Ok(geometry)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("geometry could not be read") };
        serde_json::to_value(&geometry).unwrap()
    }

    pub fn mapping_pairs(&mut self) -> Vec<[String; 2]> {
        let request = CorticalMappingRequests::ReadMappingList(ReadMappingListFeagiRequestMessage {});
        let CorticalMappingResponses::ReadMappingList(Ok(list)) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("mappings could not be read") };
        let mut pairs: Vec<[String; 2]> = list.mappings.iter().map(|[from, to]| [from.as_str().to_string(), to.as_str().to_string()]).collect();
        pairs.sort();
        pairs
    }

    /// The rules of the mapping between two areas, as the read call gives them
    pub fn mapping_rules(&mut self, from: &str, to: &str) -> Vec<serde_json::Value> {
        let request = CorticalMappingRequests::CreateMappingProperties(CreateMappingPropertiesFeagiRequestMessage {
            src_cortical_area: from.parse::<CorticalIdentifierBase64>().unwrap(),
            dst_cortical_area: to.parse::<CorticalIdentifierBase64>().unwrap(),
        });
        let CorticalMappingResponses::CreateMappingProperties(Ok(reply)) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("rules could not be read") };
        reply.rules.iter().map(|rule| serde_json::to_value(rule).unwrap()).collect()
    }

    /// The properties of an area, by its base 64 ID, as the read call gives them
    pub fn area_properties(&mut self, id: &str) -> serde_json::Value {
        let area = CorticalAreaIdOnly { cortical_id: id.parse::<CorticalIdentifierBase64>().unwrap() };
        let request = CorticalAreaRequests::CreateCorticalAreaProperties(CreateCorticalAreaPropertiesFeagiRequestMessage { area });
        let CorticalAreaResponses::CreateCorticalAreaProperties(Ok(reply)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("properties could not be read") };
        serde_json::to_value(&reply).unwrap()
    }

    /// What an edit of the area accepts, or of any area if none is given, as the read call gives it
    pub fn parameter_schema(&mut self, id: Option<&str>) -> Result<serde_json::Value, serde_json::Value> {
        let cortical_id = id.map(|id| id.parse::<CorticalIdentifierBase64>().unwrap());
        let request = CorticalAreaRequests::ReadParameterSchema(ReadParameterSchemaFeagiRequestMessage { cortical_id });
        let CorticalAreaResponses::ReadParameterSchema(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// The fields of a connection rule, by name, as the read call gives them
    pub fn rule_schema(&mut self) -> serde_json::Value {
        let request = CorticalMappingRequests::ReadRuleSchema(ReadRuleSchemaFeagiRequestMessage {});
        let CorticalMappingResponses::ReadRuleSchema(Ok(reply)) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("the schema could not be read") };
        serde_json::to_value(&reply).unwrap()["fields"].clone()
    }

    pub fn region_areas(&mut self, region: &BrainRegionID) -> Vec<String> {
        let request = RegionRequests::ReadRegion(ReadRegionFeagiRequestMessage { region_id: region.to_uuid_string() });
        let RegionResponses::ReadRegion(Ok(region)) = block_on_thread(self.requesters.region.make_request(request)).unwrap() else { panic!("region could not be read") };
        let mut areas = region.areas.clone();
        areas.sort();
        areas
    }

    /// Makes a member area an input port of its region. The ports the region has stay
    pub fn mark_input_port(&mut self, region: &BrainRegionID, area: &str) {
        let region_id = region.to_uuid_string();
        let request = RegionRequests::ReadRegionsMembers(ReadRegionsMembersFeagiRequestMessage {});
        let RegionResponses::ReadRegionsMembers(Ok(reply)) = block_on_thread(self.requesters.region.make_request(request)).unwrap() else { panic!("regions could not be read") };
        let mut inputs = reply.regions[&region_id].designated_inputs.clone();
        inputs.push(area.to_string());
        let edit = serde_json::from_value(serde_json::json!({"region_id": region_id, "designated_inputs": inputs})).unwrap();
        let request = RegionRequests::EditRegion(EditRegionFeagiRequestMessage { edit });
        let RegionResponses::EditRegion(Ok(_)) = block_on_thread(self.requesters.region.make_request(request)).unwrap() else { panic!("the port could not be marked") };
    }

    /// Where each area starts in the visualization, by base 64 ID, and the change counter
    pub fn visualization(&mut self) -> (u16, HashMap<String, u64>) {
        let request = CorticalAreaRequests::ReadVisualizationContext(ReadVisualizationContextFeagiRequestMessage {});
        let CorticalAreaResponses::ReadVisualizationContext(Ok(context)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("not read") };
        (context.change_counter, context.read_start_byte_indexes.iter().map(|(id, start)| (id.as_str().to_string(), *start)).collect())
    }

    /// Everything that can be read of the genome, as text, in an order that does not depend on the maps
    pub fn dump(&mut self, regions: &[BrainRegionID]) -> String {
        let geometry = self.geometry();
        let mut areas: Vec<String> = geometry.as_object().unwrap().iter().map(|(id, area)| format!("{id} {area}")).collect();
        areas.sort();
        let (counter, starts) = self.visualization();
        let mut starts: Vec<_> = starts.into_iter().collect();
        starts.sort();
        let in_regions: Vec<Vec<String>> = regions.iter().map(|region| self.region_areas(region)).collect();
        format!("{areas:?}\n{:?}\n{in_regions:?}\n{counter} {starts:?}", self.mapping_pairs())
    }

    /// What the genome says the engine holds: neurons and synapses, found by the geometry and the mapping pairs, each of which is all to all
    pub fn genome_counts(&mut self) -> (usize, usize) {
        let geometry = self.geometry();
        let pairs = self.mapping_pairs();
        let rule_counts: Vec<usize> = pairs.iter().map(|[from, to]| self.mapping_rules(from, to).len()).collect();
        let size = |id: &str| -> usize { geometry[id]["cortical_dimensions"].as_array().unwrap().iter().map(|side| side.as_u64().unwrap() as usize).product() };
        let neurons = geometry.as_object().unwrap().keys().map(|id| size(id)).sum();
        // Every rule of a pair is all to all
        let synapses = pairs.iter().zip(&rule_counts).map(|([from, to], rules)| rules * size(from) * size(to)).sum();
        (neurons, synapses)
    }

    pub fn check_counts(&mut self) {
        let genome = self.genome_counts();
        assert_eq!(self.engine_counts(), genome, "neurons and synapses of the engine and of the genome");
    }
}

/// The calls, answered as JSON: what the reply holds, or the name of the error
impl RealBrain {
    pub fn create(&mut self, region: &BrainRegionID, dimensions: [u32; 3], sub_group: Option<&str>) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalAreaRequests::CreateCustomCorticalArea(CreateCustomCorticalAreaFeagiRequestMessage {
            cortical_name: "Created".to_string(),
            cortical_dimensions: dimensions,
            coordinates_3d: [1, 2, 3],
            coordinates_2d: None,
            brain_region_id: region.to_uuid_string(),
            cortical_sub_group: None,
            sub_group_id: sub_group.map(str::to_string),
            cortical_group: Some("CUSTOM".to_string()),
            psp_uniform_distribution: None,
            neuron_psp_uniform_distribution: None,
        });
        let CorticalAreaResponses::CreateCustomCorticalArea(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// `changes` are the keys of the body of the call, without the ID
    pub fn edit(&mut self, id: &str, changes: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
        let mut body = changes;
        body["cortical_id"] = serde_json::Value::String(id.to_string());
        let edit = serde_json::from_value(body).unwrap();
        let request = CorticalAreaRequests::EditCorticalArea(EditCorticalAreaFeagiRequestMessage { edit });
        let CorticalAreaResponses::EditCorticalArea(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// `body` is the body of the call
    pub fn edit_multi(&mut self, body: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
        let edit = serde_json::from_value(body).unwrap();
        let request = CorticalAreaRequests::EditMultiCorticalArea(EditMultiCorticalAreaFeagiRequestMessage { edit });
        let CorticalAreaResponses::EditMultiCorticalArea(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// Moves areas to groups, with the list of moves as JSON
    pub fn move_groups(&mut self, moves: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalAreaRequests::CreateMoveGroups(CreateMoveGroupsFeagiRequestMessage {
            moves: serde_json::from_value(moves).unwrap(),
            requester_agent_id: None,
        });
        let CorticalAreaResponses::CreateMoveGroups(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    pub fn delete(&mut self, id: &str) -> Result<serde_json::Value, serde_json::Value> {
        let cortical_id = id.parse::<CorticalIdentifierBase64>().unwrap();
        let request = CorticalAreaRequests::DeleteCorticalArea(DeleteCorticalAreaFeagiRequestMessage { cortical_id });
        let CorticalAreaResponses::DeleteCorticalArea(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    pub fn delete_many(&mut self, ids: &[&str]) -> Result<serde_json::Value, serde_json::Value> {
        let cortical_ids = ids.iter().map(|id| id.parse::<CorticalIdentifierBase64>().unwrap()).collect();
        let request = CorticalAreaRequests::DeleteMultiCorticalArea(DeleteMultiCorticalAreaFeagiRequestMessage { cortical_ids });
        let CorticalAreaResponses::DeleteMultiCorticalArea(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }
}

impl RealBrain {
    /// Makes the areas of a sensor or motor unit. [`unit_message`] makes a `message`
    pub fn create_unit(&mut self, message: CreateCorticalAreaFeagiRequestMessage) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalAreaRequests::CreateCorticalArea(message);
        let CorticalAreaResponses::CreateCorticalArea(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// The IDs of the sensor and of the motor areas
    pub fn unit_area_ids(&mut self) -> [Vec<String>; 2] {
        let request = CorticalAreaRequests::ReadIpu(ReadIpuFeagiRequestMessage {});
        let CorticalAreaResponses::ReadIpu(Ok(sensors)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("not read") };
        let request = CorticalAreaRequests::ReadOpu(ReadOpuFeagiRequestMessage {});
        let CorticalAreaResponses::ReadOpu(Ok(motors)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("not read") };
        [sensors.cortical_ids, motors.cortical_ids].map(|ids| {
            let mut ids: Vec<String> = ids.iter().map(|id| id.as_str().to_string()).collect();
            ids.sort();
            ids
        })
    }

    /// The types of sensor units and of motor units
    pub fn unit_types(&mut self) -> [serde_json::Value; 2] {
        let request = CorticalAreaRequests::ReadIpuTypes(ReadIpuTypesFeagiRequestMessage {});
        let CorticalAreaResponses::ReadIpuTypes(Ok(sensors)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("not read") };
        let request = CorticalAreaRequests::ReadOpuTypes(ReadOpuTypesFeagiRequestMessage {});
        let CorticalAreaResponses::ReadOpuTypes(Ok(motors)) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("not read") };
        [serde_json::to_value(sensors).unwrap(), serde_json::to_value(motors).unwrap()]
    }

    /// Every unit there can be, with the codings of its areas
    pub fn templates(&mut self) -> serde_json::Value {
        let request = GenomeRequests::ReadCorticalTemplate(ReadCorticalTemplateFeagiRequestMessage {});
        let GenomeResponses::ReadCorticalTemplate(Ok(templates)) = block_on_thread(self.requesters.genome.make_request(request)).unwrap() else { panic!("not read") };
        serde_json::to_value(templates).unwrap()
    }
}

impl RealBrain {
    /// Deletes the mapping between two areas, by their base 64 IDs
    pub fn delete_mapping(&mut self, from: &str, to: &str) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalMappingRequests::DeleteMapping(DeleteMappingFeagiRequestMessage {
            src_cortical_area: from.parse::<CorticalIdentifierBase64>().unwrap(),
            dst_cortical_area: to.parse::<CorticalIdentifierBase64>().unwrap(),
        });
        let CorticalMappingResponses::DeleteMapping(result) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }
}

impl RealBrain {
    /// Replaces the rules of the mapping between two areas, by their base 64 IDs. `rules` is the list of rules of the body of the call
    pub fn edit_mapping_properties(&mut self, from: &str, to: &str, rules: serde_json::Value) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalMappingRequests::EditMappingProperties(EditMappingPropertiesFeagiRequestMessage {
            src_cortical_area: from.parse::<CorticalIdentifierBase64>().unwrap(),
            dst_cortical_area: to.parse::<CorticalIdentifierBase64>().unwrap(),
            mapping_string: serde_json::from_value(rules).unwrap(),
        });
        let CorticalMappingResponses::EditMappingProperties(result) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }
}

impl RealBrain {
    /// [`Self::edit_mapping_properties`] with the rules as JSON text, as they arrive from Brain Visualizer
    pub fn edit_mapping_properties_text(&mut self, from: &str, to: &str, rules_text: &str) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalMappingRequests::EditMappingProperties(EditMappingPropertiesFeagiRequestMessage {
            src_cortical_area: from.parse::<CorticalIdentifierBase64>().unwrap(),
            dst_cortical_area: to.parse::<CorticalIdentifierBase64>().unwrap(),
            mapping_string: serde_json::from_str(rules_text).unwrap(),
        });
        let CorticalMappingResponses::EditMappingProperties(result) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }
}

impl RealBrain {
    /// Stops or starts the learning of a memory area, by its base 64 ID
    pub fn freeze_area(&mut self, id: &str, frozen: bool) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalAreaRequests::EditLearningFrozen(EditLearningFrozenFeagiRequestMessage { cortical_area: id.parse().unwrap(), frozen });
        let CorticalAreaResponses::EditLearningFrozen(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// Stops or starts the learning of the mapping between two areas
    pub fn freeze_mapping(&mut self, from: &str, to: &str, frozen: bool) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalMappingRequests::EditPlasticityFrozen(EditPlasticityFrozenFeagiRequestMessage {
            src_cortical_area: from.parse().unwrap(),
            dst_cortical_area: to.parse().unwrap(),
            frozen,
        });
        let CorticalMappingResponses::EditPlasticityFrozen(result) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// `frozen` of the mapping between two areas: null if there is none
    pub fn is_mapping_frozen(&mut self, from: &str, to: &str) -> serde_json::Value {
        let request = CorticalMappingRequests::ReadPlasticityFrozen(ReadPlasticityFrozenFeagiRequestMessage {
            src_cortical_area: from.parse().unwrap(),
            dst_cortical_area: to.parse().unwrap(),
        });
        let CorticalMappingResponses::ReadPlasticityFrozen(result) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result).unwrap()["frozen"].clone()
    }

    /// Every memory area and mapping whose learning is stopped
    pub fn frozen_learning(&mut self) -> serde_json::Value {
        let request = ConnectomeRequests::ReadLearningFrozen(ReadLearningFrozenFeagiRequestMessage {});
        let ConnectomeResponses::ReadLearningFrozen(result) = block_on_thread(self.requesters.connectome.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result).unwrap()
    }

    pub fn reset_mapping_weights(&mut self, from: &str, to: &str) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalMappingRequests::EditResetMappingWeights(EditResetMappingWeightsFeagiRequestMessage {
            src_cortical_area: from.parse().unwrap(),
            dst_cortical_area: to.parse().unwrap(),
        });
        let CorticalMappingResponses::EditResetMappingWeights(result) = block_on_thread(self.requesters.cortical_mapping.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    pub fn reset_incoming_weights(&mut self, ids: &[&str]) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalAreaRequests::EditResetWeights(EditResetWeightsFeagiRequestMessage { area_list: ids.iter().map(|id| id.parse().unwrap()).collect() });
        let CorticalAreaResponses::EditResetWeights(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// One memory of a memory area, by its number
    pub fn memory_neuron(&mut self, id: &str, number: u64, page: Option<u32>) -> Result<serde_json::Value, serde_json::Value> {
        let request = ConnectomeRequests::ReadMemoryNeuron(ReadMemoryNeuronFeagiRequestMessage { cortical_id: id.parse().unwrap(), number, page });
        let ConnectomeResponses::ReadMemoryNeuron(result) = block_on_thread(self.requesters.connectome.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }

    /// What a memory area holds
    pub fn memory_detail(&mut self, id: &str, page: Option<u32>, page_size: Option<u32>) -> Result<serde_json::Value, serde_json::Value> {
        let request = CorticalAreaRequests::ReadMemory(ReadMemoryFeagiRequestMessage { cortical_id: id.parse().unwrap(), page, page_size });
        let CorticalAreaResponses::ReadMemory(result) = block_on_thread(self.requesters.cortical_area.make_request(request)).unwrap() else { panic!("wrong response") };
        as_json(result)
    }
}

/// A request for a unit with this many channels, with nothing given that need not be. `codings` are pairs of an area and its number
pub fn unit_message(key: &str, cortical_type: &str, channels: u32, codings: &[(u8, u16)]) -> CreateCorticalAreaFeagiRequestMessage {
    CreateCorticalAreaFeagiRequestMessage {
        cortical_id: key.to_string(),
        cortical_type: cortical_type.to_string(),
        device_count: WrittenNumber(channels),
        coordinates_3d: [10, 20, 30],
        coordinates_2d: None,
        cortical_name: None,
        data_type_configs_by_subunit: codings.iter().map(|&(area, coding)| (area, WrittenNumber(u32::from(coding)))).collect(),
        group_id: None,
        unit_id: None,
        neurons_per_voxel: None,
        per_device_dimensions: None,
        per_device_dimensions_by_subunit: None,
        forget_memories: None,
        psp_uniform_distribution: None,
        neuron_psp_uniform_distribution: None,
    }
}

fn as_json<T: serde::Serialize, E: serde::Serialize>(result: Result<T, E>) -> Result<serde_json::Value, serde_json::Value> {
    result.map(|reply| serde_json::to_value(reply).unwrap()).map_err(|error| serde_json::to_value(error).unwrap())
}

pub fn base_64(id: &CorticalIdentifier) -> CorticalIdentifierBase64 {
    id.to_base_64()
}
