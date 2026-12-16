pub mod binary_emitter;

use std::fmt::Debug;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;


pub trait CorticalUnitInitParameters<FIQ: FeagiIndexQuantization>: Clone + Debug + Serialize + DeserializeOwned + Default {
    /// How many cortical areas are within this cortical unit
    const NUMBER_CORTICAL_AREAS: usize;

    fn spawn_generators(spawner: CorticalUnitSpawner<FIQ, Self>) -> Vec<NMEnum<NMNeurogenesisGeneratorTag<FIQ>>>;

    fn into_cortical_unit_spawner(self, number_channels: u8) -> CorticalUnitSpawner<FIQ, Self> {
        CorticalUnitSpawner {
            number_channels,
            params: self,
        }
    }
}


#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CorticalUnitSpawner<FIQ: FeagiIndexQuantization, P: CorticalUnitInitParameters<FIQ>> {
    number_channels: u8,
    params: P,
}



// encoders decopders






