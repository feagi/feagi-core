use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum;
use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::basis::cortical_unit::{choices_of_unit, AreaCoding, CorticalUnitSpawnRequest, Frames, Placement, SensorUnit, Unit, UnitArea};
use crate::data::genomes::designer::{
    voxel_dimensions, CloneCorticalAreaError, CreateCorticalAreaError, CreateCorticalUnitError, DeleteCorticalAreasError, GenomeConnectomeEditError, GenomeDesigner, MoveGroupsError, NewUnitPlace, ReplaceMappingError, ResizeCorticalAreaError,
    SetCorticalPropertiesError, UnitAreasMade,
};
use crate::genome_worker::genome_server::requests::unit_codes;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
// Regions can be cloned too, so these names are in the prelude twice
use crate::genome_worker::genome_server::requests::categories::cortical_area::{CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, CreateCloneFeagiRequestMessageResponse};
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::visualization::CorticalAreaVisualizationContext;
use core::fmt::Write;
use core::num::NonZeroU16;
use std::collections::{HashMap, HashSet};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use super::area_parameters::{area_parameters, values_out_of_range, AREA_PARAMETER_CATEGORIES};
use super::cortical_mapping::{find_cortical_id, rules_of_mapping};
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};

pub(crate) async fn cortical_area_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ> ) -> bool {
    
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
                            cortical_sub_group: String::new(),
                            coordinates_3d: [x, y, z],
                            coordinates_2d: [x_2d, y_2d],
                            cortical_dimensions: dimensions_arr,
                            cortical_neuron_per_vox_count: density,
                            visualization: true,
                            visible: true,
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

                    // Visibility isn't stored yet, every area is visible (matching what
                    // ReadCorticalAreaGeometry reports). TODO read the real flag once it exists
                    let mut visibility: HashMap<CorticalIdentifierBase64, bool> = HashMap::with_capacity(graph.cortical_areas.len());
                    for id in graph.cortical_areas.keys() {
                        visibility.insert(id.to_base_64(), true);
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
                CorticalAreaRequests::ReadMemory(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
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
                    CorticalAreaResponses::CreateCorticalAreaProperties(
                        find_cortical_id(graph, &m.area.cortical_id)
                            .and_then(|id| cortical_area_info(graph, &id))
                            .map(|info| CreateCorticalAreaPropertiesFeagiRequestMessageResponse { info })
                            .ok_or(CreateCorticalAreaPropertiesFeagiRequestMessageError::CorticalAreaNotFound),
                    )
                }
                CorticalAreaRequests::CreateMultiCorticalAreaProperties(m) => {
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
                    CorticalAreaResponses::CreateCorticalArea(create_unit_areas(graph, m).await)
                }
                CorticalAreaRequests::CreateCustomCorticalArea(m) => {
                    CorticalAreaResponses::CreateCustomCorticalArea(create_custom_cortical_area(graph, m).await)
                }
                CorticalAreaRequests::CreateClone(m) => {
                    CorticalAreaResponses::CreateClone(clone_cortical_area(graph, m).await)
                }
                CorticalAreaRequests::CreateMoveGroups(m) => {
                    CorticalAreaResponses::CreateMoveGroups(move_groups(graph, m))
                }
                CorticalAreaRequests::CreateVoxelNeurons(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::CreateResize(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditCorticalArea(m) => {
                    CorticalAreaResponses::EditCorticalArea(
                        edit_cortical_area(graph, &m.edit).await.map(|result| EditCorticalAreaFeagiRequestMessageResponse { result }),
                    )
                }
                CorticalAreaRequests::EditMultiCorticalArea(m) => {
                    CorticalAreaResponses::EditMultiCorticalArea(
                        edit_multiple_cortical_areas(graph, &m.edit).await.map(|result| EditMultiCorticalAreaFeagiRequestMessageResponse { result }),
                    )
                }
                CorticalAreaRequests::EditReset(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditCoord2d(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditSuppressCorticalVisibility(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditCoordinates3d(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditCoord3d(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::DeleteCorticalArea(m) => {
                    CorticalAreaResponses::DeleteCorticalArea(delete_one_cortical_area(graph, &m.cortical_id).await)
                }
                CorticalAreaRequests::DeleteMultiCorticalArea(m) => {
                    CorticalAreaResponses::DeleteMultiCorticalArea(delete_several_cortical_areas(graph, &m.cortical_ids).await)
                }
            }
        }
    ).await.is_ok()
}

/// Creates an Interconnect area of the Feagi Legacy (32 bit) neuron model
// TODO other types. A memory area is refused until it can be created
async fn create_custom_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &CreateCustomCorticalAreaFeagiRequestMessage,
) -> Result<CreateCustomCorticalAreaFeagiRequestMessageResponse, CreateCustomCorticalAreaFeagiRequestMessageError> {
    use CreateCustomCorticalAreaFeagiRequestMessageError as Error;

    if request.sub_group_id.as_deref() == Some("MEMORY") {
        return Err(Error::MemoryAreaNotSupported);
    }
    // Text that isn't even a region ID can't be the ID of any region
    let parent_region = BrainRegionID::try_from_uuid_str(&request.brain_region_id).map_err(|_| Error::RegionNotFound)?;
    let dimensions = voxel_dimensions::<FIQ>(request.cortical_dimensions).ok_or(Error::InvalidInput)?;

    let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        FIQ,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
    >();
    generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions);
    let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator);
    let spawning_request = CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ());

    let positioning = GenomeObjectPositioning {
        position_2d: position_2d_if_defined(request.coordinates_2d).unwrap_or(GenomeObjectCoordinate2D::new_zero()),
        position_3d: GenomeObjectCoordinate3D::new_from_array(request.coordinates_3d.map(i64::from)),
    };
    let cortical_id = graph
        .create_cortical_area(GenomeObjectMetadata::new(request.cortical_name.clone(), String::new()), positioning, parent_region, spawning_request)
        .await
        .map_err(|error| match error {
            CreateCorticalAreaError::RegionNotFound(_) => Error::RegionNotFound,
            CreateCorticalAreaError::RegionNotAllowed(_) => Error::RegionNotAllowed,
            CreateCorticalAreaError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
            CreateCorticalAreaError::Connectome(error) => match too_large(&error) {
                Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
                None => Error::CreationFailed,
            },
            CreateCorticalAreaError::InvalidCorticalID(_) | CreateCorticalAreaError::CollidingCorticalID(_) => Error::CreationFailed,
        })?;

    Ok(CreateCustomCorticalAreaFeagiRequestMessageResponse {
        message: "Custom cortical area created successfully".to_string(),
        cortical_id: cortical_id.to_base_64(),
        cortical_name: request.cortical_name.clone(),
    })
}

/// Makes a second area like a custom one, in the same region
async fn clone_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &CreateCloneFeagiRequestMessage,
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
        position_3d: GenomeObjectCoordinate3D::new_from_array(request.coordinates_3d.map(i64::from)),
    };
    let metadata = GenomeObjectMetadata::new(request.new_name.clone(), String::new());
    let refused = |error: &GenomeConnectomeEditError<FIQ>, otherwise: Error| match too_large(error) {
        Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
        None => otherwise,
    };
    let clone = graph.clone_cortical_area(source, metadata, positioning, request.clone_cortical_mapping).await.map_err(|error| match error {
        CloneCorticalAreaError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        CloneCorticalAreaError::NotCustomArea(_) => Error::NotCustomArea,
        CloneCorticalAreaError::MemoryInputNotCloneable(_) => Error::MemoryInputNotCloneable,
        CloneCorticalAreaError::EngineDamaged => Error::EngineDamaged,
        CloneCorticalAreaError::MappingsRefused(ReplaceMappingError::AddRefused(error)) => refused(&error, Error::MappingsRefused),
        CloneCorticalAreaError::MappingsRefused(_) => Error::MappingsRefused,
        CloneCorticalAreaError::AreaRefused(error) | CloneCorticalAreaError::Connectome(error) => refused(&error, Error::CreationFailed),
        CloneCorticalAreaError::InvalidCorticalID(_) | CloneCorticalAreaError::CollidingCorticalID(_) => Error::CreationFailed,
    })?;
    Ok(CreateCloneFeagiRequestMessageResponse { message: "Cortical area cloned".to_string(), new_area_id: clone.to_base_64().to_string() })
}

