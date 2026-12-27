//! Loads a converted genome into a real burst engine, the way the genome manager loads any genome.
//! The test owns the engine and answers the connectome requests of the genome manager with it.

use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum};
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::visualization::{
    AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull,
};
use crate::feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::feagi_connectome::connectome_burst::worker_commands::{NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use crate::feagi_migrator::Migrated;
use std::collections::{BTreeMap, HashMap};

/// The index sizes of the converter, which are those of the old core
// FIQ is the name the core uses for the index sizes
#[allow(clippy::upper_case_acronyms)]
pub type FIQ = FeagiIndexQuantizationLegacy;
pub type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;
pub type Engine = CPURayonBurstEngine<FIQ, Visualization>;

/// Frames the engine can hold before one is read. Frames are read after every burst
const FRAME_SLOTS: usize = 2;

/// Where an area is in the engine
pub struct EngineArea {
    pub index: CorticalIndex,
    /// The byte its fires start at in the visualization
    pub start_byte: usize,
    /// None for a memory area, which has no voxels
    pub layout: Option<NeuronLayoutVoxel<FIQ>>,
    /// The voxel of each neuron, by neuron index. A memory area is one bit, which says that any of
    /// its neurons fired: it is one neuron at [0, 0, 0]
    pub voxel_of_neuron: Vec<[usize; 3]>,
}

/// An engine holding a loaded genome. The areas are by old area id
pub struct Brain {
    pub engine: Engine,
    pub receiver: AllocVisualizationReceiver<FIQ>,
    pub areas: BTreeMap<String, EngineArea>,
    /// What every frame of fires must say about the shape of the connectome. It is the number of
    /// areas added so far
    pub change_counter: u16,
}

/// The layout the area-add edit gives, which is what the engine builds the neurons from, or none
/// for a memory area. Only the neuron models the converter makes are read
fn layout_of(neurogenesis: &NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>) -> Option<NeuronLayoutVoxel<FIQ>> {
    let layout = match neurogenesis {
        NMEnum::FeagiLegacyMemory(_) => return None,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(method)) => match method {
            NeurogenesisStorageOrGenerator::Storage(storage) => storage.get_neuron_layout().clone().into_enum(),
            NeurogenesisStorageOrGenerator::Generator(generator) => generator.get_neuron_layout().clone().into_enum(),
        },
        NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(method)) => match method {
            NeurogenesisStorageOrGenerator::Storage(storage) => storage.get_neuron_layout().clone().into_enum(),
            NeurogenesisStorageOrGenerator::Generator(generator) => generator.get_neuron_layout().clone().into_enum(),
        },
        other => panic!("an area of a neuron model the converter does not make: {:?}", other.kind()),
    };
    Some(layout.as_voxel().expect("the converter makes voxel layouts").clone())
}

pub fn voxel_layout(dimensions: [usize; 3]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        dimensions[0],
        dimensions[1],
        dimensions[2],
        1,
    ]))
}

/// Gives the voxel of every neuron of a layout. A voxel with several neurons shows up several times:
/// the replay of recorded fires refuses such areas before it compares anything (`check_conversion`)
pub fn voxels_of(layout: &NeuronLayoutVoxel<FIQ>) -> Vec<[usize; 3]> {
    let neurons = layout.get_number_neurons_to_allocate_for().quant_to_usize();
    (0..neurons)
        .map(|neuron| {
            let context = layout
                .get_neuron_layout_context(&CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron))
                .expect("a neuron of the layout");
            let [x, y, z, _rank] = context.as_slice().map(|axis| axis.quant_to_usize());
            [x, y, z]
        })
        .collect()
}

/// What the stand in answered for the genome manager while it loaded
struct Loaded {
    engine: Engine,
    added: Vec<EngineArea>,
    change_counter: u16,
}

