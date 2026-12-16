//! Defines how neurons are laid out within a cortical area, in what pattern

use core::fmt::Debug;
use serde::{Deserialize, Serialize};
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex};
use crate::neuron_layout::linear::NeuronLayoutLinear;
use crate::neuron_layout::voxel::{NeuronLayoutRestrictionVoxelError};
use crate::neuron_models::model_basis::NeuronModel;
use crate::quantization_levels::FeagiIndexQuantization;

pub mod voxel;
pub mod linear;


/// Root trait for defining Neuron Layout, the struct that defines how the neurons are laid out
/// in a cortical area. Cannot construct self, must go through an external constructor that
/// validates input
pub trait NeuronLayoutParameters<FIQ: FeagiIndexQuantization, >: Clone + Copy + Debug + PartialEq + Sync + Send
+ serde::Serialize + serde::de::DeserializeOwned + Sized + Into<NeuronLayoutEnum<FIQ>> + 'static
{
    // Can only be constructed by `NeuronLayoutRestrictor`
    
    /// If the neurons is stored in a dense array or some sparse structure
    const SPARSITY: NeuronLayoutSparsity;

    /// What data describes the cortical context that summerizes the state of the whole area
    type CorticalLevelContext: Clone + Debug + PartialEq + Send + Sync + serde::Serialize + serde::de::DeserializeOwned;

    /// The per neuron context, helps identify a neurons "location" relative to others within a
    /// cortical area
    type NeuronLevelContext;

    /// Get the saved cortical area layout context (ex: dimensions, size, etc)
    fn get_cortical_layout_context(&self) -> &Self::CorticalLevelContext;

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

    fn into_enum(self) -> NeuronLayoutEnum<FIQ::NeuronIndexCountQuant>;
    
    /*
    /// Wraps a cortical level context of this layout as an enum
    fn cortical_layout_context_as_enum(context: &Self::CorticalLevelContext) -> CorticalLayoutContextEnum<FIQ>;

    /// Copy the cortical level context of the layout as an enum
    fn copy_cortical_layout_context_as_enum(&self) -> CorticalLayoutContextEnum<FIQ> {
        Self::cortical_layout_context_as_enum(self.get_cortical_layout_context())
    }
     */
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
pub enum NeuronLayoutEnum<FIQ: FeagiIndexQuantization> {
    Linear(NeuronLayoutLinear<FIQ>),
    VoxelXYZ(),
    VoxelZYX(),
}

/// Is the neuron data dense (linear) or sparse
pub enum NeuronLayoutSparsity {
    Dense,
    Sparse,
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






/*
/// May impose restrictions on the cortical level context. Also responsible for spawning NeuronLayouts
pub trait NeuronLayoutRestrictor<FIQ: FeagiIndexQuantization>: Clone + Copy + Debug + PartialEq
+ Sync + Send + serde::Serialize + serde::de::DeserializeOwned + Sized + 'static
{
    /// The type of layout this supports
    type NeuronLayout: NeuronLayout<FIQ>;

    /// Simply validates the cortical level context if its valid
    fn validate_cortical_context(
        context: &<Self::NeuronLayout as NeuronLayout<FIQ>>::CorticalLevelContext
    ) -> Result<(), NeuronLayoutError>;

    /// Validates a cortical level context, then returns the Neuron Layout if its valid
    fn validate_and_create_neuron_layout(
        context: <Self::NeuronLayout as NeuronLayout<FIQ>>::CorticalLevelContext
    ) -> Result<Self::NeuronLayout, NeuronLayoutError>;

}
 */