/// Makes the areas of a sensor or motor unit in the root region
async fn create_unit_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &CreateCorticalAreaFeagiRequestMessage,
) -> Result<CreateCorticalAreaFeagiRequestMessageResponse, CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let spawn_request = unit_request(request)?;
    let place = NewUnitPlace {
        parent_region: *graph.root_brain_region.0.get_root_id(),
        anchor: GenomeObjectCoordinate3D::new_from_array(request.coordinates_3d.map(i64::from)),
        position_2d: position_2d_if_defined(request.coordinates_2d).unwrap_or(GenomeObjectCoordinate2D::new_zero()),
    };
    let name = request.cortical_name.as_deref().map(str::trim).filter(|name| !name.is_empty());
    let UnitAreasMade { created, resized } = graph.create_cortical_unit(spawn_request, place, name).await.map_err(|error| match error {
        CreateCorticalUnitError::Request(error) => Error::UnitRefused(error),
        CreateCorticalUnitError::AreaTooLarge { area } => Error::SubunitTooLarge { subunit: area },
        CreateCorticalUnitError::Resize { error, .. } => Error::ExistingAreaNotResized(resize_error(error)),
        CreateCorticalUnitError::Create(CreateCorticalAreaError::Connectome(GenomeConnectomeEditError::EngineDamaged)) => Error::EngineDamaged,
        CreateCorticalUnitError::Create(CreateCorticalAreaError::Connectome(error)) => match too_large(&error) {
            Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
            None => Error::CreationFailed,
        },
        CreateCorticalUnitError::Create(_) => Error::CreationFailed,
    })?;

    let ids: Vec<String> = created.iter().chain(&resized).map(|id| id.to_base_64().to_string()).collect();
    Ok(CreateCorticalAreaFeagiRequestMessageResponse {
        message: match resized.len() {
            0 => format!("Created {} cortical areas", created.len()),
            count => format!("Created {} cortical areas, resized {count}", created.len()),
        },
        cortical_id: ids.first().cloned().unwrap_or_default(),
        cortical_ids: ids.join(", "),
        unit_count: ids.len() as u32,
        areas: created.iter().filter_map(|id| cortical_area_info(graph, id)).collect(),
    })
}

