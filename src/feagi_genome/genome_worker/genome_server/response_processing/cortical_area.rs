use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::ModulatorListError;
use crate::feagi_genome::data::genomes::genome_builder::has_no_timing_of_its_own;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::feagi_genome::basis::cortical_area::processing::memory::MEMORIES_OF_AN_UNCAPPED_AREA;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM, CorticalTypedSpawningRequest};
use crate::feagi_genome::basis::cortical_unit::{choices_of_unit, AreaCoding, CorticalUnitSpawnRequest, Frames, Placement, SensorUnit, Unit, UnitArea, UnitAreaRole};
use crate::feagi_genome::data::genomes::designer::{
    free_position, voxel_dimensions, CloneCorticalAreaError, CreateCorticalAreaError, CreateCorticalUnitError, CreateMemoryInputError, DeleteCorticalAreasError, EditModulatorError, ForgettingMemoryArea, GenomeConnectomeEditError, GenomeDesigner, ModulatorUser, MoveGroupsError, NewUnitPlace, ReplaceMappingError, ResizeCorticalAreaError,
    ResizeMemories, ResizeNeeded, ResizedForMemories, SetCorticalPropertiesError, UnitAreasMade, MOST_AREAS_PER_RESIZE,
};
use crate::feagi_genome::genome_worker::genome_server::requests::unread::{Unread, UnknownKeys};
use crate::feagi_genome::genome_worker::genome_server::requests::unit_codes;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakHomeostatSettings, LeakRegulationSettings};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
// Regions can be cloned too, so these names are in the prelude twice
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, CreateCloneFeagiRequestMessageResponse};
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::visualization::CorticalAreaVisualizationContext;
use core::fmt::Write;
use core::num::{NonZeroU16, NonZeroU32};
use std::collections::{HashMap, HashSet};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMNeurogenesisGeneratorTag};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use super::area_parameters::{area_parameters, narrow_to_memory_area, values_out_of_range, AREA_PARAMETER_CATEGORIES};
use super::learning::{memory_detail, reset_incoming_weights, set_area_frozen};
use crate::feagi_genome::data::genomes::designer::AreaResetError;
use super::cortical_mapping::{find_cortical_id, rules_between, rules_of_mapping};
use super::learned_rule::learned_pairs;
use super::memory_rule::memory_input_pairs;
use super::recording::{area_ids, mapping_pairs, move_and_record, new_areas, record_created_areas, record_mapping, AreasToDelete};
use crate::feagi_genome::genome_worker::genome_server::change_log::{AreaOrigin, ChangeLog, ChangeSnapshot, GenomeChangeID, GenomeChangeOperation};
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};

pub(in crate::feagi_genome) async fn cortical_area_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
) -> bool {
    
    responder.try_process_next(
        async | request: CorticalAreaRequests | {
           match &request {
                CorticalAreaRequests::Nothing => {
                    CorticalAreaResponses::Nothing
                }
                CorticalAreaRequests::ReadIpu(_) => {
                    let cortical_ids = graph.cortical_areas.keys().filter(|id| matches!(id, CorticalIdentifier::Sensor(_))).map(|id| id.to_base_64()).collect();
                    CorticalAreaResponses::ReadIpu(Ok(ReadIpuFeagiRequestMessageResponse { cortical_ids }))
                }
                CorticalAreaRequests::ReadOpu(_) => {
                    let cortical_ids = graph.cortical_areas.keys().filter(|id| matches!(id, CorticalIdentifier::Motor(_))).map(|id| id.to_base_64()).collect();
                    CorticalAreaResponses::ReadOpu(Ok(ReadOpuFeagiRequestMessageResponse { cortical_ids }))
                }
                CorticalAreaRequests::ReadAreaMemoryUsage(m) => CorticalAreaResponses::ReadAreaMemoryUsage(match neurons_in(graph, &m.cortical_id) {
                    // The old core's estimate of 48 bytes for each neuron
                    Some(neurons) => Ok(ReadAreaMemoryUsageFeagiRequestMessageResponse { memory_bytes: neurons.saturating_mul(48) }),
                    None => Err(ReadAreaMemoryUsageFeagiRequestMessageError::CorticalAreaNotFound),
                }),
                CorticalAreaRequests::ReadIpuTypes(_) => {
                    let types = unit_codes::sensors().map(|unit| (unit_codes::unit_key(unit).to_string(), unit_type_metadata(unit))).collect();
                    CorticalAreaResponses::ReadIpuTypes(Ok(ReadIpuTypesFeagiRequestMessageResponse { types }))
                }
                CorticalAreaRequests::ReadOpuTypes(_) => {
                    let types = unit_codes::motors().map(|unit| (unit_codes::unit_key(unit).to_string(), unit_type_metadata(unit))).collect();
                    CorticalAreaResponses::ReadOpuTypes(Ok(ReadOpuTypesFeagiRequestMessageResponse { types }))
                }
                CorticalAreaRequests::ReadCorticalAreaIdList(_m) => {


                    let mut cortical_ids: Vec<CorticalIdentifierBase64> = Vec::with_capacity(graph.cortical_areas.len());
                    for area_id in graph.cortical_areas.keys() {
                        cortical_ids.push(area_id.to_base_64())
                    }

                    CorticalAreaResponses::ReadCorticalAreaIdList(Ok(ReadCorticalAreaIdListFeagiRequestMessageResponse {
                        cortical_ids
                    }))
                }
                CorticalAreaRequests::ReadCorticalAreaNameList(m) => {

                    let mut cortical_area_name_list: Vec<String> = Vec::with_capacity(graph.cortical_areas.len());
                    for area in graph.cortical_areas.values() {
                        cortical_area_name_list.push(area.0.metadata.name.clone());
                    }
                    CorticalAreaResponses::ReadCorticalAreaNameList(Ok(ReadCorticalAreaNameListFeagiRequestMessageResponse {
                        cortical_area_name_list,
                    }))
                }
                CorticalAreaRequests::ReadCorticalIdNameMapping(m) => {

                    let mut mapping: HashMap<CorticalIdentifierBase64, String> = HashMap::new();
                    for (cortical_id, area) in &graph.cortical_areas {
                        mapping.insert(cortical_id.to_base_64(), area.0.metadata.name.clone());
                    }

                    CorticalAreaResponses::ReadCorticalIdNameMapping(Ok(ReadCorticalIdNameMappingFeagiRequestMessageResponse {
                        mapping,
                    }))
                }
                CorticalAreaRequests::ReadCorticalTypes(m) => {

                    // From my understanding, this is constant?
                    CorticalAreaResponses::ReadCorticalTypes(Ok(ReadCorticalTypesFeagiRequestMessageResponse {
                        cortical_types: vec![
                            "sensory".to_string(),
                            "motor".to_string(),
                            "memory".to_string(),
                            "custom".to_string()
                        ],
                    }))
                }
                CorticalAreaRequests::ReadCorticalMapDetailed(_) => {

                    let mut mappings: HashMap<CorticalIdentifierBase64, HashMap<CorticalIdentifierBase64, Vec<MappingRule>>> = HashMap::new();
                    for (id, (mapping, _)) in graph.get_mappings_voxel_to_voxel() {
                        // Inserting a mapping checks its connectivity rules exist, so none should be skipped
                        let Some(rules) = rules_of_mapping(graph, mapping) else { continue };
                        mappings.entry(id.source.to_base_64()).or_default().insert(id.destination.to_base_64(), rules);
                    }
                    for (source, destination) in memory_input_pairs(graph).chain(learned_pairs(graph)) {
                        let Some(rules) = rules_between(graph, source, destination) else { continue };
                        mappings.entry(source.to_base_64()).or_default().insert(destination.to_base_64(), rules);
                    }

                    CorticalAreaResponses::ReadCorticalMapDetailed(Ok(ReadCorticalMapDetailedFeagiRequestMessageResponse {
                        mappings,
                    }))
                }
                CorticalAreaRequests::ReadCorticalLocations2d(m) => {

                    let mut locations: HashMap<CorticalIdentifierBase64, (i32, i32)> = HashMap::new();
                    for (id, area) in &graph.cortical_areas {
                        locations.insert(id.to_base_64(), from_coord_2d_to_bv_coord(&area.0.positioning.position_2d));
                    };

                    CorticalAreaResponses::ReadCorticalLocations2d(Ok(ReadCorticalLocations2dFeagiRequestMessageResponse {
                        locations,
                    }))
                }
                CorticalAreaRequests::ReadCorticalAreaGeometry(m) => {


                    let mut areas: HashMap<CorticalIdentifierBase64, CorticalAreaGeometry> = HashMap::with_capacity(graph.cortical_areas.len());
                    for (id, area) in &graph.cortical_areas {


                        let Some(info) = cortical_area_info(graph, id) else { continue };
                        let (dimensions, density) = dimensions_and_density(&area.0);
                        let dimensions_arr = dimensions.as_arr();



                        let (x, y, z) = from_coord_3d_to_bv_coord(&area.0.positioning.position_3d);
                        let (x_2d, y_2d) = from_coord_2d_to_bv_coord(&area.0.positioning.position_2d);
                        let (cortical_group, cortical_type) = cortical_group_and_type(id);

                        let geometry = CorticalAreaGeometry {
                            classifier_role: None,
                            scan_twin: false,
                            sensory_hold_last_frame: None,
                            temporal_depth: None,
                            visualization_voxel_granularity: [1, 1, 1],
                            cortical_id: id.to_base_64(),
                            cortical_name: area.0.metadata.name.clone(),
                            cortical_group: cortical_group.to_string(),
                            cortical_type: cortical_type.to_string(),
                            cortical_sub_group: area.0.sub_group.clone().unwrap_or_default(),
                            coordinates_3d: [x, y, z],
                            coordinates_2d: [x_2d, y_2d],
                            cortical_dimensions: dimensions_arr,
                            cortical_neuron_per_vox_count: density,
                            visualization: area.0.visible,
                            visible: area.0.visible,
                            dimensions,
                            position: CorticalXyzI32 { x, y, z },
                            neuron_post_synaptic_potential: info.neuron_post_synaptic_potential,
                            neuron_fire_threshold: info.neuron_fire_threshold,
                            neuron_firing_threshold_limit: info.neuron_firing_threshold_limit,
                            plasticity_constant: 0.0,
                            degeneration: info.neuron_degeneracy_coefficient,
                            leak_coefficient: info.neuron_leak_coefficient,
                            refractory_period: info.neuron_refractory_period,
                            snooze_period: info.neuron_snooze_period,
                            parent_region_id: area.0.parent_region.to_uuid_string(),
                        };
                        areas.insert(id.to_base_64(), geometry);
                    }

                    CorticalAreaResponses::ReadCorticalAreaGeometry(Ok(ReadCorticalAreaGeometryFeagiRequestMessageResponse {
                        areas,
                    }))
                }
                CorticalAreaRequests::ReadCorticalVisibility(m) => {

                    let mut visibility: HashMap<CorticalIdentifierBase64, bool> = HashMap::with_capacity(graph.cortical_areas.len());
                    for (id, (area, _)) in graph.cortical_areas.iter() {
                        visibility.insert(id.to_base_64(), area.visible);
                    }

                    CorticalAreaResponses::ReadCorticalVisibility(Ok(ReadCorticalVisibilityFeagiRequestMessageResponse {
                        visibility,
                    }))
                }
                CorticalAreaRequests::ReadVisualizationContext(_m) => {
                    let read_start_byte_indexes = graph
                        .cortical_areas
                        .iter()
                        .map(|(id, (_, context))| {
                            let CorticalAreaVisualizationContext::DimensionalVoxelIndex(start) = &context.visualization_array_read_start_index;
                            (id.to_base_64(), start.quant_to_usize() as u64)
                        })
                        .collect();

                    CorticalAreaResponses::ReadVisualizationContext(Ok(ReadVisualizationContextFeagiRequestMessageResponse {
                        change_counter: graph.get_visualization_change_counter().0,
                        read_start_byte_indexes,
                    }))
                }
                CorticalAreaRequests::ReadParameterSchema(m) => {
                    CorticalAreaResponses::ReadParameterSchema(parameter_schema(graph, m))
                }
                CorticalAreaRequests::ReadVoxelNeurons(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::ReadMemory(m) => CorticalAreaResponses::ReadMemory(memory_detail(graph, m).await),
                CorticalAreaRequests::CreateCorticalNameLocation(m) => {

                    // Names aren't guaranteed unique, so every area of that name is returned. The
                    // message has no error to report, an unknown name just gets no locations
                    let mut locations: HashMap<CorticalIdentifierBase64, (i32, i32)> = HashMap::new();
                    for (id, area) in &graph.cortical_areas {
                        if area.0.metadata.name == m.cortical_name {
                            locations.insert(id.to_base_64(), from_coord_2d_to_bv_coord(&area.0.positioning.position_2d));
                        }
                    }

                    CorticalAreaResponses::CreateCorticalNameLocation(Ok(CreateCorticalNameLocationFeagiRequestMessageResponse {
                        locations,
                    }))
                }
                CorticalAreaRequests::CreateCorticalAreaProperties(m) => {
                    let learns = find_cortical_id(graph, &m.area.cortical_id).is_some_and(|id| graph.has_learned_synapses(id));
                    if learns {
                        graph.refresh_learned_synapse_counts().await;
                    }
                    CorticalAreaResponses::CreateCorticalAreaProperties(
                        find_cortical_id(graph, &m.area.cortical_id)
                            .and_then(|id| cortical_area_info(graph, &id))
                            .map(|info| CreateCorticalAreaPropertiesFeagiRequestMessageResponse { info })
                            .ok_or(CreateCorticalAreaPropertiesFeagiRequestMessageError::CorticalAreaNotFound),
                    )
                }
                CorticalAreaRequests::CreateMultiCorticalAreaProperties(m) => {
                    let learns = m.selection.cortical_id_list.iter().any(|id| find_cortical_id(graph, id).is_some_and(|id| graph.has_learned_synapses(id)));
                    if learns {
                        graph.refresh_learned_synapse_counts().await;
                    }
                    // Unknown IDs are skipped
                    let areas = m
                        .selection
                        .cortical_id_list
                        .iter()
                        .filter_map(|id| Some((id.clone(), cortical_area_info(graph, &find_cortical_id(graph, id)?)?)))
                        .collect();
                    CorticalAreaResponses::CreateMultiCorticalAreaProperties(Ok(CreateMultiCorticalAreaPropertiesFeagiRequestMessageResponse { areas }))
                }
                CorticalAreaRequests::CreateCorticalArea(m) => {
                    CorticalAreaResponses::CreateCorticalArea(match named_unit(m) {
                        Ok(unit) => create_unit_areas(graph, changes, unit, &UnitWanted::from(m), None).await,
                        Err(error) => Err(error),
                    })
                }
                CorticalAreaRequests::CreateCustomCorticalArea(m) => {
                    CorticalAreaResponses::CreateCustomCorticalArea(create_custom_cortical_area(graph, changes, m, None).await)
                }
                CorticalAreaRequests::CreateClone(m) => {
                    CorticalAreaResponses::CreateClone(clone_and_record(graph, changes, m, None).await)
                }
                CorticalAreaRequests::CreateMoveGroups(m) => {
                    CorticalAreaResponses::CreateMoveGroups(move_groups(graph, changes, m))
                }
                CorticalAreaRequests::CreateVoxelNeurons(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditCorticalArea(m) => {
                    CorticalAreaResponses::EditCorticalArea(
                        edit_cortical_area(graph, changes, &m.edit).await.map(|result| EditCorticalAreaFeagiRequestMessageResponse { result }),
                    )
                }
                CorticalAreaRequests::EditMultiCorticalArea(m) => {
                    CorticalAreaResponses::EditMultiCorticalArea(
                        edit_multiple_cortical_areas(graph, changes, &m.edit).await.map(|result| EditMultiCorticalAreaFeagiRequestMessageResponse { result }),
                    )
                }
                CorticalAreaRequests::EditReset(m) => CorticalAreaResponses::EditReset(reset_areas(graph, m).await),
                CorticalAreaRequests::EditResetWeights(m) => CorticalAreaResponses::EditResetWeights(reset_incoming_weights(graph, m).await),
                CorticalAreaRequests::EditLearningFrozen(m) => CorticalAreaResponses::EditLearningFrozen(set_area_frozen(graph, m).await),
                CorticalAreaRequests::EditCoord2d(_) => CorticalAreaResponses::EditCoord2d(Err(LegacyStubError::NotYetImplemented)),
                CorticalAreaRequests::EditSuppressCorticalVisibility(_) => CorticalAreaResponses::EditSuppressCorticalVisibility(Err(LegacyStubError::NotYetImplemented)),
                CorticalAreaRequests::DeleteCorticalArea(m) => {
                    CorticalAreaResponses::DeleteCorticalArea(delete_and_record(graph, changes, &m.cortical_id).await)
                }
                CorticalAreaRequests::DeleteMultiCorticalArea(m) => {
                    let areas = AreasToDelete::read(graph, m.cortical_ids.iter().filter_map(|id| find_cortical_id(graph, id)));
                    let result = delete_several_cortical_areas(graph, &m.cortical_ids).await;
                    areas.record_gone(graph, changes);
                    CorticalAreaResponses::DeleteMultiCorticalArea(result)
                }
            }
        }
    ).await.is_ok()
}

/// What the old interface calls memory areas when one is created
const MEMORY_SUB_GROUP: &str = "MEMORY";

/// An ordinary area of this size, with the default neural parameters
fn interconnect_request<FIQ: FeagiIndexQuantization>(
    dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>,
) -> CorticalTypedSpawningRequest<FIQ> {
    let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        FIQ,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
    >();
    generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions);
    let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator);
    CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ())
}

