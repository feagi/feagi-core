//! Binary emitter (outputs true or false)

use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_unit::{CorticalUnitInitParameters, CorticalUnitSpawner};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CorticalUnitBinaryEmitterParameters<FIQ: FeagiIndexQuantization> {
    _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> CorticalUnitInitParameters<FIQ> for CorticalUnitBinaryEmitterParameters<FIQ> {
    const NUMBER_CORTICAL_AREAS: usize = 1;

    fn spawn_generators(spawner: CorticalUnitSpawner<FIQ, Self>) -> Vec<NMEnum<NMNeurogenesisGeneratorTag<FIQ>>> {
        todo!()
    }
}