/// What a request for a unit asks for. The sizes and frames are checked later, by the table of units
fn unit_request(request: &CreateCorticalAreaFeagiRequestMessage) -> Result<CorticalUnitSpawnRequest, CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let unit = match request.cortical_type.as_str() {
        "IPU" => unit_codes::sensors().find(|&unit| unit_codes::unit_key(unit) == request.cortical_id),
        "OPU" => unit_codes::motors().find(|&unit| unit_codes::unit_key(unit) == request.cortical_id),
        _ => return Err(Error::InvalidCorticalType),
    }
    .ok_or(Error::UnknownUnit)?;
    let channels = channel_count(request.device_count).ok_or(Error::InvalidDeviceCount)?;
    if request.neurons_per_voxel.is_some_and(|density| density != 1) {
        return Err(Error::DensityNotSupported);
    }

    let (frames, placement) = requested_coding(unit, &request.data_type_configs_by_subunit)?;
    let mut spawn_request = CorticalUnitSpawnRequest::new(unit)
        .with_group(request.unit_id.or(request.group_id).unwrap_or(0))
        .with_channels(channels)
        .with_frames(frames)
        .with_placement(placement);
    let areas_of_unit = unit.definition().areas.len();
    let sizes_by_subunit = request.per_device_dimensions_by_subunit.as_ref();
    if let Some(&subunit) = sizes_by_subunit.and_then(|sizes| sizes.keys().find(|&&subunit| usize::from(subunit) >= areas_of_unit)) {
        return Err(Error::NoSuchSubunit { subunit });
    }
    for area in 0..areas_of_unit as u8 {
        if let Some(size) = sizes_by_subunit.and_then(|sizes| sizes.get(&area).copied()).or(request.per_device_dimensions) {
            spawn_request = spawn_request.with_channel_size(area, size).map_err(Error::UnitRefused)?;
        }
    }
    Ok(spawn_request)
}