pub(super) async fn create_custom_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateCustomCorticalAreaFeagiRequestMessage,
    id: Option<CorticalIdentifier>,
) -> Result<CreateCustomCorticalAreaFeagiRequestMessageResponse, CreateCustomCorticalAreaFeagiRequestMessageError> {
    let before = area_ids(graph);
    let result = make_custom_cortical_area(graph, request, id).await;
    let areas = new_areas(graph, &before);
    let is_memory = request.sub_group_id.as_ref().is_some_and(|sub_group| sub_group.eq_ignore_ascii_case(MEMORY_SUB_GROUP));
    let made_as = if is_memory { AreaOrigin::Memory } else { AreaOrigin::Custom };
    record_created_areas(changes, None, areas.into_iter().map(|info| (info, made_as.clone())).collect());
    result
}

/// Creates an Interconnect area of the Feagi Legacy (32 bit) neuron model, or a memory area with the default settings
async fn make_custom_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &CreateCustomCorticalAreaFeagiRequestMessage,
    id: Option<CorticalIdentifier>,
) -> Result<CreateCustomCorticalAreaFeagiRequestMessageResponse, CreateCustomCorticalAreaFeagiRequestMessageError> {
    use CreateCustomCorticalAreaFeagiRequestMessageError as Error;

    // Text that isn't even a region ID can't be the ID of any region
    let parent_region = BrainRegionID::try_from_uuid_str(&request.brain_region_id).map_err(|_| Error::RegionNotFound)?;
    let positioning = GenomeObjectPositioning {
        position_2d: position_2d_if_defined(request.coordinates_2d).unwrap_or(GenomeObjectCoordinate2D::new_zero()),
        position_3d: free_position(
            GenomeObjectCoordinate3D::new_from_array(request.coordinates_3d.map(i64::from)),
            request.cortical_dimensions[0],
            &graph.taken_positions(),
        ),
    };
    let metadata = GenomeObjectMetadata::new(request.cortical_name.clone(), String::new());

    let created = if request.sub_group_id.as_ref().is_some_and(|sub_group| sub_group.eq_ignore_ascii_case(MEMORY_SUB_GROUP)) {
        let spawning_request = CSTProcessingMemory::new_default_spawning_request_for::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(());
        graph.create_cortical_area(metadata, positioning, parent_region, spawning_request, id).await
    } else {
        let dimensions = voxel_dimensions::<FIQ>(request.cortical_dimensions).ok_or(Error::InvalidInput)?;
        graph.create_cortical_area(metadata, positioning, parent_region, interconnect_request(dimensions), id).await
    };
    let cortical_id = created
        .map_err(|error| match error {
            CreateCorticalAreaError::RegionNotFound(_) => Error::RegionNotFound,
            CreateCorticalAreaError::RegionNotAllowed(_) => Error::RegionNotAllowed,
            CreateCorticalAreaError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
            CreateCorticalAreaError::Connectome(error) => match too_large(&error) {
                Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
                None => Error::CreationFailed,
            },
            CreateCorticalAreaError::InvalidCorticalID(_) | CreateCorticalAreaError::CollidingCorticalID(_) | CreateCorticalAreaError::DriverWithoutModulator(_) => Error::CreationFailed,
        })?;
    if let Some((area, _)) = graph.cortical_areas.get_mut(&cortical_id) {
        area.sub_group = request.cortical_sub_group.clone().filter(|sub_group| !sub_group.is_empty());
    }
    set_psp_of_new_area(graph, &cortical_id, request.psp_uniform_distribution.or(request.neuron_psp_uniform_distribution))
        .await
        .map_err(|error| match error {
            EditCorticalAreaFeagiRequestMessageError::EngineDamaged => Error::EngineDamaged,
            _ => Error::CreationFailed,
        })?;

    Ok(CreateCustomCorticalAreaFeagiRequestMessageResponse {
        message: "Custom cortical area created successfully".to_string(),
        cortical_id: cortical_id.to_base_64(),
        cortical_name: request.cortical_name.clone(),
    })
}

/// Gives an area just made the PSP distribution asked for, if one was and it has another. The area stays if that fails
async fn set_psp_of_new_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    is_uniform: Option<bool>,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    let Some(is_uniform) = is_uniform else { return Ok(()) };
    if cortical_area_info(graph, cortical_id).is_some_and(|area| area.neuron_psp_uniform_distribution == is_uniform) {
        return Ok(());
    }
    let changes = CorticalAreaChanges { neuron_psp_uniform_distribution: Some(is_uniform), ..Default::default() };
    if let Some(properties) = edited_neural_properties(graph, cortical_id, &changes)? {
        graph.set_editable_cortical_properties(cortical_id, properties, ResizeMemories::Refuse).await.map_err(properties_error)?;
    }
    Ok(())
}

pub(super) async fn clone_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateCloneFeagiRequestMessage,
    id: Option<CorticalIdentifier>,
) -> Result<CreateCloneFeagiRequestMessageResponse, CreateCloneFeagiRequestMessageError> {
    let before = area_ids(graph);
    let result = clone_cortical_area(graph, request, id).await;
    let mut areas = new_areas(graph, &before);
    if areas.is_empty() {
        return result;
    }
    let group = ChangeLog::new_group();
    let source_id = request.source_area_id;
    // A twin comes with the mapping that needs it, whose entry has its ID, as when that mapping is made by itself
    areas.retain(|info| {
        let id = CorticalIdentifier::from(info.cortical_id);
        !graph.memory_inputs.values().any(|input| input.twin == Some(id))
    });
    let copies: Vec<CorticalIdentifier> = areas.iter().map(|info| CorticalIdentifier::from(info.cortical_id)).collect();
    record_created_areas(changes, Some(group), areas.into_iter().map(|info| (info, AreaOrigin::Clone { source_id })).collect());
    for (source, destination) in mapping_pairs(graph, |_| true) {
        if copies.contains(&source) || copies.contains(&destination) {
            record_mapping(graph, changes, Some(group), source, destination, Vec::new());
        }
    }
    result
}

/// Makes a second area like a custom or memory one, in the same region
async fn clone_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &CreateCloneFeagiRequestMessage,
    id: Option<CorticalIdentifier>,
) -> Result<CreateCloneFeagiRequestMessageResponse, CreateCloneFeagiRequestMessageError> {
    use CreateCloneFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.source_area_id).ok_or(Error::CorticalAreaNotFound)?;
    let region = graph.cortical_areas[&source].0.parent_region;
    if let Some(asked) = &request.parent_region_id {
        if BrainRegionID::try_from_uuid_str(asked).ok() != Some(region) {
            return Err(Error::RegionMismatch);
        }
    }
    let [x, y] = request.coordinates_2d;
    let positioning = GenomeObjectPositioning {
        position_2d: position_2d_if_defined(Some([Some(x), Some(y)])).unwrap_or(GenomeObjectCoordinate2D::new_zero()),
        position_3d: free_position(
            GenomeObjectCoordinate3D::new_from_array(request.coordinates_3d.map(i64::from)),
            dimensions_and_density(&graph.cortical_areas[&source].0).0.x,
            &graph.taken_positions(),
        ),
    };
    let metadata = GenomeObjectMetadata::new(request.new_name.clone(), String::new());
    let refused = |error: &GenomeConnectomeEditError<FIQ>, otherwise: Error| match too_large(error) {
        Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
        None => otherwise,
    };
    let clone = graph.clone_cortical_area(source, metadata, positioning, request.clone_cortical_mapping, id).await.map_err(|error| match error {
        CloneCorticalAreaError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        CloneCorticalAreaError::NotCustomArea(_) => Error::NotCustomArea,
        CloneCorticalAreaError::MemoryInputNotCloneable(_) => Error::MemoryInputNotCloneable,
        CloneCorticalAreaError::EngineDamaged => Error::EngineDamaged,
        CloneCorticalAreaError::BoardRule(refused) => Error::BoardRule(refused.0),
        CloneCorticalAreaError::MappingsRefused(ReplaceMappingError::AddRefused(error)) => refused(&error, Error::MappingsRefused),
        CloneCorticalAreaError::MappingsRefused(_) => Error::MappingsRefused,
        CloneCorticalAreaError::MemoryInputRefused(CreateMemoryInputError::InputRefused(error) | CreateMemoryInputError::Connectome(error)) => {
            refused(&error, Error::MappingsRefused)
        }
        CloneCorticalAreaError::MemoryInputRefused(_) => Error::MappingsRefused,
        CloneCorticalAreaError::AreaRefused(error) | CloneCorticalAreaError::Connectome(error) => refused(&error, Error::CreationFailed),
        CloneCorticalAreaError::InvalidCorticalID(_) | CloneCorticalAreaError::CollidingCorticalID(_) => Error::CreationFailed,
    })?;
    Ok(CreateCloneFeagiRequestMessageResponse { message: "Cortical area cloned".to_string(), new_area_id: clone.to_base_64().to_string() })
}

/// The dimensions of an area of a unit and its number of channels
type UnitSize = ([u32; 3], Option<NonZeroU16>);

fn unit_size<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, cortical_id: &CorticalIdentifier) -> Option<UnitSize> {
    let (area, _) = graph.get_cortical_area(cortical_id)?;
    Some((dimensions_and_density(area).0.as_arr(), area.get_unit_area()?.channels()))
}

/// What is asked of a unit beside which unit it is, by a program or by a repeated change. The fields are as in the request for a unit
pub(super) struct UnitWanted<'a> {
    pub device_count: u32,
    pub coordinates_3d: [i32; 3],
    pub coordinates_2d: Option<[Option<i32>; 2]>,
    pub name: Option<&'a str>,
    pub data_type_configs_by_subunit: &'a HashMap<u8, WrittenNumber>,
    pub group: u16,
    pub neurons_per_voxel: Option<u32>,
    pub per_device_dimensions: Option<[u32; 3]>,
    pub per_device_dimensions_by_subunit: Option<&'a HashMap<u8, [u32; 3]>>,
    pub forget_memories: Option<bool>,
    pub psp_uniform_distribution: Option<bool>,
}

