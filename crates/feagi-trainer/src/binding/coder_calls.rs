//! The calls to FEAGI's coders that several encoders and decoders share.

use std::num::NonZeroU16;

use feagi_io_units::{Column, GridLayout, PercentageLayout, Placement, ValueCount, Voxel};

use crate::error::TrainerError;

/// Turns the error of a FEAGI coder or unit into a configuration error.
pub(crate) fn config_error<E: std::fmt::Display>(error: E) -> TrainerError {
    TrainerError::Config(error.to_string())
}

/// A channel count as FEAGI's units take it: 1 to 65,535.
pub(crate) fn unit_channels(channels: u32) -> Result<NonZeroU16, TrainerError> {
    u16::try_from(channels)
        .ok()
        .and_then(NonZeroU16::new)
        .ok_or_else(|| {
            TrainerError::Config(format!(
                "a unit has 1 to {} channels, got {channels}",
                u16::MAX
            ))
        })
}

/// The voxels of a grid of `size` in which only `cells` have a value. A cell given twice keeps its
/// last value. FEAGI's grid coder limits the values to -1 to 1 and leaves out the ones near zero.
///
/// `source` starts the error about a cell outside the grid.
pub(crate) fn grid_voxels(
    size: [u32; 3],
    cells: impl IntoIterator<Item = ([u32; 3], f32)>,
    source: &str,
) -> Result<Vec<Voxel>, TrainerError> {
    let [width, height, depth] = size;
    let layout = GridLayout::new(NonZeroU16::MIN, width, height, depth).map_err(config_error)?;
    let mut grid = vec![0.0_f32; layout.values()];
    for ([x, y, z], value) in cells {
        if x >= width || y >= height || z >= depth {
            return Err(TrainerError::Config(format!(
                "{source} ({x},{y},{z}) is outside {width}x{height}x{depth}"
            )));
        }
        let index = (x as usize * height as usize + y as usize) * depth as usize + z as usize;
        grid[index] = value;
    }
    let mut voxels = Vec::new();
    layout
        .encode(0, &grid, |voxel| {
            voxels.push(voxel);
            Ok(())
        })
        .map_err(config_error)?;
    Ok(voxels)
}

/// Reads a Count Output area with `bins` voxels of depth: one value from 0 to 1 for every channel,
/// and 0 for a channel that is silent.
pub(crate) fn count_output_values(
    motor: Option<&[Voxel]>,
    channels: u32,
    bins: u32,
) -> Result<Vec<f64>, TrainerError> {
    let layout = PercentageLayout::new(
        unit_channels(channels)?,
        ValueCount::One,
        false,
        Placement::Linear,
        bins,
    )
    .map_err(config_error)?;
    let mut columns = vec![Column::default(); layout.scratch_columns()];
    let mut values = vec![0.0_f32; layout.values_total() as usize];
    let mut changed = vec![false; channels as usize];
    layout
        .decode(
            motor.unwrap_or_default().iter(),
            &mut columns,
            &mut values,
            &mut changed,
        )
        .map_err(config_error)?;
    Ok(values.into_iter().map(f64::from).collect())
}
