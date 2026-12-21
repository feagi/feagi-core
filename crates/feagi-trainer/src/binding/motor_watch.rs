//! What the brain's frames say, burst by burst: whether it runs, which sensor frame it has used,
//! and which motor output counts as the answer to the sample being presented.
//!
//! FEAGI sends one frame after every burst and names only the motor areas that fired. A burst is
//! an output when a motor area fired in it, or when it is the first silent one after firing. The
//! newest output wins. Bursts from before the submitted sensor frame was used don't count, so a
//! sample never gets the answer to an earlier one.
//!
//! A sensor frame is only sure to be input for the burst that uses it first. The genome says if an
//! area holds its last frame for one more, and cameras usually don't. So a burst that got no new
//! frame may have had no input. Silence that follows from that says nothing about the sample, so it
//! doesn't replace an answer, and the sample counts as interrupted.

use feagi_pns::frames::{BrainHeader, BrainState, FrameError};
use feagi_pns::registry::is_newer;

use crate::binding::voxel_frame::VoxelFrame;
use crate::error::TrainerError;

/// How many bursts are sure to use a sensor frame if no newer one comes.
const BURSTS_OF_A_FRAME: u32 = 1;

/// Follows the frames of one brain.
#[derive(Debug, Clone, Default)]
pub(crate) struct MotorWatch {
    bursts_seen: u64,
    paused: bool,
    newest_used: Option<u32>,
    /// The first burst that used it.
    newest_used_since: u32,
    newest_burst: u32,
    /// The newest sensor frame that was sent more than once.
    newest_copied: Option<u32>,
    /// The last sensor frame FEAGI refused because it had it already, and `bursts_seen` when it
    /// first said so.
    arrived: Option<(u32, u64)>,
    /// If the sample that is presented now had a burst without input.
    was_interrupted: bool,
    /// If its answer was taken already.
    was_answered: bool,
    /// The first sensor frame of the sample that is presented now.
    counts_from: Option<u32>,
    was_firing: bool,
    output: Option<VoxelFrame>,
}

impl MotorWatch {
    /// Takes in one frame. An error when the brain can't go on with this run.
    pub(crate) fn note(&mut self, header: &BrainHeader, motor: VoxelFrame) -> Result<(), TrainerError> {
        if let Some((sequence, error)) = header.refused {
            if error == FrameError::OldSequence && self.newest_copied.is_some_and(|copied| !is_newer(sequence, copied)) {
                if self.arrived_at(sequence).is_none() {
                    self.arrived = Some((sequence, self.bursts_seen));
                }
            } else {
                return Err(TrainerError::Runtime(format!("FEAGI refused sensor frame {sequence}: {error}")));
            }
        }
        match header.state {
            BrainState::Running => self.paused = false,
            BrainState::Paused => {
                self.paused = true;
                return Ok(());
            }
            BrainState::Replaced => return Err(TrainerError::Runtime("FEAGI loaded another brain during the run".to_string())),
            BrainState::AreasChanged => return Err(TrainerError::Runtime("FEAGI's areas were replaced during the run".to_string())),
            BrainState::Stopping => return Err(TrainerError::Runtime("FEAGI stopped during the run".to_string())),
            BrainState::Unknown => return Err(TrainerError::Runtime("FEAGI reports a state this Trainer doesn't know".to_string())),
        }
        self.bursts_seen += 1;
        self.note_input(header);
        let fired = !motor.is_empty();
        let counts = self.counts_from.is_none_or(|first| self.has_used(first));
        // The burst before this one had no input, so this silence is no answer
        let had_input = self.newest_used.is_none() || header.burst.wrapping_sub(self.newest_used_since) <= BURSTS_OF_A_FRAME;
        let has_answer = !self.was_answered && self.output.as_ref().is_some_and(|output| !output.is_empty());
        if counts && (fired || (self.was_firing && (had_input || !has_answer))) {
            self.output = Some(motor);
        }
        self.was_firing = fired;
        Ok(())
    }

    fn note_input(&mut self, header: &BrainHeader) {
        if self.newest_used != header.newest_sensor_frame {
            let is_same_sample = self.counts_from.is_some_and(|first| self.has_used(first));
            if is_same_sample && header.burst.wrapping_sub(self.newest_used_since) > BURSTS_OF_A_FRAME {
                self.was_interrupted = true;
            }
            self.newest_used = header.newest_sensor_frame;
            // If brain frames got lost, one of those bursts may have been the first to use it
            self.newest_used_since = self.newest_burst.wrapping_add(1);
        }
        self.newest_burst = header.burst;
    }

    /// From here on, only bursts that used sensor frame `sequence` or a newer one count.
    pub(crate) fn begin_sample(&mut self, sequence: u32) {
        self.counts_from = Some(sequence);
        self.output = None;
        self.was_interrupted = false;
        self.was_answered = false;
    }

    /// Whether the sample had a burst without input since this was last asked. The newest sensor
    /// frame came after it.
    pub(crate) fn take_interruption(&mut self) -> bool {
        core::mem::take(&mut self.was_interrupted)
    }