impl<'a> From<&'a CreateCorticalAreaFeagiRequestMessage> for UnitWanted<'a> {
    fn from(request: &'a CreateCorticalAreaFeagiRequestMessage) -> Self {
        Self {
            device_count: request.device_count.0,
            coordinates_3d: request.coordinates_3d,
            coordinates_2d: request.coordinates_2d,
            name: request.cortical_name.as_deref(),
            data_type_configs_by_subunit: &request.data_type_configs_by_subunit,
            group: request.unit_id.or(request.group_id).unwrap_or(0),
            neurons_per_voxel: request.neurons_per_voxel,
            per_device_dimensions: request.per_device_dimensions,
            per_device_dimensions_by_subunit: request.per_device_dimensions_by_subunit.as_ref(),
            forget_memories: request.forget_memories,
            psp_uniform_distribution: request.psp_uniform_distribution.or(request.neuron_psp_uniform_distribution),
        }
    }
}

// The error is that of the call, as of the function it wraps
#[allow(clippy::result_large_err)]
pub(super) async fn create_unit_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    unit: Unit,
    wanted: &UnitWanted<'_>,
    ids: Option<&[(u8, CorticalIdentifier)]>,
) -> Result<CreateCorticalAreaFeagiRequestMessageResponse, CreateCorticalAreaFeagiRequestMessageError> {
    let before = area_ids(graph);
    // A create of a unit may resize the areas of the unit
    let mut sizes: Vec<(CorticalIdentifier, UnitSize, CorticalAreaInfo)> =
        before.iter().filter_map(|id| Some((*id, unit_size(graph, id)?, cortical_area_info(graph, id)?))).collect();
    sizes.sort_by_cached_key(|(id, _, _)| id.to_base_64().as_str().to_string());
    let result = make_unit_areas(graph, unit, wanted, ids).await;
    let areas = new_areas(graph, &before);
    // Those that got another size, also if the call failed after that
    sizes.retain(|(id, size, _)| unit_size(graph, id).is_some_and(|now| now != *size));
    let group = (sizes.len() + usize::from(!areas.is_empty()) > 1).then(ChangeLog::new_group);
    // A resize is recorded as the edit that makes it, which is how it is replayed
    for (cortical_id, _, was) in sizes {
        let Some((dimensions, channels)) = unit_size(graph, &cortical_id) else { continue };
        let resize = CorticalAreaChanges {
            cortical_dimensions: Some(CorticalDimensions::Array(dimensions)),
            dev_count: channels.map(|channels| u32::from(channels.get())),
            forget_memories: wanted.forget_memories,
            ..CorticalAreaChanges::default()
        };
        let operation = GenomeChangeOperation::UpdateCorticalArea { cortical_id: cortical_id.to_base_64(), changes: resize.into() };
        let after = cortical_area_info(graph, &cortical_id).map(ChangeSnapshot::Area);
        changes.record_in(group, operation, Some(ChangeSnapshot::Area(was)), after);
    }
    // The group, subunit and coding of an area are read from its unit area, which every area made here has
    let made: Vec<(CorticalAreaInfo, AreaOrigin)> = areas
        .into_iter()
        .filter_map(|info| {
            let (area, _) = graph.get_cortical_area(&CorticalIdentifier::from(info.cortical_id))?;
            let unit_area = area.get_unit_area()?;
            let origin = AreaOrigin::Unit {
                unit_key: unit_codes::unit_key(unit).into(),
                group_id: unit_area.group(),
                subunit: unit_area.area(),
                device_count: wanted.device_count,
                per_device_dimensions: dimensions_per_channel(area),
                data_type_config: unit_codes::coding_number(unit_area.coding()),
                unit_position: wanted.coordinates_3d,
                unit_name: wanted.name.map(str::to_string),
            };
            Some((info, origin))
        })
        .collect();
    record_created_areas(changes, group, made);
    result
}

/// Makes the areas of a sensor or motor unit in the root region
async fn make_unit_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    unit: Unit,
    wanted: &UnitWanted<'_>,
    ids: Option<&[(u8, CorticalIdentifier)]>,
) -> Result<CreateCorticalAreaFeagiRequestMessageResponse, CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let spawn_request = unit_request(unit, wanted)?;
    let place = NewUnitPlace {
        parent_region: *graph.root_brain_region.0.get_root_id(),
        anchor: GenomeObjectCoordinate3D::new_from_array(wanted.coordinates_3d.map(i64::from)),
        position_2d: position_2d_if_defined(wanted.coordinates_2d).unwrap_or(GenomeObjectCoordinate2D::new_zero()),
    };
    let name = wanted.name.map(str::trim).filter(|name| !name.is_empty());
    let memories = resize_memories(wanted.forget_memories);
    let made = match graph.create_cortical_unit(spawn_request, place, name, memories, ids).await {
        Ok(made) => made,
        Err(CreateCorticalUnitError::Resize { id, error }) => return Err(Error::ResizeRefused { cortical_id: id.to_base_64(), reason: resize_error(error) }),
        Err(CreateCorticalUnitError::ForgetsMemories { id, forgetting }) => {
            return Err(Error::ResizeRefused { cortical_id: id.to_base_64(), reason: forgetting_refusal(graph, &forgetting).await })
        }
        Err(CreateCorticalUnitError::Request(error)) => return Err(Error::UnitRefused(error)),
        Err(CreateCorticalUnitError::AreaTooLarge { area }) => return Err(Error::SubunitTooLarge { subunit: area }),
        Err(CreateCorticalUnitError::Create(CreateCorticalAreaError::Connectome(GenomeConnectomeEditError::EngineDamaged))) => return Err(Error::EngineDamaged),
        Err(CreateCorticalUnitError::Create(CreateCorticalAreaError::Connectome(error))) => {
            return Err(match too_large(&error) {
                Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
                None => Error::CreationFailed,
            })
        }
        Err(CreateCorticalUnitError::Create(_) | CreateCorticalUnitError::IdsDontFit) => return Err(Error::CreationFailed),
    };
    let UnitAreasMade { created, resized, for_memories } = made;
    let (forgotten_memories, resized_twins) = forgotten_and_twins(&for_memories);
    for id in &created {
        set_psp_of_new_area(graph, id, wanted.psp_uniform_distribution).await.map_err(|error| match error {
            EditCorticalAreaFeagiRequestMessageError::EngineDamaged => Error::EngineDamaged,
            _ => Error::CreationFailed,
        })?;
    }

    // As the old core answers: the new areas and then the resized ones. An area that was as asked for is not named
    let ids: Vec<String> = created.iter().chain(&resized).map(|id| id.to_base_64().to_string()).collect();
    Ok(CreateCorticalAreaFeagiRequestMessageResponse {
        message: match resized.len() {
            0 => format!("Created {} cortical areas", created.len()),
            resized => format!("Created {} cortical areas, resized {resized}", created.len()),
        },
        cortical_id: ids.first().cloned().unwrap_or_default(),
        cortical_ids: ids.join(", "),
        unit_count: ids.len() as u32,
        areas: created.iter().filter_map(|id| cortical_area_info(graph, id)).collect(),
        forgotten_memories: Some(forgotten_memories).filter(|forgotten| !forgotten.is_empty()),
        resized_twins: Some(resized_twins).filter(|twins| !twins.is_empty()),
    })
}

/// The unit a request names by its type and key
fn named_unit(request: &CreateCorticalAreaFeagiRequestMessage) -> Result<Unit, CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let unit = match request.cortical_type.as_str() {
        "IPU" => unit_codes::sensors().find(|&unit| unit_codes::unit_key(unit) == request.cortical_id),
        "OPU" => unit_codes::motors().find(|&unit| unit_codes::unit_key(unit) == request.cortical_id),
        _ => return Err(Error::InvalidCorticalType),
    }
    .ok_or(Error::UnknownUnit)?;
    Ok(unit)
}

/// What a request for a unit asks for. The sizes and frames are checked later, by the table of units
fn unit_request(unit: Unit, wanted: &UnitWanted<'_>) -> Result<CorticalUnitSpawnRequest, CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let channels = channel_count(wanted.device_count).ok_or(Error::InvalidDeviceCount)?;
    if wanted.neurons_per_voxel.is_some_and(|density| density != 1) {
        return Err(Error::DensityNotSupported);
    }

    let (frames, placement) = requested_coding(unit, wanted.data_type_configs_by_subunit)?;
    let mut spawn_request = CorticalUnitSpawnRequest::new(unit)
        .with_group(wanted.group)
        .with_channels(channels)
        .with_frames(frames)
        .with_placement(placement);
    let areas_of_unit = unit.definition().areas.len();
    let sizes_by_subunit = wanted.per_device_dimensions_by_subunit;
    if let Some(&subunit) = sizes_by_subunit.and_then(|sizes| sizes.keys().find(|&&subunit| usize::from(subunit) >= areas_of_unit)) {
        return Err(Error::NoSuchSubunit { subunit });
    }
    for area in 0..areas_of_unit as u8 {
        if let Some(size) = sizes_by_subunit.and_then(|sizes| sizes.get(&area).copied()).or(wanted.per_device_dimensions) {
            spawn_request = spawn_request.with_channel_size(area, size).map_err(Error::UnitRefused)?;
        }
    }
    Ok(spawn_request)
}

/// The frames and placement of a unit that give its areas the codings of these numbers. An area without a number is fine if the others say
/// what its coding is
fn requested_coding(unit: Unit, numbers: &HashMap<u8, WrittenNumber>) -> Result<(Frames, Placement), CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let areas = unit.definition().areas;
    for (&subunit, &config) in numbers {
        if usize::from(subunit) >= areas.len() {
            return Err(Error::NoSuchSubunit { subunit });
        }
        if !unit_codes::codings_of_area(unit, usize::from(subunit)).iter().any(|&coding| u32::from(unit_codes::coding_number(coding)) == config.0) {
            return Err(Error::DataTypeConfigNotSupported { subunit, config: u16::try_from(config.0).unwrap_or(u16::MAX) });
        }
    }
    let codings = |(frames, placement): (Frames, Placement)| areas.iter().map(move |area| area.coding.resolve(frames, placement));
    let mut fitting = choices_of_unit(unit).filter(|&choice| {
        codings(choice).enumerate().all(|(area, coding)| match numbers.get(&(area as u8)) {
            Some(&config) => u32::from(unit_codes::coding_number(coding)) == config.0,
            None => true,
        })
    });
    let chosen = fitting.next().ok_or(Error::DataTypeConfigsDontMatch)?;
    for other in fitting {
        if let Some(subunit) = codings(chosen).zip(codings(other)).position(|(coding, other)| coding != other) {
            return Err(Error::MissingDataTypeConfig { subunit: subunit as u8 });
        }
    }
    Ok(chosen)
}

/// What a unit is, as the lists of units give it
fn unit_type_metadata(unit: Unit) -> CorticalTypeMetadata {
    let definition = unit.definition();
    let codings: Vec<AreaCoding> = (0..definition.areas.len()).flat_map(|area| unit_codes::codings_of_area(unit, area)).collect();
    let encodings = [Frames::Absolute, Frames::Incremental]
        .into_iter()
        .filter(|&frames| choices_of_unit(unit).any(|(allowed, _)| allowed == frames))
        // The old core has true / false as absolute, though it has no frames
        .filter(|&frames| frames == Frames::Absolute || codings.iter().any(|&coding| unit_codes::frames_of(coding).is_some()))
        .map(|frames| unit_codes::frames_text(frames).to_lowercase())
        .collect();
    let formats = [Placement::Linear, Placement::Fractional]
        .into_iter()
        .filter(|&placement| codings.iter().any(|&coding| unit_codes::placement_of(coding) == Some(placement)))
        .map(|placement| unit_codes::placement_text(placement).to_lowercase())
        .collect();
    // Only cameras have a resolution. The first area is their center, or all of it
    let resolution = match (unit, definition.areas) {
        (Unit::Sensor(SensorUnit::SimpleVision | SensorUnit::SegmentedVision | SensorUnit::DepthMap), [first, ..]) => first.size_default,
        _ => [1, 1, 1],
    };
    CorticalTypeMetadata {
        description: definition.name.to_string(),
        encodings,
        formats,
        units: definition.areas.len() as u32,
        resolution: resolution.map(|side| side as i32).to_vec(),
        // The same for every unit, also in the old core
        structure: "asymmetric".to_string(),
        unit_default_topology: (0..)
            .zip(definition.areas)
            .map(|(number, area)| (number, CorticalUnitTopology { relative_position: area.position, dimensions: area.size_default }))
            .collect(),
    }
}

pub(super) async fn delete_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    cortical_id: &CorticalIdentifierBase64,
) -> Result<DeleteCorticalAreaFeagiRequestMessageResponse, DeleteCorticalAreaFeagiRequestMessageError> {
    let areas = AreasToDelete::read(graph, find_cortical_id(graph, cortical_id));
    let result = delete_one_cortical_area(graph, cortical_id).await;
    areas.record_gone(graph, changes);
    result
}