/// Loads the genome like a connectome worker would: every request is answered with the engine,
/// until the genome manager asks to resume. A refused edit, or a closed channel before then, is an error
pub fn load(migrated: Migrated) -> Result<Brain, String> {
    let Migrated {
        genome, areas: converted, ..
    } = migrated;

    // The converter names an area by the text of its identifier, the genome manager by its base 64
    // text. Both are read from the identifiers before the genome moves into the worker
    let base64_of: HashMap<String, String> = match &genome {
        GenomeStorageLiteOrFull::Lite(lite) => lite
            .get_cortical_areas()
            .keys()
            .map(|id| (id.to_string(), id.to_base_64().as_str().to_string()))
            .collect(),
        GenomeStorageLiteOrFull::Full(full) => full
            .get_cortical_areas()
            .keys()
            .map(|id| (id.to_string(), id.to_base_64().as_str().to_string()))
            .collect(),
    };

    let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(FRAME_SLOTS);
    let engine = block_on_thread(<Engine as BurstEngine<FIQ, Visualization>>::init_burst_engine(
        CPURayonBurstEngineInitParameters::default(),
        BurstEngineIndex(0),
        transmitter,
    ))
    .map_err(|error| format!("the engine could not start: {error:?}"))?;

    let (connectome_requester, connectome_responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
    let connectome = std::thread::spawn(move || -> Result<Loaded, String> {
        let mut engine = engine;
        let mut added = Vec::new();
        let mut change_counter = 0;
        loop {
            let mut refused: Option<String> = None;
            let mut resumed = false;
            let answered = block_on_thread(connectome_responder.async_process_next(async |request| match request {
                NeuralProcessingUnitRequest::Nothing => NeuralProcessingUnitResultant::Nothing,
                NeuralProcessingUnitRequest::BurstRate(_) => NeuralProcessingUnitResultant::BurstRate,
                NeuralProcessingUnitRequest::VisualizationRate(_) => NeuralProcessingUnitResultant::VisualizationRate,
                NeuralProcessingUnitRequest::Pause => NeuralProcessingUnitResultant::Paused,
                NeuralProcessingUnitRequest::Resume => {
                    resumed = true;
                    NeuralProcessingUnitResultant::Resumed
                }
                NeuralProcessingUnitRequest::ConnectomeEdit(index, edit) => {
                    let layout = match &edit {
                        ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(add)) => {
                            Some(layout_of(&add.cortical_area_neurogenesis))
                        }
                        _ => None,
                    };
                    let result = engine.run_connectome_edit(edit).await;
                    if matches!(&result, Ok(done) if done.is_clear()) {
                        added.clear();
                    }
                    match (&result, layout) {
                        (Err(error), _) => refused = Some(format!("the engine refused an edit: {error:?}")),
                        (
                            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(done))),
                            Some(layout),
                        ) => {
                            change_counter = done.visualization_change_counter.0;
                            added.push(EngineArea {
                                index: done.new_cortical_index,
                                start_byte: done.visualization_start_index.quant_to_usize(),
                                voxel_of_neuron: layout.as_ref().map_or_else(|| vec![[0, 0, 0]], voxels_of),
                                layout,
                            });
                        }
                        _ => {}
                    }
                    NeuralProcessingUnitResultant::ConnectomeEdit(index, result)
                }
            }));
            if answered.is_err() {
                return Err("the connectome channel closed before the genome manager resumed it".to_string());
            }
            if let Some(refused) = refused {
                return Err(refused);
            }
            if resumed {
                return Ok(Loaded {
                    engine,
                    added,
                    change_counter,
                });
            }
        }
    });

    let genome_builder = GenomeManagerWorkerBuilder::with_genome(genome);
    let (mut requesters, responders) = genome_builder.spawn_related_channel_pairs();
    let (mut worker, ()) = genome_builder
        .build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester))
        .map_err(|error| format!("the genome manager could not start: {error:?}"))?;

    // Loading is done when the connectome is resumed. Nothing is asked of the genome manager before
    // that, so a failed load is not waited on
    let loaded = connectome.join().map_err(|_| "the connectome stand in panicked".to_string())??;
    let context = read_visualization_context(&mut requesters.cortical_area)?;
    block_on_thread(worker.stop()).map_err(|error| format!("the genome manager did not stop: {error:?}"))?;
    worker.join().map_err(|error| format!("the genome manager did not end: {error:?}"))?;

    if context.change_counter != loaded.change_counter {
        return Err(format!(
            "the genome manager says the change counter is {}, the engine gave {}",
            context.change_counter, loaded.change_counter
        ));
    }

    // Old id to new id from the converter, new id to the start of its bits from the genome manager,
    // start of its bits to the engine's own answer
    let mut by_start: HashMap<usize, EngineArea> = HashMap::new();
    for added in loaded.added {
        let start = added.start_byte;
        if by_start.insert(start, added).is_some() {
            return Err(format!("two areas start at byte {start} of the visualization"));
        }
    }
    let mut areas = BTreeMap::new();
    for area in converted {
        let base64 = base64_of
            .get(&area.new_id)
            .ok_or_else(|| format!("area {} ({}) is not in the genome", area.name, area.new_id))?;
        let start = *context
            .read_start_byte_indexes
            .get(base64)
            .ok_or_else(|| format!("the genome manager has no visualization start for area {} ({base64})", area.name))? as usize;
        let engine_area = by_start
            .remove(&start)
            .ok_or_else(|| format!("the engine added no area at byte {start}, where area {} starts", area.name))?;
        areas.insert(area.old_id, engine_area);
    }

    Ok(Brain {
        engine: loaded.engine,
        receiver,
        areas,
        change_counter: loaded.change_counter,
    })
}

struct VisualizationContext {
    change_counter: u16,
    read_start_byte_indexes: HashMap<String, u64>,
}

fn read_visualization_context(
    requester: &mut FeagiCategoryRequester<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
) -> Result<VisualizationContext, String> {
    let request = CorticalAreaRequests::ReadVisualizationContext(ReadVisualizationContextFeagiRequestMessage {});
    match block_on_thread(requester.make_request(request)) {
        Ok(CorticalAreaResponses::ReadVisualizationContext(Ok(response))) => Ok(VisualizationContext {
            change_counter: response.change_counter,
            read_start_byte_indexes: response
                .read_start_byte_indexes
                .into_iter()
                .map(|(id, start)| (id.as_str().to_string(), start))
                .collect(),
        }),
        _ => Err("the visualization context could not be read".to_string()),
    }
}