    /// Whether a burst has used sensor frame `sequence` or a newer one.
    pub(crate) fn has_used(&self, sequence: u32) -> bool {
        self.newest_used.is_some_and(|used| !is_newer(sequence, used))
    }

    /// Sensor frame `sequence` is sent once more. FEAGI refuses the copy if the first one arrived,
    /// which is no error then.
    pub(crate) fn expect_copy(&mut self, sequence: u32) {
        self.newest_copied = Some(sequence);
    }

    /// `bursts_seen` when FEAGI said that it had sensor frame `sequence`, as a copy of it came. It
    /// may have thrown it away since.
    pub(crate) fn arrived_at(&self, sequence: u32) -> Option<u64> {
        self.arrived.filter(|(arrived, _)| *arrived == sequence).map(|(_, at)| at)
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
        let output = self.output.take();
        self.was_answered |= output.is_some();
        output
    }
}

#[cfg(test)]
mod tests {
    use feagi_io_units::{MotorUnit, Unit, Voxel};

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
    fn a_sample_is_interrupted_when_its_next_frame_comes_too_late() {
        let mut watch = MotorWatch::default();
        watch.note(&header(1, Some(4)), firing(1)).unwrap();
        watch.begin_sample(5);
        // The frame of the sample before was used long ago, which is no interruption
        for burst in 2..9 {
            watch.note(&header(burst, Some(4)), firing(1)).unwrap();
        }
        watch.note(&header(9, Some(5)), firing(1)).unwrap();
        watch.note(&header(10, Some(6)), firing(2)).unwrap();
        assert!(!watch.take_interruption());
        // One burst late is too late, as the area may not hold its last frame
        watch.note(&header(11, Some(6)), firing(2)).unwrap();
        watch.note(&header(12, Some(7)), VoxelFrame::new()).unwrap();
        assert!(watch.take_interruption());
        assert!(!watch.take_interruption());
    }

    #[test]
    fn a_burst_nobody_heard_of_does_not_hide_an_interruption() {
        let mut watch = MotorWatch::default();
        watch.begin_sample(5);
        watch.note(&header(1, None), VoxelFrame::new()).unwrap();
        // Burst 2 may have used it first
        watch.note(&header(3, Some(5)), firing(1)).unwrap();
        watch.note(&header(4, Some(6)), firing(1)).unwrap();
        assert!(watch.take_interruption());
    }

    #[test]
    fn silence_after_the_input_ended_does_not_replace_the_answer() {
        let mut watch = MotorWatch::default();
        watch.begin_sample(5);
        watch.note(&header(1, Some(5)), VoxelFrame::new()).unwrap();
        watch.note(&header(2, Some(5)), firing(1)).unwrap();
        watch.note(&header(3, Some(5)), firing(1)).unwrap();
        watch.note(&header(4, Some(5)), VoxelFrame::new()).unwrap();
        assert_eq!(watch.take_output(), Some(firing(1)));

        // Once the answer was taken, silence ends the firing that goes on after it
        watch.note(&header(5, Some(5)), firing(1)).unwrap();
        watch.note(&header(6, Some(5)), VoxelFrame::new()).unwrap();
        assert_eq!(watch.take_output(), Some(VoxelFrame::new()));

        // But it does while there is input: the brain went silent by itself
        watch.begin_sample(6);
        watch.note(&header(7, Some(6)), firing(1)).unwrap();
        watch.note(&header(8, Some(6)), VoxelFrame::new()).unwrap();
        assert_eq!(watch.take_output(), Some(VoxelFrame::new()));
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
    fn a_refused_copy_says_that_the_frame_arrived() {
        let refusing = |sequence, error| {
            let mut refused = header(1, None);
            refused.refused = Some((sequence, error));
            refused
        };
        let mut watch = MotorWatch::default();
        watch.expect_copy(7);
        assert_eq!(watch.arrived_at(7), None);
        for _copy in 0..2 {
            watch.note(&refusing(7, FrameError::OldSequence), VoxelFrame::new()).unwrap();
            assert_eq!(watch.arrived_at(7), Some(0));
        }
        assert!(!watch.has_used(7));
        assert_eq!(watch.bursts_seen(), 2);
        // A copy may come long after the frame was used
        watch.expect_copy(9);
        watch.note(&refusing(7, FrameError::OldSequence), VoxelFrame::new()).unwrap();
        assert_eq!(watch.arrived_at(9), None);

        assert!(watch.note(&refusing(9, FrameError::BadStrength), VoxelFrame::new()).is_err());
        assert!(watch.note(&refusing(10, FrameError::OldSequence), VoxelFrame::new()).is_err());
    }

    #[test]
    fn a_refused_frame_and_a_brain_that_leaves_are_errors() {
        let mut refused = header(1, None);
        refused.refused = Some((7, FrameError::TooShort));
        let error = MotorWatch::default().note(&refused, VoxelFrame::new()).unwrap_err();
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
