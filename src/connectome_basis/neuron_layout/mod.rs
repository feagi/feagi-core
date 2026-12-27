//! Defines how neurons are laid out within a cortical area, in what pattern

use core::fmt::Debug;
use serde::{Deserialize, Serialize};
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_layout::voxel::{NeuronLayoutRestrictionVoxelError, NeuronLayoutVoxel};
use crate::basis::collections::spatial::writer::{SpatialIndexerWriterDecrementing, SpatialIndexerWriterIncrementing};
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

pub mod voxel;
pub mod linear;


/// Root trait for defining Neuron Layout, the struct that defines how the neurons are laid out
/// in a cortical area. Cannot construct self, must go through an external constructor that
/// validates input
pub trait NeuronLayoutParameters<FIQ: FeagiIndexQuantization, >: Clone + Debug + Sync + Send
+ serde::Serialize + serde::de::DeserializeOwned + Sized + Into<NeuronLayoutEnum<FIQ>> + 'static
{
    // Can only be constructed by `NeuronLayoutRestrictor`

    /// What data describes the cortical context that summerizes the state of the whole area
    type CorticalLevelContext: Clone + Debug + PartialEq + Send + Sync + serde::Serialize + serde::de::DeserializeOwned;

    /// The per neuron context, helps identify a neurons "location" relative to others within a
    /// cortical area
    type NeuronLevelContext;

    /// Get the saved cortical area layout context (ex: dimensions, size, etc)
    fn get_cortical_layout_context(&self) -> Self::CorticalLevelContext;

    /// Gets the struct denoting the "location" of a neuron in the context of the cortical area
    fn get_neuron_layout_context(
        &self,
        neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self::NeuronLevelContext, NeuronLayoutError>;

    /// Gets the struct denoting the "location" of a neuron in the context of the cortical area
    /// without any checking. Can result in invalid data or crashes if called with bad data!
    fn get_neuron_layout_context_unchecked(
        &self,
        neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> Self::NeuronLevelContext;

    /// Gets the (max) number of neurons that this layout encloses to have allocation for
    fn get_number_neurons_to_allocate_for(&self) -> CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>;

    fn into_enum(self) -> NeuronLayoutEnum<FIQ>;

    /// The layout held by an enum, if it is of this type
    fn ref_from_enum(layout: &NeuronLayoutEnum<FIQ>) -> Option<&Self>;

    /// Wraps a cortical level context of this layout as an enum
    fn copy_cortical_layout_context_as_enum(&self) -> CorticalLayoutContextEnum<FIQ>;
}

/// Allows defining the Neuron Layout type without knowing the FIQ in the moment
pub trait NeuronLayoutTag: Clone + Debug {
    type Layout<FIQ: FeagiIndexQuantization>: NeuronLayoutParameters<FIQ>;
}

/// Returns the Neuron Layout of the given Neuron Model at the given index quantization
pub type NeuronLayoutOf<FIQ, NM> = <<NM as NeuronModel>::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>;

/// Returns the Cortical Context of the Neuron layout of the given Neuron model at the given index Quant
pub type CorticalLayoutContextOf<FIQ, NM>
    = <<<NM as NeuronModel>::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ> as NeuronLayoutParameters<FIQ>>::CorticalLevelContext;


//region Enums

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(bound = "")]
pub enum NeuronLayoutEnum<FIQ: FeagiIndexQuantization> {
    Linear(NeuronLayoutLinear<FIQ>),
    Voxel(NeuronLayoutVoxel<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutEnum<FIQ> {
    
    pub fn as_linear(&self) -> Option<&NeuronLayoutLinear<FIQ>> {
        match &self {
            NeuronLayoutEnum::Linear(l) => {Some(l)}
            _ => None
        }
    }
    
    pub fn as_voxel(&self) -> Option<&NeuronLayoutVoxel<FIQ>> {
        match &self {
            NeuronLayoutEnum::Voxel(v) => {Some(v)}
            _ => None
        }
    }
}

/// The externally relevant context of how neurons are arranged from a cortical level
/// (ignoring internal differences such as memory layout)
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(bound = "")]
pub enum CorticalLayoutContextEnum<FIQ: FeagiIndexQuantization> {
    Linear(<NeuronLayoutLinear<FIQ> as NeuronLayoutParameters<FIQ>>::CorticalLevelContext),
    Voxel(DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>)
}


//endregion


#[derive(Debug, thiserror::Error, Clone, Hash, Copy)]
pub enum NeuronLayoutError {
    #[error("Given Neuron layout would exceed current index quantization limits!")]
    ViolatesQuantizationMax,
    #[error("Neuron Index out of Bounds!")]
    NeuronIndexOutOfBounds,
    #[error("Cortical Layout must include at least one neuron!")]
    EmptyNeuronLayout,
    #[error("Given layout fails dimensional restriction!")]
    VoxelRestriction(#[from] NeuronLayoutRestrictionVoxelError),
}




/*
/// The cortical level context of a layout as an enum
#[derive(Clone)]
pub enum CorticalLayoutContextEnum<FIQ: FeagiIndexQuantization> {
    SingleSteppedDynamic(<NeuronLayoutSingleSteppedDynamic<FIQ> as NeuronLayout<FIQ>>::CorticalLevelContext),
    Voxel(<NeuronLayoutVoxel<FIQ> as NeuronLayout<FIQ>>::CorticalLevelContext),
}



 */
