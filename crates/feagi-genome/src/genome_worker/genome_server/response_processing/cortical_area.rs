use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum;
use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::data::genomes::designer::{voxel_dimensions, CreateCorticalAreaError, DeleteCorticalAreasError, GenomeConnectomeEditError, GenomeDesigner, ResizeCorticalAreaError, SetCorticalPropertiesError};
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::visualization::CorticalAreaVisualizationContext;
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
                CorticalAreaRequests::ReadIpu(m) => {

                    // There are no sensory cortical types yet (only foundation and processing), so
                    // no area can be an IPU. TODO fill in once they exist
                    CorticalAreaResponses::ReadIpu(Ok(ReadIpuFeagiRequestMessageResponse {
                        cortical_ids: Vec::new(),
                    }))
                }
                CorticalAreaRequests::ReadOpu(m) => {

                    // There are no motor cortical types yet (only foundation and processing), so
                    // no area can be an OPU. TODO fill in once they exist
                    CorticalAreaResponses::ReadOpu(Ok(ReadOpuFeagiRequestMessageResponse {
                        cortical_ids: Vec::new(),
                    }))
                }
                CorticalAreaRequests::ReadIpuTypes(m) => {
                    // TODO
                    CorticalAreaResponses::ReadIpuTypes(Ok(ReadIpuTypesFeagiRequestMessageResponse {
                        types: HashMap::new(),
                    }))
                }
                CorticalAreaRequests::ReadOpuTypes(m) => {
                    // TODO
                    CorticalAreaResponses::ReadOpuTypes(Ok(ReadOpuTypesFeagiRequestMessageResponse {
                        types: HashMap::new(),
                    }))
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
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::CreateCustomCorticalArea(m) => {
                    CorticalAreaResponses::CreateCustomCorticalArea(create_custom_cortical_area(graph, m).await)
                }
                CorticalAreaRequests::CreateClone(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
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
    if let Some(dimensions) = requested_dimensions(changes)? {
        graph.check_resize(cortical_id, dimensions, changes.neurons_per_voxel).map_err(resize_error)?;
    }
    Ok(())
}

/// The dimensions asked for, if any. An error if they were not whole numbers
fn requested_dimensions(changes: &CorticalAreaChanges) -> Result<Option<[u32; 3]>, EditCorticalAreaFeagiRequestMessageError> {
    match &changes.cortical_dimensions {
        None => Ok(None),
        Some(dimensions) => dimensions.as_arr().map(Some).ok_or(EditCorticalAreaFeagiRequestMessageError::InvalidInput),
    }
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
    if let Some(dimensions) = requested_dimensions(changes)? {
        graph.resize_cortical_area(cortical_id, dimensions, changes.neurons_per_voxel).await.map_err(resize_error)?;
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
        edits.push((cortical_id, edit.shared_changes.clone()));
        // After the shared changes, so that these override them
        if let Some(changes) = edit.per_area_changes.get(id.as_str()) {
            edits.push((cortical_id, serde_json::from_value(changes.clone()).map_err(|_| Error::InvalidInput)?));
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

/// Everything known of a cortical area. Neural parameters are 0 if its neuron model isn't supported
/// here yet
fn cortical_area_info<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, cortical_id: &CorticalIdentifier) -> Option<CorticalAreaInfo> {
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
        neuron_count: dimensions.map(u64::from).iter().product::<u64>() * u64::from(neurons_per_voxel),
        synapse_count: 0, // TODO the connectome has no synapses yet
        incoming_synapse_count: 0,
        outgoing_synapse_count: 0,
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
        // Inputs / outputs only, TODO
        cortical_subtype: None,
        encoding_type: None,
        encoding_format: None,
        unit_id: None,
        subunit_id: None,
        group_id: None,
        coding_signage: None,
        coding_behavior: None,
        coding_type: None,
        coding_options: None,
        parent_region_id: Some(area.parent_region.to_uuid_string()),
        dev_count: None,
        cortical_dimensions_per_device: None,
        visualization_voxel_granularity: None,
    })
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

