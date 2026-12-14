use burst_basis::connectome_editing::{ConnectomeAllocator, ConnectomeAllocatorData, ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditNothing, ConnectomeEditResultantNothing, ConnectomeEditStep};
#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStep, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepCorticalMappingAdd, ConnectomeReshapeStepHandler, ConnectomeReshapingAllocator};
use connectome_basis::neuron_model::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::parallel_burst_engines::rayon_engine::data::RayonData;

pub struct RayonConnectomeAllocator<FIQ: FeagiIndexQuantization> {
    cortical_areas: Vec<Option<CorticalAreaDetails<FIQ>>>
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    
    pub fn get_cortical_details_mut(&mut self, index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<&mut CorticalAreaDetails<FIQ>> {
        let u = index.quant_to_usize();
        
        if let Some(maybe_area) = self.cortical_areas.get_mut(index.quant_to_usize()) {
            return maybe_area.as_mut()
        }
        None
    }
    
    
}

impl<FIQ: FeagiIndexQuantization> Default for RayonConnectomeAllocator<FIQ> {
    fn default() -> Self {
        Self {
            cortical_areas: Vec::default()
        }
    }
}

//region SubStructs

struct CorticalAreaDetails<FIQ: FeagiIndexQuantization> {
    pub cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>
}


//endregion


impl<FIQ: FeagiIndexQuantization> ConnectomeAllocatorData for RayonConnectomeAllocator<FIQ> {
    type AllocatorConnectomeData = RayonData<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> ConnectomeAllocator<FIQ> for RayonConnectomeAllocator<FIQ> {}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapingAllocator<FIQ> for RayonConnectomeAllocator<FIQ> {}


//region Handlers

// Nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditNothing> for RayonConnectomeAllocator<FIQ> {
    type ConnectomeData = RayonData<FIQ>;

    async fn handle_edit(&mut self, _edit: ConnectomeEditNothing, _data: &mut Self::ConnectomeData) -> Result<<ConnectomeEditNothing as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantNothing)
    }
}

// Edit Cortical area properties
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCorticalAreaProperties<FIQ>> for RayonConnectomeAllocator<FIQ> {
    type ConnectomeData = RayonData<FIQ>;

    async fn handle_edit(&mut self, edit: ConnectomeEditCorticalAreaProperties<FIQ>, data: &mut Self::ConnectomeData) -> Result<<ConnectomeEditCorticalAreaProperties<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        
        if let Some(cortical_areas) = self.get_cortical_details_mut(&edit.engine_cortical_index) {
            todo!()
        } else {
            Err(ConnectomeEditError::InvalidCorticalAreaIndex(edit.engine_cortical_index))
        }
        
    }
}


// region Resizing

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapingAllocator<FIQ> for RayonConnectomeAllocator<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaAdd<FIQ>, ConnectomeData=<Self as ConnectomeAllocatorData>::AllocatorConnectomeData> for RayonConnectomeAllocator<FIQ> {
    type ConnectomeData = ();

    async fn handle_reshape(&mut self, step: ConnectomeReshapeStepCorticalAreaAdd<FIQ>, data: &mut Self::ConnectomeData) -> Result<ConnectomeReshapeStepCorticalAreaAdd<FIQ>::Resultant, ConnectomeReshapeError<FIQ>> {
        todo!()
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalMappingAdd<FIQ>, ConnectomeData=<Self as ConnectomeAllocatorData>::AllocatorConnectomeData> for RayonConnectomeAllocator<FIQ> {
    type ConnectomeData = ();

    async fn handle_reshape(&mut self, step: ConnectomeReshapeStepCorticalMappingAdd<FIQ>, data: &mut Self::ConnectomeData) -> Result<ConnectomeReshapeStepCorticalMappingAdd<FIQ>::Resultant, ConnectomeReshapeError<FIQ>> {
        todo!()
    }
}


#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaAdd<FIQ>> for RayonConnectomeAllocator<FIQ> {
    type ConnectomeData = RayonData<FIQ>;

    async fn handle_reshape(&mut self, _step: ConnectomeReshapeStepCorticalAreaAdd<FIQ>, _data: &mut Self::ConnectomeData) -> Result<<ConnectomeReshapeStepCorticalAreaAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        todo!()
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalMappingAdd<FIQ>> for RayonConnectomeAllocator<FIQ> {
    type ConnectomeData = RayonData<FIQ>;

    async fn handle_reshape(&mut self, _step: ConnectomeReshapeStepCorticalMappingAdd<FIQ>, _data: &mut Self::ConnectomeData) -> Result<<ConnectomeReshapeStepCorticalMappingAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        todo!()
    }
}

//endregion

//endregion