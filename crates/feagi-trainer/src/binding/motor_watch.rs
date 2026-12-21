//! What the brain's frames say, burst by burst: whether it runs, which sensor frame it has used,
//! and which motor output counts as the answer to the sample being presented.
//!
//! FEAGI sends one frame after every burst and names only the motor areas that fired. A burst is
//! an output when a motor area fired in it, or when it is the first silent one after firing. The
//! newest output wins. Bursts from before the submitted sensor frame was used don't count, so a
//! sample never gets the answer to an earlier one.

use feagi_pns::frames::{BrainHeader, BrainState};
use feagi_pns::registry::is_newer;

use crate::binding::voxel_frame::VoxelFrame;
use crate::error::TrainerError;

/// Follows the frames of one brain.
#[derive(Debug, Clone, Default)]
pub(crate) struct MotorWatch {
    bursts_seen: u64,
    paused: bool,
    newest_used: Option<u32>,
    /// The first sensor frame of the sample that is presented now.
    counts_from: Option<u32>,
    was_firing: bool,
    output: Option<VoxelFrame>,
}

impl MotorWatch {
    /// Takes in one frame. An error when the brain can't go on with this run.
    pub(crate) fn note(
        &mut self,
        header: &BrainHeader,
        motor: VoxelFrame,
    ) -> Result<(), TrainerError> {
        if let Some((sequence, error)) = header.refused {
            return Err(TrainerError::Runtime(format!(
                "FEAGI refused sensor frame {sequence}: {error}"
            )));
        }
        match header.state {
            BrainState::Running => self.paused = false,
            BrainState::Paused => {
                self.paused = true;
                return Ok(());
            }
            BrainState::Replaced => {
                return Err(TrainerError::Runtime(
                    "FEAGI loaded another brain during the run".to_string(),
                ))
            }
            BrainState::AreasChanged => {
                return Err(TrainerError::Runtime(
                    "FEAGI's areas were replaced during the run".to_string(),
                ))
            }
            BrainState::Stopping => {
                return Err(TrainerError::Runtime(
                    "FEAGI stopped during the run".to_string(),
                ))
            }
            BrainState::Unknown => {
                return Err(TrainerError::Runtime(
                    "FEAGI reports a state this Trainer doesn't know".to_string(),
                ))
            }
        }
        self.bursts_seen += 1;
        self.newest_used = header.newest_sensor_frame;
        let fired = !motor.is_empty();
        let counts = self.counts_from.is_none_or(|first| self.has_used(first));
        if counts && (fired || self.was_firing) {
            self.output = Some(motor);
        }
        self.was_firing = fired;
        Ok(())
    }

    /// From here on, only bursts that used sensor frame `sequence` or a newer one count.
    pub(crate) fn begin_sample(&mut self, sequence: u32) {
        self.counts_from = Some(sequence);
        self.output = None;
    }

    /// Whether a burst has used sensor frame `sequence` or a newer one.
    pub(crate) fn has_used(&self, sequence: u32) -> bool {
        self.newest_used
            .is_some_and(|used| !is_newer(sequence, used))
    }

    /// How many bursts were seen since the start of the run.
    pub(crate) fn bursts_seen(&self) -> u64 {
        self.bursts_seen
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused
    }

    /// The newest output, once.
    pub(crate) fn take_output(&mut self) -> Option<VoxelFrame> {
        self.output.take()
    }
}

#[cfg(test)]
mod tests {
    use feagi_io_units::{MotorUnit, Unit, Voxel};
    use feagi_pns::frames::FrameError;

    use super::*;
    use crate::binding::voxel_frame::AreaPlace;

    fn header(burst: u32, newest_sensor_frame: Option<u32>) -> BrainHeader {
        BrainHeader {
            state: BrainState::Running,
            session: 1,
            burst,
            newest_sensor_frame,
            refused: None,
            microseconds_between_bursts: 1_000,
        }
    }

    fn firing(z: u32) -> VoxelFrame {
        let mut frame = VoxelFrame::new();
        frame.insert(
            AreaPlace::first_of(Unit::Motor(MotorUnit::CountOutput), 0),
            vec![Voxel::new(0, 0, z, 1.0)],
        );
        frame
    }

    #[test]
    fn the_newest_output_wins_and_is_given_once() {
        let mut watch = MotorWatch::default();
        watch.note(&header(1, None), firing(1)).unwrap();
        watch.note(&header(2, None), firing(2)).unwrap();
        assert_eq!(watch.take_output(), Some(firing(2)));
        assert_eq!(watch.take_output(), None);
    }

    #[test]
    fn only_the_first_silent_burst_after_firing_is_an_output() {
        let mut watch = MotorWatch::default();
        watch.note(&header(1, None), VoxelFrame::new()).unwrap();
        assert_eq!(watch.take_output(), None);
        watch.note(&header(2, None), firing(1)).unwrap();
        watch.note(&header(3, None), VoxelFrame::new()).unwrap();
        assert_eq!(watch.take_output(), Some(VoxelFrame::new()));
        watch.note(&header(4, None), VoxelFrame::new()).unwrap();
        assert_eq!(watch.take_output(), None);
    }

    #[test]
    fn bursts_before_the_sample_was_used_do_not_count() {
        let mut watch = MotorWatch::default();
        watch.note(&header(1, Some(4)), firing(1)).unwrap();
        watch.begin_sample(5);
        watch.note(&header(2, Some(4)), firing(1)).unwrap();
        assert!(!watch.has_used(5));
        assert_eq!(watch.take_output(), None);
        watch.note(&header(3, Some(5)), firing(3)).unwrap();
        assert!(watch.has_used(5));
        assert_eq!(watch.take_output(), Some(firing(3)));
    }

    #[test]
    fn a_pause_is_not_a_burst() {
        let mut watch = MotorWatch::default();
        let mut paused = header(1, None);
        paused.state = BrainState::Paused;
        watch.note(&paused, VoxelFrame::new()).unwrap();
        assert!(watch.is_paused());
        assert_eq!(watch.bursts_seen(), 0);
        watch.note(&header(2, None), VoxelFrame::new()).unwrap();
        assert!(!watch.is_paused());
        assert_eq!(watch.bursts_seen(), 1);
    }

    #[test]
    fn a_refused_frame_and_a_brain_that_leaves_are_errors() {
        let mut refused = header(1, None);
        refused.refused = Some((7, FrameError::TooShort));
        let error = MotorWatch::default()
            .note(&refused, VoxelFrame::new())
            .unwrap_err();
        assert!(error.to_string().contains("sensor frame 7"), "{error}");
        for state in [BrainState::Replaced, BrainState::AreasChanged, BrainState::Stopping] {
            let mut last = header(0, None);
            last.state = state;
            assert!(matches!(
                MotorWatch::default().note(&last, VoxelFrame::new()),
                Err(TrainerError::Runtime(_))
            ));
        }
    }
}