/// Deletes one area, with its connections and the twins that go with it
async fn delete_one_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifierBase64,
) -> Result<DeleteCorticalAreaFeagiRequestMessageResponse, DeleteCorticalAreaFeagiRequestMessageError> {
    use DeleteCorticalAreaFeagiRequestMessageError as Error;
    let id = find_cortical_id(graph, cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    let without_driver = graph.delete_cortical_areas(&[id]).await.map_err(|error| match error {
        DeleteCorticalAreasError::EmptyList | DeleteCorticalAreasError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        DeleteCorticalAreasError::CoreAreaNotDeletable(_) => Error::CoreAreaNotDeletable,
        DeleteCorticalAreasError::TwinBelongsToMemory(_) => Error::TwinBelongsToMemory,
        DeleteCorticalAreasError::AreaBelongsToModulator { .. } | DeleteCorticalAreasError::ModulatorUsedElsewhere { .. } => Error::AreaBelongsToModulator,
        DeleteCorticalAreasError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        DeleteCorticalAreasError::AreaOwned(_) => Error::AreaOwned,
        DeleteCorticalAreasError::EngineDamaged => Error::EngineDamaged,
        DeleteCorticalAreasError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    Ok(DeleteCorticalAreaFeagiRequestMessageResponse {
        message: "Cortical area deleted".to_string(),
        modulators_without_driver: modulators_without_driver(graph, &without_driver),
    })
}

/// What a reply says of the modulators that lost the area they watched. None if there are none
pub(super) fn modulators_without_driver<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, modulators: &[ModulatorID]) -> Option<ModulatorsWithoutDriver> {
    let first_modulator = graph.modulator_names(modulators).into_iter().next()?;
    let mut users: Vec<ModulatorUser> = Vec::new();
    for user in modulators.iter().flat_map(|modulator| graph.users_of_modulator(modulator)) {
        if !users.contains(&user) {
            users.push(user);
        }
    }
    Some(ModulatorsWithoutDriver {
        modulators: modulators.len() as u32,
        first_modulator,
        users: users.len() as u32,
        first_user: users.first().map(modulator_user_info),
    })
}

/// How programs see something that lists a modulator
pub(super) fn modulator_user_info(user: &ModulatorUser) -> ModulatorUserInfo {
    match user {
        ModulatorUser::Area(area) => ModulatorUserInfo::Area { cortical_area: area.to_base_64() },
        ModulatorUser::Mapping { source, destination } | ModulatorUser::LearnedMapping { source, destination } => {
            ModulatorUserInfo::Connection { src_cortical_area: source.to_base_64(), dst_cortical_area: destination.to_base_64() }
        }
    }
}

/// Deletes several areas. All are checked first, so one that can't go refuses all
async fn delete_several_cortical_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_ids: &[CorticalIdentifierBase64],
) -> Result<DeleteMultiCorticalAreaFeagiRequestMessageResponse, DeleteMultiCorticalAreaFeagiRequestMessageError> {
    use DeleteMultiCorticalAreaFeagiRequestMessageError as Error;
    if cortical_ids.is_empty() {
        return Err(Error::InvalidInput);
    }
    let mut asked: Vec<&CorticalIdentifierBase64> = Vec::with_capacity(cortical_ids.len());
    let mut ids: Vec<CorticalIdentifier> = Vec::with_capacity(cortical_ids.len());
    for cortical_id in cortical_ids {
        let id = find_cortical_id(graph, cortical_id).ok_or(Error::CorticalAreaNotFound)?;
        // The same area twice counts once
        if !ids.contains(&id) {
            ids.push(id);
            asked.push(cortical_id);
        }
    }
    let without_driver = graph.delete_cortical_areas(&ids).await.map_err(|error| match error {
        DeleteCorticalAreasError::EmptyList => Error::InvalidInput,
        DeleteCorticalAreasError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        DeleteCorticalAreasError::CoreAreaNotDeletable(_) => Error::CoreAreaNotDeletable,
        DeleteCorticalAreasError::TwinBelongsToMemory(_) => Error::TwinBelongsToMemory,
        DeleteCorticalAreasError::AreaBelongsToModulator { .. } | DeleteCorticalAreasError::ModulatorUsedElsewhere { .. } => Error::AreaBelongsToModulator,
        DeleteCorticalAreasError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        DeleteCorticalAreasError::AreaOwned(_) => Error::AreaOwned,
        DeleteCorticalAreasError::EngineDamaged => Error::EngineDamaged,
        DeleteCorticalAreasError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    Ok(DeleteMultiCorticalAreaFeagiRequestMessageResponse {
        message: format!("Deleted {} cortical areas", asked.len()),
        cortical_ids: asked.iter().map(|id| id.as_str()).collect::<Vec<_>>().join(", "),
        modulators_without_driver: modulators_without_driver(graph, &without_driver),
    })
}

pub(super) fn move_groups<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateMoveGroupsFeagiRequestMessage,
) -> Result<CreateMoveGroupsFeagiRequestMessageResponse, CreateMoveGroupsFeagiRequestMessageError> {
    use CreateMoveGroupsFeagiRequestMessageError as Error;
    if request.moves.is_empty() {
        return Err(Error::InvalidInput);
    }
    let moves = request
        .moves
        .iter()
        .map(|area| Ok((find_cortical_id(graph, &area.cortical_id).ok_or(Error::CorticalAreaNotFound)?, area.group_id)))
        .collect::<Result<Vec<(CorticalIdentifier, u16)>, Error>>()?;
    let changed = move_and_record(graph, changes, None, &moves).map_err(|error| match error {
        MoveGroupsError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        MoveGroupsError::NotOfAUnit(_) => Error::NotOfAUnit,
        MoveGroupsError::ListedTwice(_) => Error::ListedTwice,
        MoveGroupsError::GroupTaken(_) => Error::GroupTaken,
        MoveGroupsError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        MoveGroupsError::AreaOwned(_) => Error::AreaOwned,
    })?;
    Ok(CreateMoveGroupsFeagiRequestMessageResponse {
        moved: changed.iter().map(|id| MovedGroupArea { old_id: id.to_base_64(), new_id: id.to_base_64() }).collect(),
    })
}

/// Moves the areas an edit gives another group, all or none
fn move_edited_groups<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    group_id: Option<GenomeChangeID>,
    moves: &[(CorticalIdentifier, u16)],
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    move_and_record(graph, changes, group_id, moves).map(drop).map_err(|error| match error {
        MoveGroupsError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        MoveGroupsError::NotOfAUnit(_) => Error::NotOfAUnit,
        MoveGroupsError::ListedTwice(_) => Error::ListedTwice,
        MoveGroupsError::GroupTaken(_) => Error::GroupTaken,
        MoveGroupsError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        MoveGroupsError::AreaOwned(_) => Error::AreaOwnedGroup,
    })
}

fn group_number(group: WrittenNumber) -> Result<u16, EditCorticalAreaFeagiRequestMessageError> {
    u16::try_from(group.0).map_err(|_| EditCorticalAreaFeagiRequestMessageError::InvalidInput)
}

/// The 2D position, if both axes were given
fn position_2d_if_defined(coordinates: Option<[Option<i32>; 2]>) -> Option<GenomeObjectCoordinate2D> {
    let [Some(x), Some(y)] = coordinates? else { return None };
    Some(GenomeObjectCoordinate2D::new_from_array([i64::from(x), i64::from(y)]))
}

/// The neural parameters of an area once `changes` are applied. None if it has no neural changes
fn edited_neural_properties<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<Option<NMEnum<NMCorticalPropertiesTag>>, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    if let Some(mut properties) = memory_properties(graph, cortical_id) {
        if !has_neural_changes(changes) && !has_memory_changes(changes) {
            return Ok(None);
        }
        let (area, _) = graph.get_cortical_area(cortical_id).ok_or(Error::CorticalAreaNotFound)?;
        apply_memory_changes(&mut properties, changes, memory_slots(area))?;
        return Ok(Some(NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties))));
    }
    if !has_neural_changes(changes) {
        return Ok(None);
    }
    let mut properties = legacy_properties(graph, cortical_id).ok_or(Error::UnsupportedNeuronModel)?;
    apply_neural_changes(&mut properties, changes).ok_or(Error::InvalidInput)?;
    Ok(Some(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties))))
}

/// Everything that can be known about a change before anything is changed, so a refusal changes nothing. `earlier` are the changes the
/// same edit makes to the area before
async fn check_cortical_area_changes<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
    earlier: Option<&CorticalAreaChanges>,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    if let Some(properties) = edited_neural_properties(graph, cortical_id, changes)? {
        if CSTProcessingModulatorDriver::owns_cortical_identifier(cortical_id) && !has_no_timing_of_its_own(&properties) {
            return Err(EditCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator);
        }
    }
    refuse_out_of_range(graph, cortical_id, changes)?;
    // Patterns of another length never match again, so the memories go
    if let (Some(depth), Some(properties)) = (changes.temporal_depth, memory_properties(graph, cortical_id)) {
        if depth != u32::from(properties.cortical_properties.temporal_depth.get()) {
            // The connectome looks again when it sets the depth, as one can be learned until then
            let report = graph.query_memory_area(cortical_id).await.map_err(|_| EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed)?;
            if report.is_none_or(|report| report.memories > 0) {
                if graph.memories_forgotten_with_depth(cortical_id).len() > MOST_AREAS_PER_RESIZE {
                    return Err(EditCorticalAreaFeagiRequestMessageError::ResizeTooManyAreas { most: MOST_AREAS_PER_RESIZE as u32 });
                }
                if resize_memories(changes.forget_memories) == ResizeMemories::Refuse {
                    return Err(memories_to_forget_for_depth(graph, cortical_id).await);
                }
            }
        }
    }
    let (area, _) = graph.get_cortical_area(cortical_id).ok_or(EditCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)?;
    if changes.neurons_per_voxel.is_some_and(|density| density != dimensions_and_density(area).1) {
        return Err(EditCorticalAreaFeagiRequestMessageError::DensityNotSupported);
    }
    check_requested_size(graph, cortical_id, changes).await?;
    requested_leak(graph, cortical_id, changes, earlier)?;
    requested_hold(graph, cortical_id, changes)?;
    if let Some(modulators) = requested_modulators(graph, changes)? {
        graph.check_area_modulators(cortical_id, &modulators).map_err(modulators_error)?;
    }
    Ok(())
}

/// Refuses values outside their limits, naming them. One the area has already is let through, as an older genome can hold such a value and
/// programs send back what they read
fn refuse_out_of_range<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    let outside = values_out_of_range(changes);
    if outside.is_empty() {
        return Ok(());
    }
    let area = cortical_area_info(graph, cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    // Compared as the 32 bits that are held. One that is no number at all is never kept. Nor is a lifespan setting: a memory area never
    // holds one above its limit, and one just past it would round to the limit
    let is_kept = |name: &str, now: f64, value: f64| !LIFESPAN_KEYS.contains(&name) && now.is_finite() && now as f32 == value as f32;
    let names: Vec<&str> = outside.into_iter().filter(|(name, value, held)| !is_kept(name, held(&area), *value)).map(|(name, ..)| name).collect();
    if names.is_empty() {
        return Ok(());
    }
    Err(Error::OutOfRange(field_names(&names)))
}

/// What an edit accepts. For one area only what it has, with the values as reading the area gives them
fn parameter_schema<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    request: &ReadParameterSchemaFeagiRequestMessage,
) -> Result<ReadParameterSchemaFeagiRequestMessageResponse, ReadParameterSchemaFeagiRequestMessageError> {
    use ReadParameterSchemaFeagiRequestMessageError as Error;
    let categories = AREA_PARAMETER_CATEGORIES.to_vec();
    let mut parameters = area_parameters();
    let Some(id) = &request.cortical_id else {
        return Ok(ReadParameterSchemaFeagiRequestMessageResponse { cortical_id: None, area_group: None, categories, parameters });
    };
    let cortical_id = find_cortical_id(graph, id).ok_or(Error::CorticalAreaNotFound)?;
    let area = cortical_area_info(graph, &cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    let area_group = area.cortical_group.clone();
    // Not every core area has neurons of the kind these are for
    let memory = memory_properties(graph, &cortical_id);
    let has_neural = memory.is_some() || legacy_properties(graph, &cortical_id).is_some();
    let has_modulators = graph.can_have_modulators(&cortical_id);
    let modulators = area.properties.modulators.clone().unwrap_or_default();
    parameters.retain(|parameter| {
        let is_neural = matches!(parameter.category, AreaParameterCategory::NeuronFiring | AreaParameterCategory::PostSynapticPotential);
        parameter.applies_to.contains(&area_group) && (has_neural || !is_neural) && (has_modulators || parameter.key != "modulators")
    });
    if let (Some(memory), Some((area, _))) = (memory, graph.get_cortical_area(&cortical_id)) {
        let slots = memory_slots(area);
        let is_uncapped = memory.cortical_properties.most_neurons.is_none();
        narrow_to_memory_area(&mut parameters, slots, is_uncapped || slots as usize >= MEMORIES_OF_AN_UNCAPPED_AREA);
    }
    for parameter in &mut parameters {
        // Reading an area gives its modulators among the properties, and only if it has some
        parameter.current_value = Some(match parameter.key.as_str() {
            "modulators" => AreaParameterValue::Texts(modulators.clone()),
            key => current_value(&area, key),
        });
    }
    Ok(ReadParameterSchemaFeagiRequestMessageResponse { cortical_id: Some(id.clone()), area_group: Some(area_group), categories, parameters })
}

/// What reading the area gives for a parameter. Not known if the area has none
fn current_value(area: &CorticalAreaInfo, key: &str) -> AreaParameterValue {
    use AreaParameterValue::{Decimal, Flag, NotKnown, Text, Triple, Whole, WholePair, WholeTriple};
    let whole = |value: u32| Whole(value.into());
    let whole_triple = |value: [u32; 3]| WholeTriple(value.map(i64::from));
    match key {
        "cortical_name" => Text(area.cortical_name.clone()),
        "visible" => Flag(area.visible),
        // Properties leave it out while there is none
        "cortical_sub_group" => Text(area.cortical_sub_group.clone().unwrap_or_default()),
        "coordinates_3d" => WholeTriple(area.coordinates_3d.map(i64::from)),
        "coordinates_2d" => WholePair(area.coordinates_2d),
        "cortical_dimensions" => whole_triple(area.cortical_dimensions),
        "cortical_dimensions_per_device" => area.cortical_dimensions_per_device.map_or(NotKnown, whole_triple),
        "dev_count" => area.dev_count.map_or(NotKnown, whole),
        "neurons_per_voxel" => whole(area.neurons_per_voxel),
        "neuron_init_lifespan" => whole(area.neuron_init_lifespan),
        "neuron_lifespan_growth_rate" => Decimal(area.neuron_lifespan_growth_rate),
        "neuron_longterm_mem_threshold" => whole(area.neuron_longterm_mem_threshold),
        "temporal_depth" => area.temporal_depth.map_or(NotKnown, whole),
        "memory_neuron_cap" => area.memory_neuron_cap.map_or(NotKnown, whole),
        "ltm_eviction" => area.ltm_eviction.map_or(NotKnown, |eviction| {
            Text(match eviction {
                LongTermEviction::LeastRecentlyUsed => "lru".to_string(),
                LongTermEviction::Never => "none".to_string(),
            })
        }),
        "neuron_fire_threshold" => Decimal(area.neuron_fire_threshold),
        "neuron_fire_threshold_increment" => Triple(area.neuron_fire_threshold_increment),
        "neuron_firing_threshold_limit" => Decimal(area.neuron_firing_threshold_limit),
        "neuron_refractory_period" => whole(area.neuron_refractory_period),
        "neuron_leak_coefficient" => Decimal(area.neuron_leak_coefficient),
        "neuron_leak_variability" => Decimal(area.neuron_leak_variability),
        "neuron_consecutive_fire_count" => whole(area.neuron_consecutive_fire_count),
        "neuron_snooze_period" => whole(area.neuron_snooze_period),
        "neuron_mp_charge_accumulation" => Flag(area.neuron_mp_charge_accumulation),
        "neuron_excitability" => Decimal(area.neuron_excitability),
        "neuron_post_synaptic_potential" => Decimal(area.neuron_post_synaptic_potential),
        "neuron_post_synaptic_potential_max" => Decimal(area.neuron_post_synaptic_potential_max),
        "neuron_degeneracy_coefficient" => Decimal(area.neuron_degeneracy_coefficient),
        "neuron_psp_uniform_distribution" => Flag(area.neuron_psp_uniform_distribution),
        "neuron_mp_driven_psp" => Flag(area.neuron_mp_driven_psp),
        _ => NotKnown,
    }
}

/// What the size asked for comes to. None if none was. If memories would be forgotten without a go, the refusal says which
async fn check_requested_size<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<Option<(RequestedSize, ResizeNeeded)>, EditCorticalAreaFeagiRequestMessageError> {
    let Some(size) = requested_size(graph, cortical_id, changes)? else { return Ok(None) };
    let (dimensions, channels) = size;
    match graph.check_resize(cortical_id, dimensions, channels, changes.neurons_per_voxel, resize_memories(changes.forget_memories)) {
        Ok(needed) => Ok(Some((size, needed))),
        Err(ResizeCorticalAreaError::ResizeForgetsMemories(_)) => Err(memories_to_forget(graph, cortical_id).await),
        Err(error) => Err(resize_error(error)),
    }
}

/// Memory areas only forget if the caller says so
fn resize_memories(forget_memories: Option<bool>) -> ResizeMemories {
    match forget_memories {
        Some(true) => ResizeMemories::Forget,
        Some(false) | None => ResizeMemories::Refuse,
    }
}

/// The refusal of a resize that makes memory areas forget, with how many memories each holds now
async fn memories_to_forget<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, cortical_id: &CorticalIdentifier) -> EditCorticalAreaFeagiRequestMessageError {
    let forgetting = graph.memories_forgotten_with(cortical_id);
    forgetting_refusal(graph, &forgetting).await
}

