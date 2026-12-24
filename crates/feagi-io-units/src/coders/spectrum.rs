//! Sound spectra: one column per frequency, and the phase step of a column is its place along Y.
//! A voxel sits at `(channel * columns + column, phase_step, 0)` and fires with the magnitude,
//! from 0 to 1.

use core::num::{NonZeroU16, NonZeroU32};

use super::blocks::first_x;
use super::{require_len, CoderError, SinkFull, Voxel};

/// One column of a spectrum. A silent column has no magnitude and phase step 0.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SpectrumColumn {
    pub magnitude: f32,
    pub phase_step: u32,
}

/// An area of spectra side by side, one per channel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SpectrumLayout {
    channels: NonZeroU16,
    columns: NonZeroU32,
    phase_steps: NonZeroU32,
}

impl SpectrumLayout {
    /// A unit's coder comes from `CheckedUnit::coder`. The voxels of all channels must fit in 32 bits.
    pub fn new(channels: NonZeroU16, columns: u32, phase_steps: u32) -> Result<Self, CoderError> {
        let layout = Self {
            channels,
            columns: NonZeroU32::new(columns).ok_or(CoderError::BadLayout)?,
            phase_steps: NonZeroU32::new(phase_steps).ok_or(CoderError::BadLayout)?,
        };
        u32::from(channels.get())
            .checked_mul(columns)
            .and_then(|voxels| voxels.checked_mul(phase_steps))
            .ok_or(CoderError::AreaTooLarge)?;
        Ok(layout)
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    /// The columns of one channel.
    pub const fn columns(&self) -> u32 {
        self.columns.get()
    }

    pub const fn phase_steps(&self) -> u32 {
        self.phase_steps.get()
    }

    /// The scratch columns a decode needs: none, the spectra are written into the caller's buffer.
    pub const fn scratch_columns(&self) -> usize {
        0
    }

    /// The columns of the spectra of all channels, which `decode` needs.
    pub const fn columns_total(&self) -> usize {
        self.columns.get() as usize * self.channels.get() as usize
    }

    /// The voxels of one channel's spectrum, one for each column that is above 0 and not
    /// silent. A magnitude above 1 is written as 1, and not-a-number as it is, as the old frame
    /// kept it. The spectrum must have exactly the columns of the layout, and every phase step,
    /// also of a silent column, must be inside the layout: nothing is written otherwise.
    pub fn encode(&self, channel: u16, spectrum: &[SpectrumColumn], mut write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        let first_x = first_x(self.channels, self.columns, channel)?;
        if spectrum.len() != self.columns() as usize {
            return Err(CoderError::WrongGridLength {
                expected: self.columns(),
                got: u32::try_from(spectrum.len()).unwrap_or(u32::MAX),
            });
        }
        if let Some(column) = spectrum.iter().find(|column| column.phase_step >= self.phase_steps()) {
            return Err(CoderError::PhaseStepOutOfRange {
                phase_step: column.phase_step,
                steps: self.phase_steps(),
            });
        }
        for (x, column) in (first_x..).zip(spectrum) {
            if column.magnitude > 0.0 || column.magnitude.is_nan() {
                write(Voxel::new(x, column.phase_step, 0, column.magnitude.clamp(0.0, 1.0)))?;
            }
        }
        Ok(())
    }

    /// Reads the voxels of one burst into the spectra of the channels, one after another in
    /// `spectra`. Every column of every channel is made silent first and every flag in `changed`
    /// is set, also when the burst has no voxel at all, so a burst must come in one piece. A voxel
    /// outside the area, or at a Z above 0, is skipped, and so is a strength of 0 or less.
    /// Strengths are kept in 0 to 1, the strongest voxel of a column wins and the first of
    /// equals.
    pub fn decode<'v>(
        &self,
        voxels: impl Iterator<Item = &'v Voxel>,
        spectra: &mut [SpectrumColumn],
        changed: &mut [bool],
    ) -> Result<(), CoderError> {
        let total = self.columns_total();
        require_len(spectra.len(), total)?;
        require_len(changed.len(), usize::from(self.channels.get()))?;
        let spectra = spectra.get_mut(..total).ok_or(CoderError::BadLayout)?;
        spectra.fill(SpectrumColumn::default());
        changed.iter_mut().take(usize::from(self.channels.get())).for_each(|flag| *flag = true);
        for voxel in voxels {
            let [x, y, z] = voxel.xyz();
            if y >= self.phase_steps() || z != 0 {
                continue;
            }
            let strength = voxel.strength_value().clamp(0.0, 1.0);
            if strength <= 0.0 {
                continue;
            }
            let Some(column) = usize::try_from(x).ok().and_then(|index| spectra.get_mut(index)) else {
                continue;
            };
            if strength > column.magnitude {
                *column = SpectrumColumn {
                    magnitude: strength,
                    phase_step: y,
                };
            }
        }
        Ok(())
    }
}
