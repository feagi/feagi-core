//! Percentages: one or more values per channel, each written as voxels along the depth of its
//! column. The shared helpers here also serve the other coders.

use core::num::{NonZeroU16, NonZeroU32};

use feagi_basis::quantization::quantizable::{
    PercentageSigned, PercentageUnsigned, QuantizedSignedPercentageTrait, QuantizedUnsignedPercentageTrait,
};

use super::{check_depth, require_len, CoderError, SinkFull, Voxel};
use crate::coding::{Placement, ValueCount};

/// The first power of one half that is below the smallest 32-bit number.
const FIRST_WEIGHTLESS_POWER: u32 = 150;

/// `0.5` to the power `n`, exact in 32 bits: `0` from the power where the smallest number
/// runs out.
pub const fn half_power(n: u32) -> f32 {
    if n < 127 {
        f32::from_bits((127 - n) << 23)
    } else if n < FIRST_WEIGHTLESS_POWER {
        f32::from_bits(1 << (149 - n))
    } else {
        0.0
    }
}

/// What one column adds up while a decoder reads the voxels of a burst. A linear column keeps
/// the sum of the Z of its voxels; a fractional column keeps the running sum of the weights
/// (as the bits of a 32-bit number). Both keep how many voxels there were.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Column {
    sum: u32,
    count: u32,
}

impl Column {
    /// Forgets everything read so far.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether any voxel fell in this column.
    pub const fn has_voxels(&self) -> bool {
        self.count > 0
    }

    fn count_voxel(&mut self) {
        self.count = self.count.saturating_add(1);
    }

    pub(crate) fn add(&mut self, placement: Placement, z: u32) {
        self.count_voxel();
        match placement {
            Placement::Linear => self.sum = self.sum.saturating_add(z),
            Placement::Fractional => self.sum = (self.running_sum() + half_power(z.saturating_add(1))).to_bits(),
        }
    }

    fn running_sum(&self) -> f32 {
        f32::from_bits(self.sum)
    }

    fn take_away(&mut self, z: u32) {
        self.sum = (self.running_sum() - half_power(z.saturating_add(1))).to_bits();
    }

    /// The value of a column of an unsigned percentage. Only for a column with voxels.
    pub(crate) fn unsigned_value(&self, placement: Placement, depth: u32) -> f32 {
        match placement {
            Placement::Linear => {
                let last = depth.saturating_sub(1);
                if last == 0 {
                    return 1.0;
                }
                1.0 - self.sum as f32 / (last as f32 * self.count as f32)
            }
            Placement::Fractional => self.running_sum(),
        }
    }

    /// The value of one of the two columns of a signed percentage, linear. An empty column
    /// counts as 0.
    pub(crate) fn side_value(&self, depth: u32) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        1.0 - self.sum as f32 / (depth as f32 * self.count as f32)
    }

    /// The value of the single column of a signed linear percentage: Z 0 is +1, the last Z is -1.
    pub(crate) fn along_depth_value(&self, depth: u32) -> f32 {
        let last = depth.saturating_sub(1) as f32;
        if last <= 0.0 {
            return 0.0;
        }
        let average = self.sum as f32 / self.count as f32;
        (1.0 - 2.0 * (average / last)).clamp(-1.0, 1.0)
    }
}

/// The columns of one channel for these settings.
pub(crate) const fn columns_of(values: ValueCount, signed: bool, placement: Placement) -> u32 {
    if signed && values.count() == 1 && matches!(placement, Placement::Linear) {
        1
    } else if signed {
        2 * values.count()
    } else {
        values.count()
    }
}

/// How the values of an area sit in columns and along the depth. A muscle is a percentage
/// area whose silent channels read 0 in every burst.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PercentageLayout {
    channels: NonZeroU16,
    values: ValueCount,
    signed: bool,
    placement: Placement,
    depth: NonZeroU32,
    zero_when_silent: bool,
}

impl PercentageLayout {
    /// A layout, or an error when the depth is 0 or more than `MAX_DEPTH`. A unit's coder comes
    /// from `CheckedUnit::coder`, which fits it to the areas.
    pub fn new(channels: NonZeroU16, values: ValueCount, signed: bool, placement: Placement, depth: u32) -> Result<Self, CoderError> {
        let depth = check_depth(depth)?;
        Ok(Self {
            channels,
            values,
            signed,
            placement,
            depth,
            zero_when_silent: false,
        })
    }