/// [`memories_to_forget`] for memory areas found already
async fn forgetting_refusal<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, forgetting: &[ForgettingMemoryArea]) -> EditCorticalAreaFeagiRequestMessageError {
    match memory_areas_to_forget(graph, forgetting).await {
        Ok((memory_areas, not_listed)) => EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories { memory_areas, not_listed },
        Err(error) => error,
    }
}

/// The refusal of a temporal depth that makes memory areas forget, with how many memories each holds now
async fn memories_to_forget_for_depth<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, cortical_id: &CorticalIdentifier) -> EditCorticalAreaFeagiRequestMessageError {
    let forgetting = graph.memories_forgotten_with_depth(cortical_id);
    match memory_areas_to_forget(graph, &forgetting).await {
        Ok((memory_areas, not_listed)) => EditCorticalAreaFeagiRequestMessageError::TemporalDepthForgetsMemories { memory_areas, not_listed },
        Err(error) => error,
    }
}

/// As many as a refusal has room for, with how many memories each holds now, and how many more there are
async fn memory_areas_to_forget<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    forgetting: &[ForgettingMemoryArea],
) -> Result<(heapless::Vec<MemoryAreaToForget, MOST_MEMORY_AREAS_LISTED>, u32), EditCorticalAreaFeagiRequestMessageError> {
    let mut memory_areas = heapless::Vec::new();
    for area in forgetting.iter().take(MOST_MEMORY_AREAS_LISTED) {
        let Ok(Some(report)) = graph.query_memory_area(&area.memory).await else {
            return Err(EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed);
        };
        let _ = memory_areas.push(MemoryAreaToForget {
            cortical_id: area.memory.to_base_64(),
            memories: report.memories,
            twin: area.twin.map(|twin| twin.to_base_64()),
            learned_directly: area.learned_directly,
        });
    }
    let not_listed = u32::try_from(forgetting.len() - memory_areas.len()).unwrap_or(u32::MAX);
    Ok((memory_areas, not_listed))
}

/// Those of [`MEMORY_AREA_KEYS`] that count bursts of a memory's life
const LIFESPAN_KEYS: [&str; 3] = ["neuron_init_lifespan", "neuron_lifespan_growth_rate", "neuron_longterm_mem_threshold"];

/// Whether `changes` gives a value to `key`, one of the keys that not every kind of area has
fn gives(changes: &CorticalAreaChanges, key: &str) -> bool {
    match key {
        "neuron_init_lifespan" => changes.neuron_init_lifespan.is_some(),
        "neuron_lifespan_growth_rate" => changes.neuron_lifespan_growth_rate.is_some(),
        "neuron_longterm_mem_threshold" => changes.neuron_longterm_mem_threshold.is_some(),
        "temporal_depth" => changes.temporal_depth.is_some(),
        "memory_neuron_cap" => changes.memory_neuron_cap.is_some(),
        "ltm_eviction" => changes.ltm_eviction.is_some(),
        "firing_threshold_increment_x" => changes.firing_threshold_increment_x.is_some(),
        "firing_threshold_increment_y" => changes.firing_threshold_increment_y.is_some(),
        "firing_threshold_increment_z" => changes.firing_threshold_increment_z.is_some(),
        "neuron_constant_leak" => changes.neuron_constant_leak.is_some(),
        "neuron_leak_homeostat" => matches!(changes.neuron_leak_homeostat, Some(Some(_))),
        "neuron_fire_threshold_increment" => changes.neuron_fire_threshold_increment.is_some(),
        "neuron_leak_coefficient" => changes.neuron_leak_coefficient.is_some(),
        "neuron_leak_variability" => changes.neuron_leak_variability.is_some(),
        "neuron_mp_charge_accumulation" => changes.neuron_mp_charge_accumulation.is_some(),
        "neuron_excitability" => changes.neuron_excitability.is_some(),
        "neuron_post_synaptic_potential_max" => changes.neuron_post_synaptic_potential_max.is_some(),
        "neuron_degeneracy_coefficient" => changes.neuron_degeneracy_coefficient.is_some(),
        _ => false,
    }
}

/// The keys that are not known and not null
pub(super) fn given_keys(unknown: &UnknownKeys) -> impl Iterator<Item = &str> {
    unknown.0.iter().filter(|(_, value)| **value == Unread::Given).map(|(key, _)| key.as_str())
}

/// Refuses keys that can't be changed, naming them: `unknown`, and those of `changes` that this kind of area doesn't have
pub(super) fn refuse_other_fields<'a, FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
    unknown: impl Iterator<Item = &'a str>,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    let foreign: &[&str] = if memory_properties(graph, cortical_id).is_some() { &KEYS_NOT_OF_MEMORY_AREAS } else { &MEMORY_AREA_KEYS };
    let is_sensor = graph
        .get_cortical_area(cortical_id)
        .and_then(|(area, _)| area.get_unit_area())
        .is_some_and(|unit_area| matches!(unit_area.role(), UnitAreaRole::Sensor { .. }));
    let not_sensor = changes.sensory_hold_last_frame.is_some() && !is_sensor;
    let mut names: Vec<&str> = unknown.collect();
    names.extend(foreign.iter().copied().filter(|key| gives(changes, key)));
    if not_sensor {
        names.push("sensory_hold_last_frame");
    }
    if names.is_empty() {
        return Ok(());
    }
    names.sort_unstable();
    Err(Error::FieldsNotSupported(field_names(&names)))
}

/// The names separated by commas. Those that don't fit are counted at the end
fn field_names(names: &[&str]) -> FieldNames {
    /// Enough for the count at the end
    const COUNT_BYTES: usize = " and 4294967295 more".len();
    let mut text = FieldNames::new();
    for (index, name) in names.iter().enumerate() {
        let separator = if index == 0 { "" } else { ", " };
        let left = names.len() - index;
        // The last name needs no room for a count after it
        let kept_free = if left == 1 { 0 } else { COUNT_BYTES };
        if text.len() + separator.len() + name.len() + kept_free > text.capacity() {
            let _ = match index {
                0 => write!(text, "{left} with long names"),
                _ => write!(text, " and {left} more"),
            };
            break;
        }
        let _ = write!(text, "{separator}{name}");
    }
    text
}

/// The modulators asked for, if any were. An error if the genome has none of one of the names
fn requested_modulators<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    changes: &CorticalAreaChanges,
) -> Result<Option<Vec<ModulatorID>>, EditCorticalAreaFeagiRequestMessageError> {
    match &changes.modulators {
        None => Ok(None),
        Some(names) => graph.modulators_named(names).map(Some).ok_or(EditCorticalAreaFeagiRequestMessageError::UnknownModulator),
    }
}

fn modulators_error<FIQ: FeagiIndexQuantization>(error: EditModulatorError<FIQ>) -> EditCorticalAreaFeagiRequestMessageError {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    match error {
        EditModulatorError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        EditModulatorError::ModulatorNotFound(_) | EditModulatorError::List(ModulatorListError::Unknown(_)) => Error::UnknownModulator,
        EditModulatorError::List(ModulatorListError::ListedTwice(_) | ModulatorListError::WrongTarget(_)) => Error::InvalidModulators,
        EditModulatorError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        EditModulatorError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
        // The others are not about the list of an area
        EditModulatorError::Connectome(_)
        | EditModulatorError::InUse { .. }
        | EditModulatorError::KindInUse { .. }
        | EditModulatorError::NameTaken
        | EditModulatorError::InvalidCorticalID(_)
        | EditModulatorError::CollidingCorticalID(_)
        | EditModulatorError::CollidingModulatorID(_)
        | EditModulatorError::HasDriver
        | EditModulatorError::AreaDrivesAnother(_)
        | EditModulatorError::LearningIntoRewardDriver(_) => Error::ConnectomeEditFailed,
    }
}

/// The dimensions of an area, and its number of channels if that was given
type RequestedSize = ([u32; 3], Option<NonZeroU16>);

/// The dimensions asked for, if any, and the number of channels if that was too. For a sensor or motor area the dimensions can be asked for
/// by those of one channel, by the number of channels, or both. An error if any were not whole numbers
fn requested_size<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<Option<RequestedSize>, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    let whole = |dimensions: &Option<CorticalDimensions>| match dimensions {
        None => Ok(None),
        Some(dimensions) => dimensions.as_arr().map(Some).ok_or(Error::InvalidInput),
    };
    let total = whole(&changes.cortical_dimensions)?;
    let per_channel = whole(&changes.cortical_dimensions_per_device)?;
    let channels = match changes.dev_count {
        None => None,
        Some(count) => Some(channel_count(count).ok_or(Error::InvalidDeviceCount)?),
    };
    if per_channel.is_none() && channels.is_none() {
        return Ok(total.map(|total| (total, None)));
    }
    let (area, _) = graph.get_cortical_area(cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    let unit_area = area.get_unit_area().ok_or(Error::AreaHasNoChannels)?;
    if let (None, Some(total)) = (per_channel, total) {
        return Ok(Some((total, channels)));
    }
    let channels = channels.or(unit_area.channels()).ok_or(Error::ChannelsUnknown)?;
    let [x, y, z] = per_channel.or_else(|| dimensions_per_channel(area)).ok_or(Error::ChannelsUnknown)?;
    let width = x.checked_mul(u32::from(channels.get())).ok_or(Error::InvalidInput)?;
    if total.is_some_and(|total| total != [width, y, z]) {
        return Err(Error::SizesDisagree);
    }
    Ok(Some(([width, y, z], Some(channels))))
}

fn channel_count(count: u32) -> Option<NonZeroU16> {
    u16::try_from(count).ok().and_then(NonZeroU16::new)
}

/// The dimensions of one channel of an area of a unit. None for any other area, if the number of channels is not known, or if they can't
/// share the width evenly
fn dimensions_per_channel<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> Option<[u32; 3]> {
    let channels = u32::from(area.get_unit_area()?.channels()?.get());
    let [x, y, z] = dimensions_and_density(area).0.as_arr();
    (x % channels == 0).then_some([x / channels, y, z])
}

/// The megabytes the brain would need, and the most it may, if that is why the connectome refused
fn too_large<FIQ: FeagiIndexQuantization>(error: &GenomeConnectomeEditError<FIQ>) -> Option<(u64, u64)> {
    let GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes, most_bytes })) = error else {
        return None;
    };
    // Rounded up, so a brain that is refused never shows as fitting
    Some((needed_bytes.div_ceil(1 << 20), most_bytes.div_ceil(1 << 20)))
}

fn properties_error<FIQ: FeagiIndexQuantization>(error: SetCorticalPropertiesError<FIQ>) -> EditCorticalAreaFeagiRequestMessageError {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    match error {
        SetCorticalPropertiesError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        SetCorticalPropertiesError::TimingBelongsToModulator(_) => EditCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator,
        SetCorticalPropertiesError::MismatchedNeuronModel(_) => Error::UnsupportedNeuronModel,
        SetCorticalPropertiesError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
        SetCorticalPropertiesError::Connectome(error) => match too_large(&error) {
            Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
            None => Error::ConnectomeEditFailed,
        },
    }
}

