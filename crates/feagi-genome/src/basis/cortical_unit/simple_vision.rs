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
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;

/// Defines a cortical unit for something sending a single continuous stream of images (IE a camera)
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CorticalUnitSimpleVisionParameters {
    x_resolution: u16,
    y_resolution: u16,
    color_encoding: VisionColorEncoding,
}

impl CorticalUnitSimpleVisionParameters {
    pub fn new(x_resolution: u16, y_resolution: u16, color_channel_count: VisionColorEncoding) -> Self {
        Self {
            x_resolution,
            y_resolution,
            color_encoding: color_channel_count,
        } // TODO Err checking
    }
    
    fn as_dimensions<FIQ: FeagiIndexQuantization>(&self) -> DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant> {
        DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            self.x_resolution as usize,
            self.y_resolution as usize,
            self.color_encoding.as_z_dimension(),
            1,
        ])
    } 
}

impl CorticalUnitInitParameters for CorticalUnitSimpleVisionParameters {
    const NUMBER_CORTICAL_AREAS: usize = 1;

    #[cfg(feature = "alloc")]
    fn spawn_subunit_generators<FIQ: FeagiIndexQuantization>(self) -> Vec<CorticalTypedSpawningRequest<FIQ>> {
        let dimensions = DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            self.x_resolution as usize,
            self.y_resolution as usize,
            self.color_encoding as usize,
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
        CorticalUnitInitParametersEnum::SimpleVision(self)
    }
}

#[repr(u8)]
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub enum VisionColorEncoding {
    GrayScale = 1,
    RG = 2,
    #[default]
    RGB = 3,
    RGBA = 4,
    //HSV = 5, // TODO other encodings
}

impl VisionColorEncoding {
    pub fn as_z_dimension(&self) -> usize {
        match &self {
            VisionColorEncoding::GrayScale => 1,
            VisionColorEncoding::RG => 2,
            VisionColorEncoding::RGB => 3,
            VisionColorEncoding::RGBA => 4,
        }
    }
}


