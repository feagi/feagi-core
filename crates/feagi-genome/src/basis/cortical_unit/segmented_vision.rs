use crate::basis::cortical_unit::simple_vision::VisionColorEncoding;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_area::CorticalTypedSpawningRequest;
use crate::basis::cortical_unit::{CorticalUnitInitParameters, CorticalUnitInitParametersEnum};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CorticalUnitSegmentedVisionParameters {
    center_resolution: (u16, u16),
    left_peripheral_resolution_length: u16,
    right_peripheral_resolution_length: u16,
    bottom_peripheral_resolution_length: u16,
    top_peripheral_resolution_length: u16,
    central_color_encoding: VisionColorEncoding,
    peripheral_color_encoding: VisionColorEncoding,
}

impl CorticalUnitSegmentedVisionParameters {
    
    // TODO other constructors
    pub fn new_manual( // TODO Err Checking
        center_resolution: (u16, u16),
        left_peripheral_length: u16,
        right_peripheral_length: u16,
        bottom_peripheral_length: u16,
        top_peripheral_length: u16,
        central_color_encoding: VisionColorEncoding,
        peripheral_color_encoding: VisionColorEncoding,
    ) -> Self {
        Self {
            center_resolution,
            left_peripheral_resolution_length: left_peripheral_length,
            right_peripheral_resolution_length: right_peripheral_length,
            bottom_peripheral_resolution_length: bottom_peripheral_length,
            top_peripheral_resolution_length: top_peripheral_length,
            central_color_encoding,
            peripheral_color_encoding,
        }
    }
    
    fn total_height(&self) -> usize {
        self.center_resolution.1 as usize
        + self.top_peripheral_resolution_length as usize
        + self.bottom_peripheral_resolution_length as usize
    }
}

impl CorticalUnitInitParameters for CorticalUnitSegmentedVisionParameters {
    const NUMBER_CORTICAL_AREAS: usize = 9;

    fn spawn_subunit_generators<FIQ: FeagiIndexQuantization>(self) -> Vec<CorticalTypedSpawningRequest<FIQ>> {
        todo!()
    }

    fn into_enum(self) -> CorticalUnitInitParametersEnum {
        CorticalUnitInitParametersEnum::SegmentedVision(self)
    }
}