fn resize_error<FIQ: FeagiIndexQuantization>(error: ResizeCorticalAreaError<FIQ>) -> EditCorticalAreaFeagiRequestMessageError {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    match error {
        ResizeCorticalAreaError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        ResizeCorticalAreaError::CoreAreaNotResizable(_) => Error::CoreAreaNotResizable,
        ResizeCorticalAreaError::ResizeAreaFeedsMemory(_) => Error::ResizeAreaFeedsMemory,
        // `memories_to_forget` says which. It is asked for whenever the check refuses, and only what passed the check is resized
        ResizeCorticalAreaError::ResizeForgetsMemories(_) => Error::ResizeForgetsMemories { memory_areas: heapless::Vec::new(), not_listed: 0 },
        ResizeCorticalAreaError::TooManyAreas(_) => Error::ResizeTooManyAreas { most: MOST_AREAS_PER_RESIZE as u32 },
        ResizeCorticalAreaError::MismatchedNeuronModel(_) => Error::UnsupportedNeuronModel,
        ResizeCorticalAreaError::UnitAreaNotResizable(_) => Error::UnitAreaNotResizable,
        ResizeCorticalAreaError::AreaHasNoChannels(_) => Error::AreaHasNoChannels,
        ResizeCorticalAreaError::ChannelsUnknown(_) => Error::ChannelsUnknown,
        ResizeCorticalAreaError::ChannelsDontDivideWidth { width, channels } => Error::ChannelsDontDivideWidth { width, channels },
        ResizeCorticalAreaError::UnitRefused(error) => Error::UnitRefused(error),
        ResizeCorticalAreaError::AreaBelongsToModulator(_) => Error::AreaBelongsToModulator,
        ResizeCorticalAreaError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        ResizeCorticalAreaError::AreaOwned(_) => Error::AreaOwned,
        ResizeCorticalAreaError::InvalidDimensions | ResizeCorticalAreaError::RuleCannotSpawnMapper => Error::InvalidInput,
        ResizeCorticalAreaError::DensityNotSupported => Error::DensityNotSupported,
        ResizeCorticalAreaError::TooManySynapses => Error::TooManySynapses,
        ResizeCorticalAreaError::EngineDamaged => Error::EngineDamaged,
        // Whatever refused it, as learned weights may be gone, which the caller has to be told. The log says what refused it
        ResizeCorticalAreaError::TakenBack(_) => Error::ResizeTakenBack,
        // Also when the limit refused it: the brain was changed and no longer runs, which "too big" does not say
        ResizeCorticalAreaError::NotTakenBack(_) => Error::ConnectomeEditFailed,
        ResizeCorticalAreaError::Connectome(error) => match too_large(&error) {
            Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
            None if matches!(&error, GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::TooManySynapses))) => Error::TooManySynapses,
            None => Error::ConnectomeEditFailed,
        },
    }
}

/// Applies a change: checks first, then neural parameters and dimensions in one step, then modulators, then genome-only fields.
async fn change_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
    done: &mut StepsDone,
) -> Result<ResizedForMemories, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;

    check_cortical_area_changes(graph, cortical_id, changes, None).await?;
    let size = check_requested_size(graph, cortical_id, changes).await?;
    let mut properties = edited_neural_properties(graph, cortical_id, changes)?;
    // The leak besides the share goes with the other properties of the model
    if let Some(leak) = requested_leak(graph, cortical_id, changes, None)? {
        properties = Some(with_leak(graph, cortical_id, properties, leak).ok_or(Error::UnsupportedNeuronModel)?);
    }
    let with_the_size = match &size {
        Some((_, ResizeNeeded::Neurons(_))) => properties.take(),
        Some((_, ResizeNeeded::Nothing | ResizeNeeded::ChannelsOnly(_))) | None => None,
    };
    let carries_neural = with_the_size.is_some();
    let mut resized = ResizedForMemories::default();
    if let Some(properties) = properties {
        resized.forgotten = match graph.set_editable_cortical_properties(cortical_id, properties, resize_memories(changes.forget_memories)).await {
            Ok(forgotten) => forgotten,
            // One was learned since the check
            Err(SetCorticalPropertiesError::Connectome(GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(
                ConnectomeReshapeError::TemporalDepthForgetsMemories(_),
            )))) => return Err(memories_to_forget_for_depth(graph, cortical_id).await),
            Err(error) => return Err(properties_error(error)),
        };
        done.neural = true;
    }
    // A memory area, which has no size, never gets here with one that asks for something
    if let Some(((dimensions, channels), _)) = size {
        resized = graph
            .resize_cortical_area(cortical_id, dimensions, channels, changes.neurons_per_voxel, with_the_size, resize_memories(changes.forget_memories))
            .await
            .map_err(resize_error)?;
        done.size = true;
        done.neural |= carries_neural;
    }
    let hold = requested_hold(graph, cortical_id, changes)?;
    if let Some(modulators) = requested_modulators(graph, changes)? {
        graph.set_area_modulators(cortical_id, modulators).await.map_err(modulators_error)?;
    }

    // Only the genome knows of these
    let (area, _) = graph.cortical_areas.get_mut(cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    if let Some(unit_area) = hold {
        area.unit_area = Some(unit_area);
    }
    if let Some(name) = &changes.cortical_name {
        area.metadata.name = name.clone();
    }
    if let Some(coordinates) = &changes.coordinates_3d {
        area.positioning.position_3d = GenomeObjectCoordinate3D::new_from_array(coordinates.as_arr().map(i64::from));
    }
    if let Some(position) = position_2d_if_defined(changes.coordinates_2d) {
        area.positioning.position_2d = position;
    }
    if let Some(visible) = changes.visible {
        area.visible = visible;
    }
    if let Some(sub_group) = &changes.cortical_sub_group {
        area.sub_group = Some(sub_group.clone()).filter(|sub_group| !sub_group.is_empty());
    }
    Ok(resized)
}

/// What a resize did for memory areas, as the answer names it
fn forgotten_and_twins(resized: &ResizedForMemories) -> (Vec<ForgottenMemories>, Vec<CorticalIdentifierBase64>) {
    let forgotten = resized.forgotten.iter().map(|(memory, memories)| ForgottenMemories { cortical_id: memory.to_base_64(), memories: *memories });
    (forgotten.collect(), resized.twins.iter().map(|twin| twin.to_base_64()).collect())
}

/// Which steps of [`change_cortical_area`] the connectome has taken, in case a later one fails
#[derive(Clone, Copy, Default)]
struct StepsDone {
    neural: bool,
    size: bool,
}

/// What of `changes` was made by the steps taken
fn made_of(changes: &CorticalAreaChanges, done: StepsDone) -> CorticalAreaChanges {
    // Neuron properties are every key that no other step takes
    let mut made = match done.neural {
        true => CorticalAreaChanges {
            cortical_name: None,
            coordinates_3d: None,
            coordinates_2d: None,
            modulators: None,
            visible: None,
            cortical_sub_group: None,
            sensory_hold_last_frame: None,
            ..changes.clone()
        },
        false => CorticalAreaChanges::default(),
    };
    made.cortical_dimensions = changes.cortical_dimensions.clone().filter(|_| done.size);
    made.cortical_dimensions_per_device = changes.cortical_dimensions_per_device.clone().filter(|_| done.size);
    made.dev_count = changes.dev_count.filter(|_| done.size);
    made.neurons_per_voxel = changes.neurons_per_voxel.filter(|_| done.size);
    made.neuron_constant_leak = changes.neuron_constant_leak.filter(|_| done.neural);
    made.neuron_leak_homeostat = changes.neuron_leak_homeostat.filter(|_| done.neural);
    // Asked along with either step
    made.forget_memories = changes.forget_memories.filter(|_| done.size || done.neural);
    made
}

/// [`change_cortical_area`], recorded. A call that asks for no change makes no entry, and one that failed half way records what was made
// The error is that of the call, as of the function it wraps
#[allow(clippy::result_large_err)]
pub(super) async fn change_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    log: &mut ChangeLog,
    group_id: Option<GenomeChangeID>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<ResizedForMemories, EditCorticalAreaFeagiRequestMessageError> {
    let before = cortical_area_info(graph, cortical_id);
    let mut done = StepsDone::default();
    let result = change_cortical_area(graph, cortical_id, changes, &mut done).await;
    let mut made = match &result {
        Ok(_) => changes.clone(),
        Err(_) => made_of(changes, done),
    };
    // Moves have entries of their own
    made.group_id = None;
    if !made.asks_nothing() {
        let operation = GenomeChangeOperation::UpdateCorticalArea { cortical_id: cortical_id.to_base_64(), changes: made.into() };
        let after = cortical_area_info(graph, cortical_id);
        log.record_in(group_id, operation, before.map(ChangeSnapshot::Area), after.map(ChangeSnapshot::Area));
    }
    result
}

async fn edit_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    log: &mut ChangeLog,
    edit: &CorticalAreaEdit,
) -> Result<CorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    let cortical_id = find_cortical_id(graph, &edit.cortical_id).ok_or(EditCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)?;
    refuse_other_fields(graph, &cortical_id, &edit.changes, given_keys(&edit.others))?;
    // A move and the other changes of one edit share a group
    let group_id = edit.changes.group_id.map(|_| ChangeLog::new_group());
    if let Some(group) = edit.changes.group_id {
        // All else is checked first, so that a refusal leaves the area where it is
        check_cortical_area_changes(graph, &cortical_id, &edit.changes, None).await?;
        move_edited_groups(graph, log, group_id, &[(cortical_id, group_number(group)?)])?;
    }
    let (forgotten_memories, resized_twins) = forgotten_and_twins(&change_and_record(graph, log, group_id, &cortical_id, &edit.changes).await?);
    let removed: u64 = forgotten_memories.iter().map(|memory| u64::from(memory.memories)).sum();
    Ok(CorticalAreaEdited {
        // The old core's text, which programs may compare against
        message: "Cortical area updated".to_string(),
        cortical_id: edit.cortical_id.clone(),
        previous_cortical_id: edit.cortical_id.to_string(),
        forgotten_memories,
        resized_twins,
        memory_neurons_removed: (removed > 0).then(|| removed.to_string()),
        memory_neurons_removed_reason: (removed > 0).then(|| "pattern shape changed (temporal depth, upstream set or MP encoding); neurons that no longer fit were removed".to_string()),
    })
}

async fn reset_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditResetFeagiRequestMessage,
) -> Result<EditResetFeagiRequestMessageResponse, EditResetFeagiRequestMessageError> {
    use EditResetFeagiRequestMessageError as Error;
    if request.area_list.is_empty() {
        return Err(Error::EmptyAreaList);
    }
    let areas: Vec<CorticalIdentifier> = request
        .area_list
        .iter()
        .map(|id| CorticalIdentifierBase64::try_from_str(id).ok().and_then(|id| find_cortical_id(graph, &id)))
        .collect::<Option<_>>()
        .ok_or(Error::CorticalAreaNotFound)?;
    let counts = graph.reset_areas(&areas).await.map_err(|error| match error {
        AreaResetError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        AreaResetError::EngineDamaged => Error::EngineDamaged,
        AreaResetError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    let results = areas
        .iter()
        .zip(counts)
        .filter_map(|(area, neurons_reset)| {
            let (_, context) = graph.get_cortical_areas().get(area)?;
            Some(CorticalAreaResetItem { cortical_idx: context.cortical_area_index.quant_to_u32_unchecked(), neurons_reset })
        })
        .collect();
    Ok(EditResetFeagiRequestMessageResponse { message: "ok".to_string(), results })
}

/// Checks every edit first, so only the connectome failing one can leave just some areas edited
async fn edit_multiple_cortical_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    log: &mut ChangeLog,
    edit: &MultiCorticalAreaEdit,
) -> Result<MultiCorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;

    if edit.cortical_id_list.is_empty() {
        return Err(Error::InvalidInput);
    }
    let mut edits: Vec<(CorticalIdentifier, CorticalAreaChanges)> = Vec::with_capacity(edit.cortical_id_list.len());
    let mut moves: Vec<(CorticalIdentifier, u16)> = Vec::new();
    for id in &edit.cortical_id_list {
        let cortical_id = find_cortical_id(graph, id).ok_or(Error::CorticalAreaNotFound)?;
        let shared_others = edit
            .per_area_changes
            .iter()
            .filter(|(key, entry)| !matches!(entry, PerAreaEntry::Other(Unread::Null)) && !edit.cortical_id_list.iter().any(|id| id.as_str() == key.as_str()))
            .map(|(key, _)| key.as_str());
        refuse_other_fields(graph, &cortical_id, &edit.shared_changes, shared_others)?;
        let mut group = edit.shared_changes.group_id;
        edits.push((cortical_id, edit.shared_changes.clone()));
        // After the shared changes, so that these override them
        if let Some(entry) = edit.per_area_changes.get(id.as_str()) {
            let PerAreaEntry::Own(own) = entry else {
                return Err(Error::InvalidInput);
            };
            refuse_other_fields(graph, &cortical_id, &own.changes, given_keys(&own.others))?;
            group = own.changes.group_id.or(group);
            edits.push((cortical_id, own.changes.clone()));
        }
        if let Some(group) = group {
            moves.push((cortical_id, group_number(group)?));
        }
    }
    for (at, (cortical_id, changes)) in edits.iter().enumerate() {
        // An area's own changes stand right after the shared ones
        let earlier = at.checked_sub(1).map(|before| &edits[before]).filter(|(before, _)| before == cortical_id).map(|(_, changes)| changes);
        check_cortical_area_changes(graph, cortical_id, changes, earlier).await?;
    }

    // All at once, so that two areas can swap
    let group_id = ChangeLog::new_group();
    move_edited_groups(graph, log, Some(group_id), &moves)?;

    // TODO send these to the connectome together. Currently each waits for its own reply, and resumes
    //  the connectome after
    let mut all = ResizedForMemories::default();
    for (cortical_id, changes) in &edits {
        all.add(change_and_record(graph, log, Some(group_id), cortical_id, changes).await?);
    }
    let (forgotten_memories, resized_twins) = forgotten_and_twins(&all);

    Ok(MultiCorticalAreaEdited {
        message: format!("Updated {} cortical areas", edit.cortical_id_list.len()),
        cortical_ids: edit.cortical_id_list.iter().map(|id| id.as_str()).collect::<Vec<_>>().join(", "),
        forgotten_memories,
        resized_twins,
    })
}

