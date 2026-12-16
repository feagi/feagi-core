pub mod simple_camera;

use crate::basis::cortical_area::CorticalTypedSpawningRequest;
use crate::basis::cortical_unit::simple_camera::CorticalUnitSimpleCameraParameters;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
// TODO move to types

pub type CorticalUnitChannelCount = u8;

pub type CorticalUnitChannelIndex = u8;

pub trait CorticalUnitInitParameters: Clone + Debug + Serialize + DeserializeOwned + Default {
    /// How many cortical areas are within this cortical unit
    const NUMBER_CORTICAL_AREAS: usize;

    #[cfg(feature = "alloc")]
    fn spawn_subunit_generators<FIQ: FeagiIndexQuantization>(self) -> Vec<CorticalTypedSpawningRequest<FIQ>>;

    fn into_enum(self) -> CorticalUnitInitParametersEnum;
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum CorticalUnitInitParametersEnum {
    SimpleCamera(CorticalUnitSimpleCameraParameters),
}

impl CorticalUnitInitParametersEnum {
    #[cfg(feature = "alloc")]
    pub fn spawn_subunit_generators<FIQ: FeagiIndexQuantization>(self) -> Vec<CorticalTypedSpawningRequest<FIQ>> {
        match self {
            CorticalUnitInitParametersEnum::SimpleCamera(c) => c.spawn_subunit_generators(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CorticalUnitSpawnRequest {
    number_channels: u8,
    // TODO other parameters? Names?
    params: CorticalUnitInitParametersEnum,
}

impl CorticalUnitSpawnRequest {
    pub fn new(number_channels: u8, params: CorticalUnitInitParametersEnum) -> Self {
        Self { number_channels, params }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CorticalUnitSpawnResponse {
    generated_cortical_identifiers: Vec<CorticalIdentifier>
}

impl CorticalUnitSpawnResponse {
    pub(crate) fn new(generated_cortical_identifiers: Vec<CorticalIdentifier>) -> Self {
        Self { generated_cortical_identifiers }
    }

    pub fn generated_cortical_identifiers(&self) -> &[CorticalIdentifier] {
        &self.generated_cortical_identifiers
    }
}