/// The frames and placement of a unit that give its areas the codings of these numbers. An area without a number is fine if the others say
/// what its coding is
fn requested_coding(unit: Unit, numbers: &HashMap<u8, u16>) -> Result<(Frames, Placement), CreateCorticalAreaFeagiRequestMessageError> {
    use CreateCorticalAreaFeagiRequestMessageError as Error;

    let areas = unit.definition().areas;
    for (&subunit, &config) in numbers {
        if usize::from(subunit) >= areas.len() {
            return Err(Error::NoSuchSubunit { subunit });
        }
        if !unit_codes::codings_of_area(unit, usize::from(subunit)).iter().any(|&coding| unit_codes::coding_number(coding) == config) {
            return Err(Error::DataTypeConfigNotSupported { subunit, config });
        }
    }
    let codings = |(frames, placement): (Frames, Placement)| areas.iter().map(move |area| area.coding.resolve(frames, placement));
    let mut fitting = choices_of_unit(unit).filter(|&choice| {
        codings(choice).enumerate().all(|(area, coding)| match numbers.get(&(area as u8)) {
            Some(&config) => unit_codes::coding_number(coding) == config,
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

/// Deletes one area, with its connections and the twins that go with it
async fn delete_one_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifierBase64,
) -> Result<DeleteCorticalAreaFeagiRequestMessageResponse, DeleteCorticalAreaFeagiRequestMessageError> {
    use DeleteCorticalAreaFeagiRequestMessageError as Error;
    let id = find_cortical_id(graph, cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    graph.delete_cortical_areas(&[id]).await.map_err(|error| match error {
        DeleteCorticalAreasError::EmptyList | DeleteCorticalAreasError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        DeleteCorticalAreasError::CoreAreaNotDeletable(_) => Error::CoreAreaNotDeletable,
        DeleteCorticalAreasError::TwinBelongsToMemory(_) => Error::TwinBelongsToMemory,
        DeleteCorticalAreasError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        DeleteCorticalAreasError::EngineRefusedRemoval(_) => Error::EngineRefusedRemoval,
        DeleteCorticalAreasError::EngineDamaged => Error::EngineDamaged,
        DeleteCorticalAreasError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    Ok(DeleteCorticalAreaFeagiRequestMessageResponse { message: "Cortical area deleted".to_string() })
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
    graph.delete_cortical_areas(&ids).await.map_err(|error| match error {
        DeleteCorticalAreasError::EmptyList => Error::InvalidInput,
        DeleteCorticalAreasError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        DeleteCorticalAreasError::CoreAreaNotDeletable(_) => Error::CoreAreaNotDeletable,
        DeleteCorticalAreasError::TwinBelongsToMemory(_) => Error::TwinBelongsToMemory,
        DeleteCorticalAreasError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        DeleteCorticalAreasError::EngineRefusedRemoval(_) => Error::EngineRefusedRemoval,
        DeleteCorticalAreasError::EngineDamaged => Error::EngineDamaged,
        DeleteCorticalAreasError::Connectome(_) => Error::ConnectomeEditFailed,
    })?;
    Ok(DeleteMultiCorticalAreaFeagiRequestMessageResponse {
        message: format!("Deleted {} cortical areas", asked.len()),
        cortical_ids: asked.iter().map(|id| id.as_str()).collect::<Vec<_>>().join(", "),
    })
}

fn move_groups<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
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
    let changed = graph.move_unit_areas_to_groups(&moves).map_err(|error| match error {
        MoveGroupsError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        MoveGroupsError::NotOfAUnit(_) => Error::NotOfAUnit,
        MoveGroupsError::ListedTwice(_) => Error::ListedTwice,
        MoveGroupsError::GroupTaken(_) => Error::GroupTaken,
        MoveGroupsError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
    })?;
    Ok(CreateMoveGroupsFeagiRequestMessageResponse {
        moved: changed.iter().map(|id| MovedGroupArea { old_id: id.to_base_64(), new_id: id.to_base_64() }).collect(),
    })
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
) -> Result<Option<NeuronModelEditableCorticalProperties<NMFeagiLegacyQuantStandard32Bit>>, EditCorticalAreaFeagiRequestMessageError> {
    if !has_neural_changes(changes) {
        return Ok(None);
    }
    let mut properties = legacy_properties(graph, cortical_id).ok_or(EditCorticalAreaFeagiRequestMessageError::UnsupportedNeuronModel)?;
    apply_neural_changes(&mut properties, changes).ok_or(EditCorticalAreaFeagiRequestMessageError::InvalidInput)?;
    Ok(Some(properties))
}

/// Everything that can be known about a change before anything is changed, so a refusal changes nothing
fn check_cortical_area_changes<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    edited_neural_properties(graph, cortical_id, changes)?;
    refuse_out_of_range(graph, cortical_id, changes)?;
    let (area, _) = graph.get_cortical_area(cortical_id).ok_or(EditCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)?;
    if changes.neurons_per_voxel.is_some_and(|density| density != dimensions_and_density(area).1) {
        return Err(EditCorticalAreaFeagiRequestMessageError::DensityNotSupported);
    }
    if let Some((dimensions, channels)) = requested_size(graph, cortical_id, changes)? {
        graph.check_resize(cortical_id, dimensions, channels, changes.neurons_per_voxel).map_err(resize_error)?;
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
    let area = serde_json::to_value(&area).map_err(|_| Error::InvalidInput)?;
    // Compared as the 32 bits that are held
    let is_kept = |name: &str, value: f64| area[name].as_f64().is_some_and(|now| now as f32 == value as f32);
    let names: Vec<&str> = outside.into_iter().filter(|(name, value)| !is_kept(name, *value)).map(|(name, _)| name).collect();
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
    let has_neural = legacy_properties(graph, &cortical_id).is_some();
    let area = serde_json::to_value(&area).unwrap_or_default();
    parameters.retain(|parameter| {
        let is_neural = matches!(parameter.category, AreaParameterCategory::NeuronFiring | AreaParameterCategory::PostSynapticPotential);
        parameter.applies_to.contains(&area_group) && (has_neural || !is_neural)
    });
    for parameter in &mut parameters {
        parameter.current_value = Some(area.get(&parameter.key).cloned().unwrap_or_default());
    }
    Ok(ReadParameterSchemaFeagiRequestMessageResponse { cortical_id: Some(id.clone()), area_group: Some(area_group), categories, parameters })
}

/// Refuses keys that can't be changed, naming them. Programs send some along that ask for nothing: those that are null, and those that
/// repeat what reading the area gives
fn refuse_other_fields<'a, FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    others: impl Iterator<Item = (&'a String, &'a serde_json::Value)>,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    let mut others = others.filter(|(_, value)| !value.is_null()).peekable();
    if others.peek().is_none() {
        return Ok(());
    }
    let area = cortical_area_info(graph, cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    let area = serde_json::to_value(&area).map_err(|_| Error::InvalidInput)?;
    let mut names: Vec<&str> = others.filter(|(key, value)| !area.get(key.as_str()).is_some_and(|now| is_same_value(now, value))).map(|(key, _)| key.as_str()).collect();
    if names.is_empty() {
        return Ok(());
    }
    names.sort_unstable();
    Err(Error::FieldsNotSupported(field_names(&names)))
}

/// If two JSON values are the same, where 1 is the same as 1.0. The Brain Visualizer writes every number as a fraction
fn is_same_value(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_same_value(a, b)),
        (a, b) => a == b,
    }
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

fn resize_error<FIQ: FeagiIndexQuantization>(error: ResizeCorticalAreaError<FIQ>) -> EditCorticalAreaFeagiRequestMessageError {
    use EditCorticalAreaFeagiRequestMessageError as Error;
    match error {
        ResizeCorticalAreaError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        ResizeCorticalAreaError::CoreAreaNotResizable(_) => Error::CoreAreaNotResizable,
        ResizeCorticalAreaError::ResizeAreaFeedsMemory(_) => Error::ResizeAreaFeedsMemory,
        ResizeCorticalAreaError::UnitAreaNotResizable(_) => Error::UnitAreaNotResizable,
        ResizeCorticalAreaError::AreaHasNoChannels(_) => Error::AreaHasNoChannels,
        ResizeCorticalAreaError::ChannelsUnknown(_) => Error::ChannelsUnknown,
        ResizeCorticalAreaError::ChannelsDontDivideWidth { width, channels } => Error::ChannelsDontDivideWidth { width, channels },
        ResizeCorticalAreaError::UnitRefused(error) => Error::UnitRefused(error),
        ResizeCorticalAreaError::AreaUsedByAgent(_) => Error::AreaUsedByAgent,
        ResizeCorticalAreaError::InvalidDimensions | ResizeCorticalAreaError::RuleCannotSpawnMapper => Error::InvalidInput,
        ResizeCorticalAreaError::DensityNotSupported => Error::DensityNotSupported,
        ResizeCorticalAreaError::TooManySynapses => Error::TooManySynapses,
        ResizeCorticalAreaError::EngineDamaged => Error::EngineDamaged,
        ResizeCorticalAreaError::Connectome(error) => match too_large(&error) {
            Some((needs_mb, limit_mb)) => Error::BrainTooLarge { needs_mb, limit_mb },
            None if matches!(&error, GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::TooManySynapses))) => Error::TooManySynapses,
            None => Error::ConnectomeEditFailed,
        },
    }
}

/// Applies everything given. What can be known is checked first. Then the neural parameters go, then the dimensions, then the
/// rest, which only the genome knows of
async fn change_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    cortical_id: &CorticalIdentifier,
    changes: &CorticalAreaChanges,
) -> Result<(), EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;

    check_cortical_area_changes(graph, cortical_id, changes)?;
    if let Some(properties) = edited_neural_properties(graph, cortical_id, changes)? {
        graph
            .set_editable_cortical_properties(cortical_id, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)))
            .await
            .map_err(|error| match error {
                SetCorticalPropertiesError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
                SetCorticalPropertiesError::MismatchedNeuronModel(_) => Error::UnsupportedNeuronModel,
                SetCorticalPropertiesError::Connectome(GenomeConnectomeEditError::EngineDamaged) => Error::EngineDamaged,
                SetCorticalPropertiesError::Connectome(_) => Error::ConnectomeEditFailed,
            })?;
    }
    if let Some((dimensions, channels)) = requested_size(graph, cortical_id, changes)? {
        graph.resize_cortical_area(cortical_id, dimensions, channels, changes.neurons_per_voxel).await.map_err(resize_error)?;
    }

    // Only the genome knows of these
    let (area, _) = graph.cortical_areas.get_mut(cortical_id).ok_or(Error::CorticalAreaNotFound)?;
    if let Some(name) = &changes.cortical_name {
        area.metadata.name = name.clone();
    }
    if let Some(coordinates) = &changes.coordinates_3d {
        area.positioning.position_3d = GenomeObjectCoordinate3D::new_from_array(coordinates.as_arr().map(i64::from));
    }
    if let Some(position) = position_2d_if_defined(changes.coordinates_2d) {
        area.positioning.position_2d = position;
    }
    Ok(())
}

