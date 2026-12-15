use serde::{Deserialize, Serialize};
use feagi_basis::collections::spatial_helpers::axis_order::AxisOrderDecrementing;
use feagi_basis::collections::spatial_helpers::spatial_index_context::SpatialHelper;
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions, DimensionalCorticalAreaNeuronCoordinates};
use feagi_basis::prelude::{QuantizedUnsignedIntegerTrait, SpatialCoordinate};
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use crate::neuron_models::model_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayout, NeuronLayoutChangePolicy, NeuronLayoutError, NeuronLayoutRestrictor, NeuronLayoutSparsity, NeuronLayoutTag};
use crate::quantization_levels::FeagiIndexQuantization;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NeuronLayoutVoxel<FIQ: FeagiIndexQuantization> {
    helper: SpatialHelper<FIQ::NeuronIndexCountQuant, AxisOrderDecrementing<4>, 4>
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutVoxel<FIQ> {
    /// Gets the index of the neuron at the given coordinates, the inverse of
    /// `get_neuron_layout_context`. Does NOT check that the coordinates fit this layout!
    pub fn neuron_coordinates_to_index(
        &self,
        coordinates: &DimensionalCorticalAreaNeuronCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant> {
        CorticalAreaNeuronLocalIndex::new(self.helper.coordinate_to_linear(coordinates))
    }

    /// If the given voxel lies within the XYZ dimensions of this layout
    pub fn contains_voxel(
        &self,
        voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> bool {
        // Zipping stops after XYZ, since voxels have no density axis
        voxel.as_slice().iter().zip(self.helper.get_dimensions().as_slice().iter())
            .all(|(position, size)| position.quant_to_usize() < size.quant_to_usize())
    }

    /// Gets the index of the neuron at the given density position within the given voxel.
    /// Does NOT check that the voxel or the density position fit this layout!
    pub fn voxel_neuron_to_index(
        &self,
        voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
        density_position: usize,
    ) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant> {
        let [x, y, z] = voxel.as_slice();
        self.neuron_coordinates_to_index(&SpatialCoordinate::new_coordinate([
            x.deref(),
            y.deref(),
            z.deref(),
            FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(density_position),
        ]))
    }
}

impl<FIQ: FeagiIndexQuantization, > NeuronLayout<FIQ> for NeuronLayoutVoxel<FIQ> {

    const CHANGE_POLICY: NeuronLayoutChangePolicy = NeuronLayoutChangePolicy::Fixed;
    const SPARSITY: NeuronLayoutSparsity = NeuronLayoutSparsity::Dense;

    type CorticalLevelContext = DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>;
    type NeuronLevelContext = DimensionalCorticalAreaNeuronCoordinates<FIQ::NeuronIndexCountQuant>;

    fn get_cortical_layout_context(&self) -> &Self::CorticalLevelContext {
        self.helper.get_dimensions()
    }

    fn cortical_layout_context_as_enum(context: &Self::CorticalLevelContext) -> CorticalLayoutContextEnum<FIQ> {
        CorticalLayoutContextEnum::Voxel(*context)
    }

    fn get_number_neurons_to_allocate_for(&self) -> CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant> {
        CorticalAreaNeuronCount::quant_from_usize_unchecked(
            self.helper.get_dimensions().spatial_element_count()
        )
    }

    fn get_neuron_layout_context(&self, neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Result<Self::NeuronLevelContext, NeuronLayoutError> {
        Ok(self.helper.linear_to_coordinate(neuron_index.deref()))
    }
}



#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NeuronLayoutRestrictorVoxelUnbound<FIQ: FeagiIndexQuantization>(core::marker::PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> NeuronLayoutRestrictorVoxelUnbound<FIQ> {
    pub fn new() -> Self { Self(core::marker::PhantomData) }
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutRestrictor<FIQ> for NeuronLayoutRestrictorVoxelUnbound<FIQ>
{
    type NeuronLayout = NeuronLayoutVoxel<FIQ>;

    fn validate_cortical_context(context: &<Self::NeuronLayout as NeuronLayout<FIQ>>::CorticalLevelContext) -> Result<(), NeuronLayoutError> {
        validate_quant_limits::<FIQ>(context)
    }

    fn validate_and_create_neuron_layout(context: <Self::NeuronLayout as NeuronLayout<FIQ>>::CorticalLevelContext) -> Result<Self::NeuronLayout, NeuronLayoutError> {
        Self::validate_cortical_context(&context)?;
        Ok( NeuronLayoutVoxel{ helper: SpatialHelper::new(context) } )
    }
}

/// Restricts XYZD dimensions to a specific range, lower inclusive higher exclusive
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NeuronLayoutRestrictorVoxelBound<
    FIQ: FeagiIndexQuantization,
    const X_MIN: usize,
    const Y_MIN: usize,
    const Z_MIN: usize,
    const D_MIN: usize,
    const X_MAX: usize,
    const Y_MAX: usize,
    const Z_MAX: usize,
    const D_MAX: usize,
>(core::marker::PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization, const X_MIN: usize, const Y_MIN: usize, const Z_MIN: usize,
    const D_MIN: usize, const X_MAX: usize, const Y_MAX: usize, const Z_MAX: usize, const D_MAX: usize,
> NeuronLayoutRestrictorVoxelBound<FIQ, X_MIN, Y_MIN, Z_MIN, D_MIN, X_MAX, Y_MAX, Z_MAX, D_MAX> {
    pub fn new() -> Self { Self(core::marker::PhantomData) }
}

impl<FIQ: FeagiIndexQuantization,
    const X_MIN: usize,
    const Y_MIN: usize,
    const Z_MIN: usize,
    const D_MIN: usize,
    const X_MAX: usize,
    const Y_MAX: usize,
    const Z_MAX: usize,
    const D_MAX: usize,> NeuronLayoutRestrictor<FIQ> for
NeuronLayoutRestrictorVoxelBound<FIQ, X_MIN, Y_MIN, Z_MIN, D_MIN, X_MAX, Y_MAX, Z_MAX, D_MAX> {
    type NeuronLayout = NeuronLayoutVoxel<FIQ>;

    fn validate_cortical_context(context: &<Self::NeuronLayout as NeuronLayout<FIQ>>::CorticalLevelContext) -> Result<(), NeuronLayoutError> {
        validate_quant_limits::<FIQ>(context)?;
        let [x, y, z, d] = context.as_slice();
        if  x.quant_to_usize() < X_MIN || x.quant_to_usize() >= X_MAX {
            Err(NeuronLayoutRestrictionVoxelError::ExceedsXYZBounds)?
        };
        if  y.quant_to_usize() < Y_MIN || y.quant_to_usize() >= Y_MAX {
            Err(NeuronLayoutRestrictionVoxelError::ExceedsXYZBounds)?
        };
        if  z.quant_to_usize() < Z_MIN || z.quant_to_usize() >= Z_MAX {
            Err(NeuronLayoutRestrictionVoxelError::ExceedsXYZBounds)?
        };
        if  d.quant_to_usize() < D_MIN || d.quant_to_usize() >= D_MAX {
            Err(NeuronLayoutRestrictionVoxelError::ExceedsXYZBounds)?
        };
        Ok(())
    }

    fn validate_and_create_neuron_layout(context: <Self::NeuronLayout as NeuronLayout<FIQ>>::CorticalLevelContext) -> Result<Self::NeuronLayout, NeuronLayoutError> {
        Self::validate_cortical_context(&context)?;
        Ok( NeuronLayoutVoxel{ helper: SpatialHelper::new(context) } )
    }
}

fn validate_quant_limits<FIQ: FeagiIndexQuantization>(
    context: &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>
) -> Result<(), NeuronLayoutError> {
    let [x, y, z, d ] = context.as_slice();
    let mut r = x.quant_to_usize().checked_mul(y.quant_to_usize()).ok_or_else(
        || NeuronLayoutError::ViolatesQuantizationMax
    )?;
    r = r.checked_mul(z.quant_to_usize()).ok_or_else(
        || NeuronLayoutError::ViolatesQuantizationMax
    )?;
    r.checked_mul(d.quant_to_usize()).ok_or_else(
        || NeuronLayoutError::ViolatesQuantizationMax
    )?;
    Ok(())
}


#[derive(Debug, thiserror::Error, Clone, Hash, Copy)]
pub enum NeuronLayoutRestrictionVoxelError {
    #[error("Given Voxel Dimensions exceed stated XYZ Bounds!")]
    ExceedsXYZBounds
}



/// Neuron Layout Type of Voxel
#[derive(Copy, Clone, Debug)]
pub struct NeuronLayoutTagVoxel;

impl NeuronLayoutTag for NeuronLayoutTagVoxel {
    type Layout<FIQ: FeagiIndexQuantization> = NeuronLayoutVoxel<FIQ>;
}








