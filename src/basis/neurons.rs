use crate::basis::collections::quant_indexed::spatial::SpatialQuantIndexedOwning;
use crate::basis::collections::spatial::spatial_indexer::SpatialIndexerOf;
use crate::basis::prelude::QuantIndexed;
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use crate::basis::{create_wrapped_quantized_decimal, create_wrapped_quantized_unsigned_integer, create_wrapped_unsigned_integer_spatial_dimensions};

create_wrapped_quantized_decimal!(
    /// Represents the Membrane Potential of a single neuron
    pub CorticalAreaNeuronPotential
);

create_wrapped_quantized_unsigned_integer!(
    /// A generic count of neurons
    pub NeuronCount
);

//region Linear Collections

/// Membrane potentials of the neurons in one cortical area, in the backing store `Store`.
pub type CorticalAreaNeuronData<QI, Store> = QuantIndexed<CorticalAreaNeuronLocalIndex<QI>, Store>;

#[cfg(feature = "alloc")]
pub type CorticalAreaNeuronDataVector<QI, QP> = QuantIndexed<CorticalAreaNeuronLocalIndex<QI>, Vec<CorticalAreaNeuronPotential<QP>>>;

pub type CorticalAreaNeuronDataArray<QI, QP, const N: usize> = QuantIndexed<CorticalAreaNeuronLocalIndex<QI>, [CorticalAreaNeuronPotential<QP>; N]>;

pub type CorticalAreaNeuronDataSlice<'a, QI, QP> = QuantIndexed<CorticalAreaNeuronLocalIndex<QI>, &'a [CorticalAreaNeuronPotential<QP>]>;

pub type CorticalAreaNeuronDataSliceMut<'a, QI, QP> = QuantIndexed<CorticalAreaNeuronLocalIndex<QI>, &'a mut [CorticalAreaNeuronPotential<QP>]>;

//endregion

//region Dimensional Collections

create_wrapped_unsigned_integer_spatial_dimensions!(
    num_dimensions: 4;
    marker: /// Marks spatial types that address the neurons of a dimensional cortical area
        pub DimensionalCorticalAreaNeuronMarker;
    linear: /// Index of a neuron relative to its parent cortical area
        pub CorticalAreaNeuronLocalIndex;
    count: /// The number of neurons (not voxels) within a cortical area
        pub CorticalAreaNeuronCount;
    coordinate: /// Defines the 4D coordinates of a dimensional neuron
        pub DimensionalCorticalAreaNeuronCoordinates;
    dimension: /// Defines the 4D dimensions of a dimensional cortical area
        pub DimensionalCorticalAreaDimensions;
    indexer: /// Spatial indexer for the neurons of a dimensional cortical area, with the indexer kind
        /// chosen by `Of`
        pub DimensionalCorticalAreaNeuronIndexer;
);

/// A collection of dimensional neuron potentials that owns all its inner fields, with the indexer
/// kind chosen by `Of`
pub type DimensionalCorticalAreaPotentials<QI, QP, Of, S> = SpatialQuantIndexedOwning<
    DimensionalCorticalAreaNeuronMarker,
    CorticalAreaNeuronLocalIndex<QI>,
    CorticalAreaNeuronCount<QI>,
    <Of as SpatialIndexerOf<4>>::Indexer<QI>,
    S,
    CorticalAreaNeuronPotential<QP>,
    4,
>;

//endregion