    /// The layout of a muscle: one unsigned value per channel, and a silent channel reads 0.
    /// A unit's coder comes from `CheckedUnit::coder`.
    pub fn muscle(channels: NonZeroU16, placement: Placement, depth: u32) -> Result<Self, CoderError> {
        let mut layout = Self::new(channels, ValueCount::One, false, placement, depth)?;
        layout.zero_when_silent = true;
        Ok(layout)
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn values(&self) -> ValueCount {
        self.values
    }

    pub const fn signed(&self) -> bool {
        self.signed
    }

    pub const fn placement(&self) -> Placement {
        self.placement
    }

    pub const fn depth(&self) -> u32 {
        self.depth.get()
    }

    /// Whether a silent channel reads 0 in every burst.
    pub const fn zero_when_silent(&self) -> bool {
        self.zero_when_silent
    }

    /// Whether a signed value sits in one column, with its sign along the depth.
    pub const fn sign_along_depth(&self) -> bool {
        self.signed && self.values.count() == 1 && matches!(self.placement, Placement::Linear)
    }

    /// The columns of one channel: 1 for a signed single value in linear placement; 2 per
    /// signed value otherwise (plus, then minus); 1 per unsigned value.
    pub const fn columns_per_channel(&self) -> u32 {
        columns_of(self.values, self.signed, self.placement)
    }

    /// The scratch columns a decode needs: the columns of the whole area.
    pub const fn scratch_columns(&self) -> usize {
        self.columns_per_channel() as usize * self.channels.get() as usize
    }

    /// The values of the whole area, one entry per value of every channel.
    pub const fn values_total(&self) -> u32 {
        self.values.count() * self.channels.get() as u32
    }

    /// Writes the voxels of one channel. All values are checked before the first voxel goes out.
    pub fn encode(&self, channel: u16, values: &[f32], mut write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        if channel >= self.channels.get() {
            return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
        }
        let count = self.values.count();
        if usize::try_from(count).ok() != Some(values.len()) {
            return Err(CoderError::WrongValueCount {
                expected: count as u8,
                got: u32::try_from(values.len()).unwrap_or(u32::MAX),
            });
        }
        for (place, value) in values.iter().enumerate() {
            let in_range = if self.signed {
                PercentageSigned::<f32>::new_checked(*value).is_ok()
            } else {
                PercentageUnsigned::<f32>::new_checked(*value).is_ok()
            };
            if !in_range {
                return Err(CoderError::ValueOutOfRange {
                    value: u8::try_from(place).unwrap_or(u8::MAX),
                });
            }
        }
        let first_column = u32::from(channel) * self.columns_per_channel();
        for (index, value) in (0u32..).zip(values.iter().copied()) {
            let mut put = |column: u32, z: u32| write(Voxel::new(first_column + column, 0, z, 1.0));
            if self.signed {
                self.encode_signed(index, value, &mut put)?;
            } else {
                self.encode_unsigned(index, value, &mut put)?;
            }
        }
        Ok(())
    }

    fn last_z(&self) -> u32 {
        self.depth.get().saturating_sub(1)
    }

    fn linear_z(&self, size: f32) -> u32 {
        // `as` drops the fraction of a number that is not below 0, which is the floor
        (((1.0 - size) * self.depth.get() as f32) as u32).min(self.last_z())
    }

    fn encode_unsigned(&self, index: u32, value: f32, put: &mut impl FnMut(u32, u32) -> Result<(), SinkFull>) -> Result<(), SinkFull> {
        match self.placement {
            Placement::Linear => put(index, self.linear_z(value)),
            Placement::Fractional => {
                if value == 0.0 {
                    put(index, self.depth.get() - 1)
                } else {
                    self.fractional_voxels(value, |z| put(index, z))
                }
            }
        }
    }

    fn encode_signed(&self, index: u32, value: f32, put: &mut impl FnMut(u32, u32) -> Result<(), SinkFull>) -> Result<(), SinkFull> {
        if self.sign_along_depth() {
            let last = self.last_z();
            let z = ((((1.0 - value) / 2.0) * last as f32) as u32).min(last);
            return put(0, z);
        }
        let (plus, minus) = (2 * index, 2 * index + 1);
        if value == 0.0 {
            // Zero lights the smallest voxel of both columns
            put(plus, self.depth.get() - 1)?;
            return put(minus, self.depth.get() - 1);
        }
        let (column, size) = if value < 0.0 { (minus, -value) } else { (plus, value) };
        match self.placement {
            Placement::Linear => put(column, self.linear_z(size)),
            Placement::Fractional => self.fractional_voxels(size, |z| put(column, z)),
        }
    }

    /// Calls `put` with the Z of every voxel of a fractional value, largest weight first.
    fn fractional_voxels(&self, size: f32, mut put: impl FnMut(u32) -> Result<(), SinkFull>) -> Result<(), SinkFull> {
        let mut rest = size;
        for z in 0..self.depth.get() {
            let weight = half_power(z.saturating_add(1));
            // From Z 149 on a weight is 0, and the old core lit every further voxel
            // of the column. The voxels now stop where the weight is gone.
            if weight == 0.0 {
                break;
            }
            if rest >= weight {
                rest -= weight;
                put(z)?;
            }
        }
        Ok(())
    }

    /// Reads the voxels of one burst. `columns` is scratch with one entry per column of the
    /// area. `values` keeps one entry per value of every channel: a silent column leaves its
    /// value as it is. `changed` has one entry per channel and is set when the channel had
    /// voxels in this burst (or, for a muscle, in every burst); it is never cleared here.
    pub fn decode<'v>(
        &self,
        voxels: impl Iterator<Item = &'v Voxel> + Clone,
        columns: &mut [Column],
        values: &mut [f32],
        changed: &mut [bool],
    ) -> Result<(), CoderError> {
        require_len(values.len(), self.values_total() as usize)?;
        require_len(changed.len(), usize::from(self.channels.get()))?;
        self.read_columns(voxels, columns)?;
        let columns = columns.get(..self.scratch_columns()).ok_or(CoderError::BadLayout)?;

        let per_channel = self.columns_per_channel() as usize;
        let count = self.values.count() as usize;
        for ((its_columns, its_values), flag) in columns.chunks(per_channel).zip(values.chunks_mut(count)).zip(changed.iter_mut()) {
            let mut any = false;
            for (index, value) in its_values.iter_mut().enumerate() {
                if let Some(read) = self.read_value(its_columns, index) {
                    *value = read;
                    any = true;
                }
            }
            if any {
                *flag = true;
            } else if self.zero_when_silent {
                its_values.iter_mut().for_each(|value| *value = 0.0);
                *flag = true;
            }
        }
        Ok(())
    }