async fn edit_cortical_area<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    edit: &CorticalAreaEdit,
) -> Result<CorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    let cortical_id = find_cortical_id(graph, &edit.cortical_id).ok_or(EditCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)?;
    refuse_other_fields(graph, &cortical_id, edit.others.iter())?;
    change_cortical_area(graph, &cortical_id, &edit.changes).await?;
    Ok(CorticalAreaEdited {
        // The old core's text, which programs may compare against
        message: "Cortical area updated".to_string(),
        cortical_id: edit.cortical_id.clone(),
        previous_cortical_id: edit.cortical_id.to_string(),
    })
}

/// Checks every edit first, so only the connectome failing one can leave just some areas edited
async fn edit_multiple_cortical_areas<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    edit: &MultiCorticalAreaEdit,
) -> Result<MultiCorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    use EditCorticalAreaFeagiRequestMessageError as Error;

    let mut edits: Vec<(CorticalIdentifier, CorticalAreaChanges)> = Vec::with_capacity(edit.cortical_id_list.len());
    for id in &edit.cortical_id_list {
        let cortical_id = find_cortical_id(graph, id).ok_or(Error::CorticalAreaNotFound)?;
        let shared_others = edit.per_area_changes.iter().filter(|(key, _)| !edit.cortical_id_list.iter().any(|id| id.as_str() == key.as_str()));
        refuse_other_fields(graph, &cortical_id, shared_others)?;
        edits.push((cortical_id, edit.shared_changes.clone()));
        // After the shared changes, so that these override them
        if let Some(changes) = edit.per_area_changes.get(id.as_str()) {
            let own: OwnCorticalAreaChanges = serde_json::from_value(changes.clone()).map_err(|_| Error::InvalidInput)?;
            refuse_other_fields(graph, &cortical_id, own.others.iter())?;
            edits.push((cortical_id, own.changes));
        }
    }
    for (cortical_id, changes) in &edits {
        check_cortical_area_changes(graph, cortical_id, changes)?;
    }

    // TODO send these to the connectome together. Currently each waits for its own reply, and resumes
    //  the connectome after
    for (cortical_id, changes) in &edits {
        change_cortical_area(graph, cortical_id, changes).await?;
    }

    Ok(MultiCorticalAreaEdited {
        message: format!("Updated {} cortical areas", edit.cortical_id_list.len()),
        cortical_ids: edit.cortical_id_list.iter().map(|id| id.as_str()).collect::<Vec<_>>().join(", "),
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
    Some(())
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
) -> Option<NeuronModelEditableCorticalProperties<NMMemoryFireHashingQuantStandard32Bit>> {
    match graph.get_editable_cortical_properties(cortical_id)? {
        NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(properties)) => Some(properties),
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
pub(crate) fn neuron_count_of<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> u64 {
    let (dimensions, neurons_per_voxel) = dimensions_and_density(area);
    dimensions.as_arr().map(u64::from).iter().product::<u64>() * u64::from(neurons_per_voxel)
}

/// Everything known of a cortical area. Neural parameters are 0 if its neuron model isn't supported
/// here yet
pub(super) fn cortical_area_info<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, cortical_id: &CorticalIdentifier) -> Option<CorticalAreaInfo> {
    let (area, context) = graph.get_cortical_area(cortical_id)?;
    let (dimensions, neurons_per_voxel) = dimensions_and_density(area);
    let dimensions = dimensions.as_arr();
    let (x, y, z) = from_coord_3d_to_bv_coord(&area.positioning.position_3d);
    let (x_2d, y_2d) = from_coord_2d_to_bv_coord(&area.positioning.position_2d);
    let (cortical_group, cortical_type) = cortical_group_and_type(cortical_id);
    let properties = legacy_properties(graph, cortical_id);
    let memory = memory_properties(graph, cortical_id);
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

    let outgoing_synapse_count = context.outgoing_mappings.iter().map(|destination| graph.mapping_synapse_count(*cortical_id, *destination)).sum();

    let unit_area = area.get_unit_area();
    let behavior = unit_area.map(|unit_area| unit_codes::frames_of(unit_area.coding()).map_or(unit_codes::NOT_APPLICABLE, unit_codes::frames_text).to_string());
    let placement = unit_area.map(|unit_area| unit_codes::placement_of(unit_area.coding()).map_or(unit_codes::NOT_APPLICABLE, unit_codes::placement_text).to_string());

    Some(CorticalAreaInfo {
        cortical_id: cortical_id.to_base_64(),
        cortical_id_s: cortical_id.to_string(),
        cortical_idx: context.cortical_area_index.quant_to_u32_unchecked(),
        cortical_name: area.metadata.name.clone(),
        cortical_dimensions: dimensions,
        coordinates_3d: [x, y, z],
        coordinates_2d: [x_2d, y_2d],
        area_type: match cortical_id {
            CorticalIdentifier::Foundation(_) => "Core",
            CorticalIdentifier::Processing(_) if CSTProcessingMemory::owns_cortical_identifier(cortical_id) => "Memory",
            CorticalIdentifier::Processing(_) => "Custom",
            CorticalIdentifier::Sensor(_) => "Sensory",
            CorticalIdentifier::Motor(_) => "Motor",
        }
        .to_string(),
        cortical_group: cortical_group.to_string(),
        cortical_type: cortical_type.to_string(),
        neuron_count: neuron_count_of(area),
        synapse_count: outgoing_synapse_count,
        incoming_synapse_count: context.incoming_mappings.iter().map(|source| graph.mapping_synapse_count(*source, *cortical_id)).sum(),
        outgoing_synapse_count,
        visible: true, // TODO visibility isn't stored yet
        cortical_sub_group: None,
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
            .or(memory_model.map(|p| u32::from(p.snooze_period)))
            .unwrap_or(0),
        neuron_refractory_period: model
            .map(|p| p.refractory_period.quant_to_f64() as u32)
            .or(memory_model.map(|p| u32::from(p.refractory_period)))
            .unwrap_or(0),
        neuron_leak_coefficient: potential(model.map(|p| p.leak_coefficient)),
        neuron_leak_variability: potential(model.map(|p| p.leak_variability)),
        neuron_mp_charge_accumulation: model.is_some_and(|p| p.is_accumulating_charge),
        neuron_excitability: potential(model.map(|p| p.excitability)),
        neuron_burst_engine_active: true,
        // Memory areas only
        neuron_init_lifespan: memory_model.map_or(0, |p| p.initial_lifespan.get()),
        neuron_lifespan_growth_rate: memory_model.map_or(0.0, |p| f64::from(p.lifespan_growth)),
        neuron_longterm_mem_threshold: memory_model.map_or(0, |p| p.longterm_threshold.get()),
        temporal_depth: memory_model.map(|p| u32::from(p.temporal_depth.get())),
        mp_learning_enabled: None,
        properties: CorticalAreaExtraProperties { cortical_mapping_dst: rules_by_destination(graph, *cortical_id, &context.outgoing_mappings) },
        // Inputs / outputs only
        cortical_subtype: unit_area.map(|unit_area| unit_codes::unit_key(unit_area.unit()).to_string()),
        encoding_type: behavior.clone(),
        encoding_format: placement.clone(),
        unit_id: unit_area.map(|unit_area| unit_area.group()),
        subunit_id: unit_area.map(|unit_area| unit_area.area()),
        group_id: unit_area.map(|unit_area| unit_area.group()),
        coding_signage: unit_area.map(|unit_area| unit_codes::signage_text(unit_area.coding()).to_string()),
        coding_behavior: behavior,
        coding_type: placement,
        coding_options: unit_area.map(|unit_area| coding_options(&unit_area)),
        parent_region_id: Some(area.parent_region.to_uuid_string()),
        dev_count: unit_area.and_then(|unit_area| unit_area.channels()).map(|channels| u32::from(channels.get())),
        cortical_dimensions_per_device: dimensions_per_channel(area),
        visualization_voxel_granularity: None,
    })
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

/// The rules from an area to each of the areas it maps to, voxel to voxel
fn rules_by_destination<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destinations: &HashSet<CorticalIdentifier>,
) -> HashMap<CorticalIdentifierBase64, Vec<MappingRule>> {
    destinations
        .iter()
        .filter_map(|&destination| {
            let (mapping, _) = graph.get_mappings_voxel_to_voxel().get(&CorticalMappingVoxelToVoxelIdentifier { source, destination })?;
            // Inserting a mapping checks its connectivity rules exist, so none should be skipped
            Some((destination.to_base_64(), rules_of_mapping(graph, mapping)?))
        })
        .collect()
}

fn cortical_group_and_type(cortical_id: &CorticalIdentifier) -> (&'static str, &'static str) {
    match cortical_id {
        CorticalIdentifier::Foundation(_) => ("CORE", "core"),
        CorticalIdentifier::Processing(_) if CSTProcessingMemory::owns_cortical_identifier(cortical_id) => ("MEMORY", "memory"),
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