/// If anything given is a property of the neuron model, so also has to be changed in the connectome
fn has_neural_changes(changes: &CorticalAreaChanges) -> bool {
    changes.neuron_fire_threshold.is_some()
        || changes.neuron_fire_threshold_increment.is_some()
        || changes.neuron_firing_threshold_limit.is_some()
        || changes.neuron_refractory_period.is_some()
        || changes.neuron_leak_coefficient.is_some()
        || changes.neuron_leak_variability.is_some()
        || changes.neuron_consecutive_fire_count.is_some()
        || changes.neuron_snooze_period.is_some()
        || changes.neuron_mp_charge_accumulation.is_some()
        || changes.neuron_excitability.is_some()
        || changes.neuron_post_synaptic_potential.is_some()
        || changes.neuron_post_synaptic_potential_max.is_some()
        || changes.neuron_degeneracy_coefficient.is_some()
        || changes.neuron_psp_uniform_distribution.is_some()
        || changes.neuron_mp_driven_psp.is_some()
        || changes.firing_threshold_increment_x.is_some()
        || changes.firing_threshold_increment_y.is_some()
        || changes.firing_threshold_increment_z.is_some()
}

/// If anything given is a setting only memory areas have
fn has_memory_changes(changes: &CorticalAreaChanges) -> bool {
    changes.neuron_init_lifespan.is_some()
        || changes.neuron_lifespan_growth_rate.is_some()
        || changes.neuron_longterm_mem_threshold.is_some()
        || changes.temporal_depth.is_some()
        || changes.memory_neuron_cap.is_some()
        || changes.ltm_eviction.is_some()
}

/// How many memories an area has room for
fn memory_slots<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> u32 {
    match area.neurogenesis.get_layout_cortical_context() {
        CorticalLayoutContextEnum::Linear(slots) => slots.quant_to_u32_unchecked(),
        CorticalLayoutContextEnum::Voxel(_) => 0,
    }
}

/// Writes the settings given over those of a memory area with room for `slots` memories. What a memory area doesn't have is left out, as
/// [`refuse_other_fields`] found it to ask for nothing
fn apply_memory_changes(
    properties: &mut NeuronModelEditableCorticalProperties<NMFeagiLegacyMemoryQuantStandard32Bit>,
    changes: &CorticalAreaChanges,
    slots: u32,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    let potential = |value: f64| {
        let value = value as f32;
        value.is_finite().then(|| CorticalAreaNeuronPotential::new(value)).ok_or(Error::InvalidInput)
    };
    let bursts = |value: u32| u16::try_from(value).map_err(|_| Error::InvalidInput);
    let rest = |value: u32| bursts(value).map(|value| memory_wrapped::Period::new(f32::from(value)));
    // Above what a period counts exactly is refused before this
    let lifespan = |value: u32| memory_wrapped::Period::new(value as f32);
    let at_least_1 = |value: u32| (value != 0).then(|| lifespan(value)).ok_or(Error::InvalidInput);

    let NeuronModelEditableCorticalProperties { universal_properties: universal, cortical_properties: model, .. } = properties;
    if let Some(psp) = changes.neuron_post_synaptic_potential {
        universal.cortical_level_psp = potential(psp)?;
    }
    if let Some(is_uniform) = changes.neuron_psp_uniform_distribution {
        universal.is_psp_uniform = is_uniform;
    }
    if let Some(is_driven) = changes.neuron_mp_driven_psp {
        universal.is_psp_using_neuron_potential = is_driven;
    }

    if let Some(threshold) = changes.neuron_fire_threshold {
        model.recall_threshold = potential(threshold)?;
    }
    if let Some(limit) = changes.neuron_firing_threshold_limit {
        model.recall_threshold_limit = potential(limit)?;
    }
    if let Some(period) = changes.neuron_refractory_period {
        model.refractory_period = rest(period)?;
    }
    if let Some(count) = changes.neuron_consecutive_fire_count {
        model.consecutive_fire_limit = bursts(count)?;
    }
    if let Some(period) = changes.neuron_snooze_period {
        model.snooze_period = rest(period)?;
    }

    if let Some(lifespan) = changes.neuron_init_lifespan {
        model.initial_lifespan = at_least_1(lifespan)?;
    }
    if let Some(growth) = changes.neuron_lifespan_growth_rate {
        model.lifespan_growth = lifespan(growth);
    }
    if let Some(threshold) = changes.neuron_longterm_mem_threshold {
        model.longterm_threshold = at_least_1(threshold)?;
    }
    if let Some(depth) = changes.temporal_depth {
        model.temporal_depth = NonZeroU16::new(bursts(depth)?).ok_or(Error::InvalidInput)?;
    }
    if let Some(cap) = changes.memory_neuron_cap.map(|cap| Some(cap).filter(|cap| *cap != 0)) {
        // An area made with a cap has room for no more than that, so "no cap" would still be one
        let needs = cap.map_or(MEMORIES_OF_AN_UNCAPPED_AREA, |cap| cap as usize);
        if cap != model.most_neurons && needs > slots as usize {
            return Err(Error::NoRoomForMemoryCap { most: slots });
        }
        model.most_neurons = cap;
    }
    if let Some(eviction) = changes.ltm_eviction {
        model.makes_room = match eviction {
            LongTermEviction::LeastRecentlyUsed => true,
            LongTermEviction::Never => false,
        };
    }
    Ok(())
}

/// Writes the neural parameters given over `properties`. None if a value is too large for 32 bits
fn apply_neural_changes(
    properties: &mut NeuronModelEditableCorticalProperties<NMFeagiLegacyQuantStandard32Bit>,
    changes: &CorticalAreaChanges,
) -> Option<()> {
    /// Overwrites `target` if a value was given
    fn set(target: &mut CorticalAreaNeuronPotential<f32>, value: Option<f64>) -> Option<()> {
        if let Some(value) = value {
            let value = value as f32;
            *target = value.is_finite().then(|| CorticalAreaNeuronPotential::new(value))?;
        }
        Some(())
    }

    let NeuronModelEditableCorticalProperties { universal_properties: universal, cortical_properties: model, cortical_variance: variance } = properties;

    set(&mut universal.cortical_level_psp, changes.neuron_post_synaptic_potential)?;
    if let Some(is_uniform) = changes.neuron_psp_uniform_distribution {
        universal.is_psp_uniform = is_uniform;
    }
    if let Some(is_driven) = changes.neuron_mp_driven_psp {
        universal.is_psp_using_neuron_potential = is_driven;
    }

    set(&mut model.firing_threshold, changes.neuron_fire_threshold)?;
    set(&mut model.firing_threshold_limit, changes.neuron_firing_threshold_limit)?;
    set(&mut model.leak_coefficient, changes.neuron_leak_coefficient)?;
    set(&mut model.leak_variability, changes.neuron_leak_variability)?;
    set(&mut model.excitability, changes.neuron_excitability)?;
    set(&mut model.postsynaptic_current_max, changes.neuron_post_synaptic_potential_max)?;
    set(&mut model.degeneration, changes.neuron_degeneracy_coefficient)?;
    if let Some(period) = changes.neuron_refractory_period {
        model.refractory_period = Period::new(period as f32);
    }
    if let Some(period) = changes.neuron_snooze_period {
        model.snooze_period = Period::new(period as f32);
    }
    if let Some(count) = changes.neuron_consecutive_fire_count {
        model.consecutive_fire_count_max = count;
    }
    if let Some(is_accumulating) = changes.neuron_mp_charge_accumulation {
        model.is_accumulating_charge = is_accumulating;
    }

    if let Some([x, y, z]) = changes.neuron_fire_threshold_increment {
        set(&mut variance.firing_threshold_increment_x, Some(x))?;
        set(&mut variance.firing_threshold_increment_y, Some(y))?;
        set(&mut variance.firing_threshold_increment_z, Some(z))?;
    }
    set(&mut variance.firing_threshold_increment_x, changes.firing_threshold_increment_x)?;
    set(&mut variance.firing_threshold_increment_y, changes.firing_threshold_increment_y)?;
    set(&mut variance.firing_threshold_increment_z, changes.firing_threshold_increment_z)?;
    Some(())
}

/// The leak of an area besides its leak share once `earlier` and then `changes` are applied. None if they leave it as it is. Checked
/// against the leak share the area will have
fn requested_leak<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
    earlier: Option<&CorticalAreaChanges>,
) -> Result<Option<Option<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>>>, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    if changes.neuron_constant_leak.is_none() && changes.neuron_leak_homeostat.is_none() {
        return Ok(None);
    }
    let (area, _) = graph.get_cortical_area(cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    let properties = legacy_properties(graph, cortical_id).ok_or(Error::UnsupportedNeuronModel)?;
    let now = area.get_leak();
    let mut leak_share = properties.cortical_properties.leak_coefficient.quant_to_f64() as f32;
    let mut constant_leak = now.map_or(0.0, |now| now.constant_leak);
    let mut homeostat: Option<NeuronLeakHomeostat> = now.and_then(|now| now.homeostat).map(Into::into);
    for changes in earlier.into_iter().chain([changes]) {
        leak_share = changes.neuron_leak_coefficient.map_or(leak_share, |share| share as f32);
        constant_leak = changes.neuron_constant_leak.map_or(constant_leak, |leak| leak as f32);
        homeostat = match changes.neuron_leak_homeostat {
            None => homeostat,
            Some(None) => None,
            Some(Some(change)) => Some(change.applied_to(homeostat).ok_or(Error::InvalidInput)?),
        };
    }
    let homeostat = homeostat.map(LeakHomeostatSettings::try_from).transpose().map_err(|_| Error::InvalidInput)?;
    LeakRegulationSettings { constant_leak, homeostat }.check(leak_share).map_err(|_| Error::InvalidInput)?;
    let wanted = (homeostat.is_some() || constant_leak != 0.0).then_some(LeakRegulationSettings { constant_leak, homeostat });
    Ok((wanted != now).then_some(wanted))
}

/// The properties an area of the legacy model gets with this leak, over those already changed. None for another model
fn with_leak<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changed: Option<NMEnum<NMCorticalPropertiesTag>>,
    leak: Option<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>>,
) -> Option<NMEnum<NMCorticalPropertiesTag>> {
    let mut properties = match changed {
        Some(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties))) => properties,
        Some(_) => return None,
        None => legacy_properties(graph, cortical_id)?,
    };
    properties.cortical_properties.constant_leak = CorticalAreaNeuronPotential::new(leak.map_or(0.0, |leak| leak.constant_leak));
    properties.cortical_properties.homeostat = leak.and_then(|leak| leak.homeostat);
    Some(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)))
}

/// The unit area with the asked hold of the last frame. None if nothing changes
fn requested_hold<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<Option<UnitArea>, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    let Some(hold_last_frame) = changes.sensory_hold_last_frame else { return Ok(None) };
    let Some(current) = graph.get_cortical_area(cortical_id).and_then(|(area, _)| area.get_unit_area()) else { return Ok(None) };
    let UnitAreaRole::Sensor { unit, hold_last_frame: now } = current.role() else { return Ok(None) };
    if now == hold_last_frame {
        return Ok(None);
    }
    let changed = UnitArea::new(UnitAreaRole::Sensor { unit, hold_last_frame }, current.area(), current.group(), current.channels(), current.coding())
        .map_err(|_| Error::InvalidInput)?;
    // A sensor of changes can't be set to hold
    if changed.hold_last_frame() != hold_last_frame {
        return Err(Error::FieldsNotSupported(field_names(&["sensory_hold_last_frame"])));
    }
    // Whatever uses the area read this when it connected
    if graph.is_used_by_agent(cortical_id) {
        return Err(Error::AreaUsedByAgent);
    }
    Ok(Some(changed))
}

/// The neural parameters of an area. None if it isn't of the Feagi Legacy (32 bit) neuron model
// TODO other neuron models
fn legacy_properties<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
) -> Option<NeuronModelEditableCorticalProperties<NMFeagiLegacyQuantStandard32Bit>> {
    match graph.get_editable_cortical_properties(cortical_id)? {
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) => Some(properties),
        _ => None,
    }
}

/// The properties of a memory area. None if the area isn't one
fn memory_properties<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
) -> Option<NeuronModelEditableCorticalProperties<NMFeagiLegacyMemoryQuantStandard32Bit>> {
    match graph.get_editable_cortical_properties(cortical_id)? {
        NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties)) => Some(properties),
        _ => None,
    }
}

/// The dimensions of an area (1x1x1 if it has none), and its neurons per voxel
fn dimensions_and_density<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> (CorticalXyzU32, u32) {
    match area.neurogenesis.get_layout_cortical_context() {
        CorticalLayoutContextEnum::Linear(_) => (CorticalXyzU32::new(1, 1, 1), 1),
        CorticalLayoutContextEnum::Voxel(dimensions) => CorticalXyzU32::from_dimensions_to_xyzd::<FIQ>(dimensions),
    }
}

/// How many neurons a cortical area has
pub(in crate::feagi_genome) fn neuron_count_of<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> u64 {
    let (dimensions, neurons_per_voxel) = dimensions_and_density(area);
    // Saturates, as a file can name dimensions that no brain could have
    dimensions.as_arr().map(u64::from).iter().fold(u64::from(neurons_per_voxel), |total, side| total.saturating_mul(*side))
}

/// How many neurons the area with this base 64 ID has, if there is one
fn neurons_in<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, cortical_id: &str) -> Option<u64> {
    graph.cortical_areas.iter().find(|(id, _)| id.to_base_64().as_str() == cortical_id).map(|(_, (area, _))| neuron_count_of(area))
}

