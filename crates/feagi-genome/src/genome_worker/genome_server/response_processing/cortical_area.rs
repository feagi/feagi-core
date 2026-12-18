use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use super::cortical_mapping::rules_of_mapping;
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};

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
                    for (id, mapping) in graph.get_mappings_voxel_to_voxel() {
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


                        let (dimensions, density) = match area.0.neurogenesis.get_layout_cortical_context() {
                            CorticalLayoutContextEnum::Linear(_) => {
                                (CorticalXyzU32::new(1,1,1), 1)
                            }
                            CorticalLayoutContextEnum::Voxel(dim) => {
                                CorticalXyzU32::from_dimensions_to_xyzd::<FIQ>(dim)
                            }
                        };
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
                            neuron_post_synaptic_potential: 0.0,
                            neuron_fire_threshold: 0.0,
                            neuron_firing_threshold_limit: 0.0,
                            plasticity_constant: 0.0,
                            degeneration: 0.0,
                            leak_coefficient: 0.0,
                            refractory_period: 0,
                            snooze_period: 0,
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
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::CreateMultiCorticalAreaProperties(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::CreateCorticalArea(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::CreateCustomCorticalArea(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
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



                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::EditMultiCorticalArea(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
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
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
                CorticalAreaRequests::DeleteMultiCorticalArea(m) => {
                    CorticalAreaRequestCategory::not_implemented_response(&request)
                }
            }
        }
    ).await.is_ok()
}

fn cortical_group_and_type(cortical_id: &CorticalIdentifier) -> (&'static str, &'static str) {
    match cortical_id {
        CorticalIdentifier::Foundation(_) => ("CORE", "core"),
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

