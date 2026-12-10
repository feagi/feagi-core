use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};

pub(crate) async fn region_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<RegionRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ>
) -> bool {

    responder.try_process_next(
        async | request: RegionRequests | {
           match &request {
                RegionRequests::Nothing => {
                    RegionResponses::Nothing
                }
                RegionRequests::ReadRegionsMembers(_) => {

                    let root_region = &graph.root_brain_region;
                    let root_region_entry = RegionMembersEntry {
                        title: root_region.base_data.metadata.name.clone(),
                        description: root_region.base_data.metadata.description.clone(),
                        parent_region_id: None,
                        coordinate_2d: [0, 0],
                        coordinate_3d: [0, 0, 0], // Required even though the container here doesnt have em
                        areas: root_region.context_data.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
                        regions: root_region.context_data.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect() ,
                        inputs: vec![], // TODO
                        outputs: vec![],
                        designated_inputs: vec![],
                        designated_outputs: vec![],
                    };

                    let mut regions = HashMap::from([(root_region.base_data.hierarchy.root_id.to_uuid_string(), root_region_entry)]);

                    for (id, inner_region) in &graph.inner_brain_regions {
                        let positioning = inner_region.base_data.get_positioning();
                        let entry = RegionMembersEntry {
                            title: inner_region.base_data.metadata.name.clone(),
                            description: inner_region.base_data.metadata.description.clone(),
                            parent_region_id: Some(inner_region.base_data.hierarchy.parent_region.to_uuid_string()),
                            coordinate_2d: coord_2d_to_array(&positioning.position_2d),
                            coordinate_3d: coord_3d_to_array(&positioning.position_3d),
                            areas: inner_region.context_data.contained_cortical_areas.iter().map(|id| id.to_base_64()).collect(),
                            regions: inner_region.context_data.contained_brain_regions.iter().map(|id| id.to_uuid_string()).collect(),
                            inputs: vec![], // TODO
                            outputs: vec![],
                            designated_inputs: vec![],
                            designated_outputs: vec![],
                        };

                        regions.insert(id.to_uuid_string(), entry);
                    }

                    RegionResponses::ReadRegionsMembers(Ok(ReadRegionsMembersFeagiRequestMessageResponse {
                        regions,
                    }))
                }
                RegionRequests::ReadRegions(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::ReadRegionTitles(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::ReadRegion(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::CreateRegion(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::CreateClone(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditRegion(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditRelocateMembers(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditChangeRegionParent(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::EditChangeCorticalAreaRegion(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::DeleteRegion(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
                RegionRequests::DeleteRegionAndMembers(_) => {
                    RegionRequestCategory::not_implemented_response(&request)
                }
            }
        }
    ).await.is_ok()
}

fn coord_2d_to_array(coord: &GenomeObjectCoordinate2D) -> [i32; 2] {
    let slice = coord.as_slice();
    [slice[0] as i32, slice[1] as i32]
}

fn coord_3d_to_array(coord: &GenomeObjectCoordinate3D) -> [i32; 3] {
    let slice = coord.as_slice();
    [slice[0] as i32, slice[1] as i32, slice[2] as i32]
}