/// Everything known of a cortical area. Neural parameters are 0 if its neuron model isn't supported
/// here yet
pub(in crate::feagi_genome) fn cortical_area_info<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, cortical_id: &CorticalIdentifier) -> Option<CorticalAreaInfo> {
    let (area, context) = graph.get_cortical_area(cortical_id)?;
    let mut info = area_info(cortical_id, area);
    info.cortical_idx = context.cortical_area_index.quant_to_u32_unchecked();
    info.outgoing_synapse_count = context.outgoing_mappings.iter().map(|destination| graph.mapping_synapse_count(*cortical_id, *destination)).sum();
    info.synapse_count = info.outgoing_synapse_count;
    info.incoming_synapse_count = context.incoming_mappings.iter().map(|source| graph.mapping_synapse_count(*source, *cortical_id)).sum();
    let is_memory = memory_properties(graph, cortical_id).is_some();
    info.properties = CorticalAreaExtraProperties {
        cortical_mapping_dst: rules_by_destination(graph, *cortical_id, &context.outgoing_mappings),
        modulators: Some(graph.modulator_names(area.get_modulators())).filter(|names| !names.is_empty()),
        memory_twin_areas: is_memory.then(|| memory_twin_areas(graph, *cortical_id)).flatten(),
        associative_mappings: is_memory.then(|| associative_mappings(graph, *cortical_id)).flatten(),
    };
    Some(info)
}

/// What [`cortical_area_info`] says of an area that needs nothing but the area itself. The synapse counts, the engine index, the
/// mappings and the modulators are left empty
pub(in crate::feagi_genome) fn area_info<FIQ: FeagiIndexQuantization>(cortical_id: &CorticalIdentifier, area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> CorticalAreaInfo {
    let (dimensions, neurons_per_voxel) = dimensions_and_density(area);
    let dimensions = dimensions.as_arr();
    let (x, y, z) = from_coord_3d_to_bv_coord(&area.positioning.position_3d);
    let (x_2d, y_2d) = from_coord_2d_to_bv_coord(&area.positioning.position_2d);
    let (cortical_group, cortical_type) = cortical_group_and_type(cortical_id);
    let editable = area.neurogenesis.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties();
    let (properties, memory) = match editable {
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) => (Some(properties), None),
        NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties)) => (None, Some(properties)),
        _ => (None, None),
    };
    let universal = properties.as_ref().map(|p| &p.universal_properties);
    let model = properties.as_ref().map(|p| &p.cortical_properties);
    let variance = properties.as_ref().map(|p| &p.cortical_variance);
    // A memory area has no neuron model of the legacy kind, so only one of the two is ever held. Its
    // recall settings are given in the fields of the same meaning
    let memory_universal = memory.as_ref().map(|p| &p.universal_properties);
    let memory_model = memory.as_ref().map(|p| &p.cortical_properties);
    let psp = universal
        .map(|p| (p.cortical_level_psp, p.is_psp_uniform, p.is_psp_using_neuron_potential))
        .or(memory_universal.map(|p| (p.cortical_level_psp, p.is_psp_uniform, p.is_psp_using_neuron_potential)));
    let potential = |value: Option<CorticalAreaNeuronPotential<f32>>| value.map_or(0.0, |value| value.quant_to_f64());

    let unit_area = area.get_unit_area();
    let behavior = unit_area.map(|unit_area| unit_codes::frames_of(unit_area.coding()).map_or(unit_codes::NOT_APPLICABLE, unit_codes::frames_text).to_string());
    let placement = unit_area.map(|unit_area| unit_codes::placement_of(unit_area.coding()).map_or(unit_codes::NOT_APPLICABLE, unit_codes::placement_text).to_string());

    CorticalAreaInfo {
        cortical_id: cortical_id.to_base_64(),
        cortical_id_s: cortical_id.to_string(),
        cortical_idx: 0,
        cortical_name: area.metadata.name.clone(),
        cortical_dimensions: dimensions,
        coordinates_3d: [x, y, z],
        coordinates_2d: [x_2d, y_2d],
        area_type: match cortical_id {
            CorticalIdentifier::Foundation(_) => "Core",
            CorticalIdentifier::Processing(_) if CSTProcessingMemory::owns_cortical_identifier(cortical_id) => "Memory",
            CorticalIdentifier::Processing(_) if CSTProcessingModulatorDriver::owns_cortical_identifier(cortical_id) => "Modulator",
            CorticalIdentifier::Processing(_) => "Custom",
            CorticalIdentifier::Sensor(_) => "Sensory",
            CorticalIdentifier::Motor(_) => "Motor",
        }
        .to_string(),
        cortical_group: cortical_group.to_string(),
        cortical_type: cortical_type.to_string(),
        neuron_count: neuron_count_of(area),
        synapse_count: 0,
        incoming_synapse_count: 0,
        outgoing_synapse_count: 0,
        visible: area.visible,
        cortical_sub_group: area.sub_group.clone(),
        neurons_per_voxel,
        neuron_post_synaptic_potential: potential(psp.map(|p| p.0)),
        neuron_post_synaptic_potential_max: potential(model.map(|p| p.postsynaptic_current_max)),
        neuron_plasticity_constant: 0.0, // Not a property of cortical areas anymore
        neuron_degeneracy_coefficient: potential(model.map(|p| p.degeneration)),
        neuron_psp_uniform_distribution: psp.is_some_and(|p| p.1),
        neuron_mp_driven_psp: psp.is_some_and(|p| p.2),
        neuron_fire_threshold: potential(model.map(|p| p.firing_threshold).or(memory_model.map(|p| p.recall_threshold))),
        neuron_fire_threshold_increment: [
            potential(variance.map(|p| p.firing_threshold_increment_x)),
            potential(variance.map(|p| p.firing_threshold_increment_y)),
            potential(variance.map(|p| p.firing_threshold_increment_z)),
        ],
        neuron_firing_threshold_limit: potential(model.map(|p| p.firing_threshold_limit).or(memory_model.map(|p| p.recall_threshold_limit))),
        neuron_consecutive_fire_count: model
            .map(|p| p.consecutive_fire_count_max)
            .or(memory_model.map(|p| u32::from(p.consecutive_fire_limit)))
            .unwrap_or(0),
        neuron_snooze_period: model
            .map(|p| p.snooze_period.quant_to_f64() as u32)
            .or(memory_model.map(|p| p.snooze_period.quant_to_f64() as u32))
            .unwrap_or(0),
        neuron_refractory_period: model
            .map(|p| p.refractory_period.quant_to_f64() as u32)
            .or(memory_model.map(|p| p.refractory_period.quant_to_f64() as u32))
            .unwrap_or(0),
        neuron_leak_coefficient: potential(model.map(|p| p.leak_coefficient)),
        neuron_leak_variability: potential(model.map(|p| p.leak_variability)),
        neuron_constant_leak: model.map(|_| area.get_leak().map_or(0.0, |leak| leak.constant_leak.into())),
        neuron_leak_homeostat: area.get_leak().and_then(|leak| leak.homeostat).map(Into::into),
        neuron_mp_charge_accumulation: model.is_some_and(|p| p.is_accumulating_charge),
        neuron_excitability: potential(model.map(|p| p.excitability)),
        neuron_burst_engine_active: true,
        // Memory areas only
        neuron_init_lifespan: memory_model.map_or(0, |p| p.initial_lifespan.quant_to_f64() as u32),
        neuron_lifespan_growth_rate: memory_model.map_or(0.0, |p| p.lifespan_growth.quant_to_f64()),
        neuron_longterm_mem_threshold: memory_model.map_or(0, |p| p.longterm_threshold.quant_to_f64() as u32),
        temporal_depth: memory_model.map(|p| u32::from(p.temporal_depth.get())),
        memory_neuron_cap: memory_model.map(|p| p.most_neurons.unwrap_or(0)),
        ltm_eviction: memory_model.map(|p| if p.makes_room { LongTermEviction::LeastRecentlyUsed } else { LongTermEviction::Never }),
        mp_learning_enabled: memory_model.map(|_| false),
        mp_change_mode: memory_model.map(|_| MembraneChangeMode::Never),
        properties: CorticalAreaExtraProperties {
            cortical_mapping_dst: Default::default(),
            modulators: None,
            memory_twin_areas: None,
            associative_mappings: None,
        },
        // Inputs / outputs only
        cortical_subtype: unit_area.map(|unit_area| unit_codes::unit_key(unit_area.unit()).to_string()),
        encoding_type: behavior.clone(),
        encoding_format: placement.clone(),
        unit_id: unit_area.map(|unit_area| unit_area.group()),
        subunit_id: unit_area.map(|unit_area| unit_area.area()),
        data_type_config: unit_area.map(|unit_area| unit_codes::coding_number(unit_area.coding())),
        group_id: unit_area.map(|unit_area| unit_area.group()),
        coding_signage: unit_area.map(|unit_area| unit_codes::signage_text(unit_area.coding()).to_string()),
        coding_behavior: behavior,
        coding_type: placement,
        coding_options: unit_area.map(|unit_area| coding_options(&unit_area)),
        parent_region_id: Some(area.parent_region.to_uuid_string()),
        dev_count: unit_area.and_then(|unit_area| unit_area.channels()).map(|channels| u32::from(channels.get())),
        cortical_dimensions_per_device: dimensions_per_channel(area),
        visualization_voxel_granularity: None,
        sensory_hold_last_frame: unit_area.and_then(|unit_area| match unit_area.role() {
            UnitAreaRole::Sensor { hold_last_frame, .. } => Some(hold_last_frame),
            UnitAreaRole::Motor { .. } => None,
        }),
    }
}

/// The twin of each source of a memory area, by the source. None if no source has one
fn memory_twin_areas<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    memory: CorticalIdentifier,
) -> Option<HashMap<CorticalIdentifierBase64, CorticalIdentifierBase64>> {
    let twins: HashMap<_, _> = graph
        .memory_inputs
        .iter()
        .filter(|(id, _)| id.memory == memory)
        .filter_map(|(id, input)| Some((id.source.to_base_64(), input.twin?.to_base_64())))
        .collect();
    (!twins.is_empty()).then_some(twins)
}

/// What a memory area has learned, by destination. None if it has no learned mapping
fn associative_mappings<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    memory: CorticalIdentifier,
) -> Option<HashMap<CorticalIdentifierBase64, AssociativeMapping>> {
    let learned: HashMap<_, _> = graph
        .get_learned_mappings()
        .keys()
        .filter(|pair| pair.source == memory)
        .filter_map(|pair| {
            let (count, limit) = graph.learned_synapse_counts(pair.source, pair.destination)?;
            Some((pair.destination.to_base_64(), AssociativeMapping { synapse_count: count.quant_to_u64_unchecked(), synapse_limit: limit.quant_to_u64_unchecked() }))
        })
        .collect();
    (!learned.is_empty()).then_some(learned)
}

/// The texts an area of a unit can have for each part of its coding. Only the sign it has now is given, as a sign can't be chosen
fn coding_options(unit_area: &UnitArea) -> CorticalIOCodingOptions {
    let codings = unit_codes::codings_of_area(unit_area.unit(), usize::from(unit_area.area()));
    let mut options = CorticalIOCodingOptions { signage_options: Vec::new(), behavior_options: Vec::new(), coding_type_options: Vec::new() };
    let add = |texts: &mut Vec<String>, text: &str| {
        if !texts.iter().any(|other| other == text) {
            texts.push(text.to_string());
        }
    };
    for coding in codings {
        add(&mut options.behavior_options, unit_codes::frames_of(coding).map_or(unit_codes::NOT_APPLICABLE, unit_codes::frames_text));
        add(&mut options.coding_type_options, unit_codes::placement_of(coding).map_or(unit_codes::NOT_APPLICABLE, unit_codes::placement_text));
    }
    add(&mut options.signage_options, unit_codes::signage_text(unit_area.coding()));
    options
}

/// The rules from an area to each of the areas it maps to, or feeds as a memory input, its playback or a learned mapping
fn rules_by_destination<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destinations: &HashSet<CorticalIdentifier>,
) -> HashMap<CorticalIdentifierBase64, Vec<MappingRule>> {
    destinations
        .iter()
        .filter_map(|&destination| {
            // Inserting a mapping checks its connectivity rules exist, so none should be skipped
            let rules = rules_between(graph, source, destination)?;
            (!rules.is_empty()).then(|| (destination.to_base_64(), rules))
        })
        .collect()
}

fn cortical_group_and_type(cortical_id: &CorticalIdentifier) -> (&'static str, &'static str) {
    match cortical_id {
        CorticalIdentifier::Foundation(_) => ("CORE", "core"),
        CorticalIdentifier::Processing(_) if CSTProcessingMemory::owns_cortical_identifier(cortical_id) => ("MEMORY", "memory"),
        // Brain Visualizer tells them apart from custom areas by the group
        CorticalIdentifier::Processing(_) if CSTProcessingModulatorDriver::owns_cortical_identifier(cortical_id) => ("MODULATOR", "custom"),
        CorticalIdentifier::Processing(_) => ("CUSTOM", "custom"),
        CorticalIdentifier::Sensor(_) => ("IPU", "ipu"),
        CorticalIdentifier::Motor(_) => ("OPU", "opu"),
    }
}

/*
/// Returns dimensions if a cortical area has them, if an area is dimensionless, it returns 1,1,1,1
fn get_equivalent_cortical_dimensions_and_density<FIQ: FeagiIndexQuantization>(
    container: &CorticalAreaContainer<FIQ, CorticalTypedGenerator<FIQ>>
) -> ([u32; 3], u32) {

    match container.neurogenesis {
        CorticalTypedGenerator::Foundation(n) => {

        }
        CorticalTypedGenerator::Processing(n) => {

        }
    }



}

 */

fn from_coord_2d_to_bv_coord(coord: &GenomeObjectCoordinate2D) -> (i32, i32) {
    // Making the assumption no one will save a cortical area on Neptune...
    let slice = coord.as_slice();
    (
        slice[0] as i32,
        slice[1] as i32
    )
}

fn from_coord_3d_to_bv_coord(coord: &GenomeObjectCoordinate3D) -> (i32, i32, i32) {
    // Making the assumption no one will save a cortical area on Neptune...
    let slice = coord.as_slice();
    (
        slice[0] as i32,
        slice[1] as i32,
        slice[2] as i32,
    )
}

