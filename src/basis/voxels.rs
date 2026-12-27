use crate::basis::collections::quant_indexed::spatial::SpatialQuantIndexedOwning;
use crate::basis::collections::spatial::spatial_indexer::SpatialIndexerOf;
use crate::basis::{create_wrapped_quantized_decimal, create_wrapped_quantized_unsigned_integer, create_wrapped_unsigned_integer_spatial_dimensions};

create_wrapped_quantized_decimal!(
    /// Represents the Membrane Potential of the neuron(s) in a voxel. Most of the time, each
    /// voxel contains a single neuron, but in cases where there are more, they are averaged to
    /// make this
    pub CorticalAreaVoxelPotential
);

create_wrapped_quantized_unsigned_integer!(
    /// A generic count of neurons
    pub VoxelCount
);

// No linear collection needed, right?

//region Dimensional Collections

create_wrapped_quantized_unsigned_integer!(
    /// Index of a voxel along one of the XYZ directions within a cortical area
    pub CorticalAreaVoxelCoordinateAxisPosition
);

create_wrapped_unsigned_integer_spatial_dimensions!(
    num_dimensions: 3;
    marker: /// Marks spatial types that address the voxels of a cortical area
        pub CorticalAreaVoxelMarker;
    linear: /// Represents the index of a voxel in a collection using a single uint value, ordered by
        /// the indexer in use
        pub CorticalAreaVoxelLinearIndex;
    count: /// The number of voxels within a dimensional cortical area
        pub CorticalAreaVoxelCount;
    coordinate: /// Defines the position of a voxel in a voxel cortical area
        pub CorticalAreaVoxelCoordinates;
    dimension: /// Defines the voxel dimensions of a voxel cortical area
        pub CorticalAreaVoxelDimensions;
    indexer: /// Spatial indexer for the voxels of a cortical area, with the indexer kind chosen by `Of`
        pub CorticalAreaVoxelIndexer;
);

/// A collection of Cortical Area Voxels that owns all its inner fields, with the indexer kind
/// chosen by `Of`
pub type CorticalAreaVoxels<QI, QP, Of, S> = SpatialQuantIndexedOwning<
    CorticalAreaVoxelMarker,
    CorticalAreaVoxelLinearIndex<QI>,
    CorticalAreaVoxelCount<QI>,
    <Of as SpatialIndexerOf<3>>::Indexer<QI>,
    S,
    CorticalAreaVoxelPotential<QP>,
    3,
>;

//endregion