    /// Clears the columns and adds up the voxels of one burst in them. `columns` is scratch with
    /// one entry per column of the area.
    pub(crate) fn read_columns<'v>(&self, voxels: impl Iterator<Item = &'v Voxel> + Clone, columns: &mut [Column]) -> Result<(), CoderError> {
        let columns_total = self.scratch_columns();
        require_len(columns.len(), columns_total)?;
        let columns = columns.get_mut(..columns_total).ok_or(CoderError::BadLayout)?;
        columns.iter_mut().for_each(Column::clear);

        let fractional_signed = self.signed && matches!(self.placement, Placement::Fractional);
        let depth = self.depth.get();
        // A signed fractional value takes the voxels of its plus column first and then takes
        // away those of its minus column, in one running sum
        for pass in 0..if fractional_signed { 2 } else { 1 } {
            for (x, z) in voxels.clone().filter_map(Voxel::live_xz) {
                let x = x as usize;
                if z >= depth || x >= columns_total {
                    continue;
                }
                let adds = !fractional_signed || (pass == 0 && x.is_multiple_of(2));
                if adds {
                    if let Some(column) = columns.get_mut(x) {
                        column.add(self.placement, z);
                    }
                } else if pass == 1 && !x.is_multiple_of(2) {
                    if let Some(column) = columns.get_mut(x) {
                        column.count_voxel();
                    }
                    if let Some(plus) = columns.get_mut(x.saturating_sub(1)) {
                        plus.take_away(z);
                    }
                }
            }
        }
        Ok(())
    }

    /// The value at `index` of a channel, or `None` when its columns have no voxels.
    pub(crate) fn read_value(&self, columns: &[Column], index: usize) -> Option<f32> {
        let depth = self.depth.get();
        if !self.signed {
            let column = columns.get(index)?;
            return column.has_voxels().then(|| column.unsigned_value(self.placement, depth));
        }
        if self.sign_along_depth() {
            let column = columns.first()?;
            return column.has_voxels().then(|| column.along_depth_value(depth));
        }
        let plus = columns.get(2 * index)?;
        let minus = columns.get(2 * index + 1)?;
        if !plus.has_voxels() && !minus.has_voxels() {
            return None;
        }
        Some(match self.placement {
            Placement::Linear => plus.side_value(depth) - minus.side_value(depth),
            Placement::Fractional => plus.running_sum(),
        })
    }
}
