//! Binary emitter (outputs true or false)

use crate::basis::cortical_area::sensor::image::CSTSensorImage;
use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM, CorticalTypedSpawningRequest};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::basis::cortical_unit::{CorticalUnitInitParameters, CorticalUnitInitParametersEnum};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CorticalUnitSimpleCameraParameters {
    x_resolution: u16,
    y_resolution: u16,
    color_channel_count: CameraChannelCount,
}

impl CorticalUnitSimpleCameraParameters {
    pub fn new(x_resolution: u16, y_resolution: u16, color_channel_count: CameraChannelCount) -> Self {
        Self {
            x_resolution,
            y_resolution,
            color_channel_count,
        } // TODO Err checking
    }
}

impl CorticalUnitInitParameters for CorticalUnitSimpleCameraParameters {
    const NUMBER_CORTICAL_AREAS: usize = 1;

    #[cfg(feature = "alloc")]
    fn spawn_subunit_generators<FIQ: FeagiIndexQuantization>(self) -> Vec<CorticalTypedSpawningRequest<FIQ>> {
        let dimensions = DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            self.x_resolution as usize,
            self.y_resolution as usize,
            self.color_channel_count as usize,
            1,
        ]);
        let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTSensorImage>>::spawn_neurogenesis_generator::<
            FIQ,
            <CSTSensorImage as CorticalSubType>::NeuronLayoutDefault<FIQ>,
        >();
        generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions);
        let wrapped = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTSensorImage>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator);
        vec![CSTSensorImage::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(wrapped, ())]
    }

    fn into_enum(self) -> CorticalUnitInitParametersEnum {
        CorticalUnitInitParametersEnum::SimpleCamera(self)
    }
}

#[repr(u8)]
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub enum CameraChannelCount {
    GrayScale = 1,
    RG = 2,
    #[default]
    RGB = 3,
    RGBA = 4,
}
