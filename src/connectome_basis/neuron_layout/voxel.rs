use core::fmt::Debug;
use core::marker::PhantomData;
use serde::{Deserialize, Serialize};
use crate::basis::collections::spatial::spatial_indexer::SpatialIndexerOfEnum;
use crate::basis::collections::spatial::writer::SpatialIndexerWriter;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions, DimensionalCorticalAreaNeuronCoordinates, DimensionalCorticalAreaNeuronIndexer};
use crate::connectome_basis::neuron_layout::{NeuronLayoutParameters, NeuronLayoutError, NeuronLayoutTag, NeuronLayoutEnum, CorticalLayoutContextEnum};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;


/// Defines the layout as a grid of voxels, with a 4th dimension used as density. Ordering of 
/// data in memory may differ (various axis orders supported)
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct NeuronLayoutVoxel<FIQ: FeagiIndexQuantization> {
    spatial_indexer: DimensionalCorticalAreaNeuronIndexer<FIQ::NeuronIndexCountQuant, SpatialIndexerOfEnum>
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutVoxel<FIQ> {
    
    pub fn new_with_writer<Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant,4 >> (
        dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>)
        -> Self {
        Self {
            spatial_indexer: DimensionalCorticalAreaNeuronIndexer::<FIQ::NeuronIndexCountQuant, SpatialIndexerOfEnum>::new_with_writer::<Order>(dimensions)
        }
    }

    /// Dimensions XYZ and density from any integer type, an error instead of a cut where the index level cannot count them.
    /// [`Self::new_with_writer`] takes sizes that were already checked, as these are
    pub fn checked_dimensions<Size: QuantizedUnsignedIntegerTrait>(
        sizes: [Size; 4],
    ) -> Result<DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>, NeuronLayoutRestrictionVoxelError> {
        let neurons = sizes.iter().try_fold(1u64, |total, size| total.checked_mul(size.quant_to_u64_unchecked()));
        neurons
            .and_then(|count| FIQ::NeuronIndexCountQuant::try_from_quantization(count).ok())
            .ok_or(NeuronLayoutRestrictionVoxelError::TooManyNeurons)?;
        // Each size is at most their product, so it fits the type, unless one is zero
        let sizes: [FIQ::NeuronIndexCountQuant; 4] = sizes.map(FIQ::NeuronIndexCountQuant::from_quantization_clamped);
        DimensionalCorticalAreaDimensions::new(sizes.map(QuantizedUnsignedIntegerTrait::from_quantization_unchecked))
            .map_err(|_| NeuronLayoutRestrictionVoxelError::ZeroSize)
    }

    /// If the given voxel lies within the XYZ dimensions of this layout
    pub fn contains_voxel(&self, voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>) -> bool {
        // Zipping stops after XYZ, since voxels have no density axis
        voxel.as_slice().iter().zip(self.spatial_indexer.get_dimensions().as_slice().iter())
            .all(|(position, size)| position.quant_to_u64_unchecked() < size.quant_to_u64_unchecked())
    }

    /// Gets the index of the neuron at the given density position within the given voxel.
    /// Does NOT check that the voxel or the density position fit this layout!
    pub fn voxel_neuron_to_index(
        &self,
        voxel: &CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
        density_position: FIQ::NeuronIndexCountQuant,
    ) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant> {
        let [x, y, z] = voxel.as_slice().map(QuantizedUnsignedIntegerTrait::from_quantization_unchecked);
        let density_position = QuantizedUnsignedIntegerTrait::from_quantization_unchecked(density_position);
        self.spatial_indexer.coordinate_to_linear_index_unchecked(DimensionalCorticalAreaNeuronCoordinates::new([x, y, z, density_position]))
    }
}

impl<FIQ: FeagiIndexQuantization> NeuronLayoutParameters<FIQ> for NeuronLayoutVoxel<FIQ> {

    type CorticalLevelContext = DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>;
    type NeuronLevelContext = DimensionalCorticalAreaNeuronCoordinates<FIQ::NeuronIndexCountQuant>;

    fn get_cortical_layout_context(&self) -> Self::CorticalLevelContext {
        self.spatial_indexer.get_dimensions()
    }

    fn get_neuron_layout_context(&self, neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Result<Self::NeuronLevelContext, NeuronLayoutError> {
        self.spatial_indexer.linear_index_to_coordinate(*neuron_index)
            .map_err(|_| NeuronLayoutError::NeuronIndexOutOfBounds)
    }

    fn get_neuron_layout_context_unchecked(&self, neuron_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Self::NeuronLevelContext {
        self.spatial_indexer.linear_index_to_coordinate_unchecked(*neuron_index)
    }

    fn get_number_neurons_to_allocate_for(&self) -> CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant> {
        self.spatial_indexer.get_allocated_count()
    }

    fn into_enum(self) -> NeuronLayoutEnum<FIQ> {
        NeuronLayoutEnum::Voxel(self)
    }

    fn ref_from_enum(layout: &NeuronLayoutEnum<FIQ>) -> Option<&Self> {
        layout.as_voxel()
    }

    fn copy_cortical_layout_context_as_enum(&self) -> CorticalLayoutContextEnum<FIQ> {
        CorticalLayoutContextEnum::Voxel(self.get_cortical_layout_context())
    }
}

impl<FIQ: FeagiIndexQuantization> From<NeuronLayoutVoxel<FIQ>> for NeuronLayoutEnum<FIQ> {
    fn from(value: NeuronLayoutVoxel<FIQ>) -> Self {
        value.into_enum()
    }
}


/// Neuron Layout Type of Voxel (does not contain voxel order)
#[derive(Clone, Debug)]
pub struct NeuronLayoutTagVoxel;

impl NeuronLayoutTag for NeuronLayoutTagVoxel {
    type Layout<FIQ: FeagiIndexQuantization> = NeuronLayoutVoxel<FIQ>;
}

#[derive(Debug, thiserror::Error, Clone, Hash, Copy)]
pub enum NeuronLayoutRestrictionVoxelError {
    #[error("Given Voxel Dimensions exceed stated XYZ Bounds!")]
    ExceedsXYZBounds,
    #[error("The area has more neurons than the index level of this brain can count")]
    TooManyNeurons,
    #[error("An area cannot have a size of zero")]
    ZeroSize,
}











