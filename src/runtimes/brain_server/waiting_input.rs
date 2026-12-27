//! Input waiting for the burst loop, plain data. Newer sensor values replace; a stimulus or a change is delivered exactly once, so later ones add up here.

use core::num::NonZeroU32;
use crate::feagi_agent_loop::frames::is_newer;
use crate::feagi_agent_loop::frames::is_too_old;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInput, BurstInputArea, NeuronSignal};

/// The frame of an agent that values came in: its session and sequence number
pub(super) type Frame = (NonZeroU32, u32);

/// Data frames of changes that wait for one area. The oldest is dropped for one more
const MAX_WAITING_CHANGES: usize = 8;

type AreaIndex<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

struct SensorValues<FIQ: FeagiIndexQuantization> {
    area: AreaIndex<FIQ>,
    is_held_for_a_burst: bool,
    is_new: bool,
    signals: Vec<NeuronSignal<FIQ>>,
    frame: Frame,
    /// The brain's time the frame echoed
    echo_ms: u32,
    /// The input with the last values, until a burst used it
    sent_in: Option<u32>,
}

struct Stimulus<FIQ: FeagiIndexQuantization> {
    area: AreaIndex<FIQ>,
    /// Who gave what waits. Kept apart so that what is too old can be left out
    parts: Vec<StimulusPart<FIQ>>,
    /// The input with the last stimulus, until a burst used it
    sent_in: Option<u32>,
}

struct StimulusPart<FIQ: FeagiIndexQuantization> {
    /// The newest frame of an agent and the oldest time one of them echoed. None if given by hand, which has no age
    from: Option<(Frame, u32)>,
    /// The changes of one data frame of a sensor, which age on their own
    is_change: bool,
    /// In the order of the neurons, each once
    signals: Vec<NeuronSignal<FIQ>>,
}

/// What [`WaitingInput::write_into`] did with the values of agents
#[derive(Default)]
pub(super) struct Written {
    /// Left out, as they were too old
    pub(super) too_old: Vec<Frame>,
    /// Changes left out for their age. Newer frames that wait still count
    pub(super) too_old_changes: Vec<Frame>,
    /// The oldest time that what was written echoed
    pub(super) oldest_echo_ms: Option<u32>,
}

impl Written {
    fn note(&mut self, echo_ms: u32) {
        if self.oldest_echo_ms.is_none_or(|oldest| is_newer(oldest, echo_ms)) {
            self.oldest_echo_ms = Some(echo_ms);
        }
    }
}

/// Adds signals to those that wait. Each neuron once, so that no more can wait than the area has neurons
fn add_signals<FIQ: FeagiIndexQuantization>(waiting: &mut Vec<NeuronSignal<FIQ>>, added: impl Iterator<Item = NeuronSignal<FIQ>>) {
    waiting.extend(added);
    waiting.sort_unstable_by_key(|signal| signal.neuron.quant_to_usize());
    waiting.dedup_by(|added, kept| {
        let is_same = added.neuron == kept.neuron;
        if is_same {
            kept.potential = (kept.potential + added.potential).clamp(f32::MIN, f32::MAX);
        }
        is_same
    });
}

pub(super) struct WaitingInput<FIQ: FeagiIndexQuantization> {
    sensors: Vec<SensorValues<FIQ>>,
    /// Only areas something waits for or is on its way to
    stimuli: Vec<Stimulus<FIQ>>,
    /// Neurons that must fire, and their areas in the same order
    forced_areas: Vec<BurstInputArea<FIQ>>,
    forced_signals: Vec<NeuronSignal<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> Default for WaitingInput<FIQ> {
    fn default() -> Self {
        Self {
            sensors: Vec::new(),
            stimuli: Vec::new(),
            forced_areas: Vec::new(),
            forced_signals: Vec::new(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> WaitingInput<FIQ> {
    /// Takes the place of the values the sensor had
    pub fn set_sensor(
        &mut self,
        area: AreaIndex<FIQ>,
        is_held_for_a_burst: bool,
        frame: Frame,
        echo_ms: u32,
        signals: impl Iterator<Item = NeuronSignal<FIQ>>,
    ) {
        let index = self.sensors.iter().position(|sensor| sensor.area == area).unwrap_or_else(|| {
            self.sensors.push(SensorValues {
                area,
                is_held_for_a_burst,
                is_new: false,
                signals: Vec::new(),
                frame,
                echo_ms,
                sent_in: None,
            });
            self.sensors.len() - 1
        });
        let sensor = &mut self.sensors[index];
        sensor.is_held_for_a_burst = is_held_for_a_burst;
        sensor.is_new = true;
        sensor.frame = frame;
        sensor.echo_ms = echo_ms;
        sensor.signals.clear();
        sensor.signals.extend(signals);
    }

    /// Adds to what already waits for the area, by hand
    pub fn stimulate(&mut self, area: AreaIndex<FIQ>, signals: impl Iterator<Item = NeuronSignal<FIQ>>) {
        self.add_stimulus(area, None, false, signals);
    }

    /// Like [`Self::stimulate`], from a frame of an agent
    pub fn stimulate_from(&mut self, area: AreaIndex<FIQ>, frame: Frame, echo_ms: u32, signals: impl Iterator<Item = NeuronSignal<FIQ>>) {
        self.add_stimulus(area, Some((frame, echo_ms)), false, signals);
    }

    /// The changes one data frame has of a sensor of changes
    pub fn add_change(&mut self, area: AreaIndex<FIQ>, frame: Frame, echo_ms: u32, signals: impl Iterator<Item = NeuronSignal<FIQ>>) {
        self.add_stimulus(area, Some((frame, echo_ms)), true, signals);
    }

    fn add_stimulus(&mut self, area: AreaIndex<FIQ>, from: Option<(Frame, u32)>, is_change: bool, signals: impl Iterator<Item = NeuronSignal<FIQ>>) {
        let mut signals = signals.peekable();
        if signals.peek().is_none() {
            return;
        }
        let index = self.stimuli.iter().position(|stimulus| stimulus.area == area).unwrap_or_else(|| {
            self.stimuli.push(Stimulus {
                area,
                parts: Vec::new(),
                sent_in: None,
            });
            self.stimuli.len() - 1
        });
        let parts = &mut self.stimuli[index].parts;
        let session = |from: &Option<(Frame, u32)>| from.map(|((session, _), _)| session);
        let is_same = |part: &StimulusPart<FIQ>| !is_change && !part.is_change && session(&part.from) == session(&from);
        let part = parts.iter().position(is_same).unwrap_or_else(|| {
            if is_change && parts.iter().filter(|part| part.is_change).count() >= MAX_WAITING_CHANGES {
                let oldest = parts.iter().position(|part| part.is_change).expect("some were just counted");
                parts.remove(oldest);
            }
            parts.push(StimulusPart { from, is_change, signals: Vec::new() });
            parts.len() - 1
        });
        // The newest frame, and the age of the oldest
        if let (Some((frame, _)), Some((newest, _))) = (from, parts[part].from.as_mut()) {
            *newest = frame;
        }
        add_signals::<FIQ>(&mut parts[part].signals, signals);
    }

    /// Drops what waits from an agent that another one replaced
    pub fn forget_session(&mut self, session: NonZeroU32) {
        for sensor in &mut self.sensors {
            sensor.is_new &= sensor.frame.0 != session;
        }
        for stimulus in &mut self.stimuli {
            stimulus.parts.retain(|part| part.from.is_none_or(|(frame, _)| frame.0 != session));
        }
        self.stimuli.retain(|stimulus| stimulus.sent_in.is_some() || !stimulus.parts.is_empty());
    }

    /// Makes neurons fire in the next burst, whatever their model says. If the burst loop is paused, in the first one after it
    pub fn force(&mut self, area: AreaIndex<FIQ>, signals: &[NeuronSignal<FIQ>]) {
        self.forced_areas.push(BurstInputArea {
            area,
            number_signals: u32::try_from(signals.len()).expect("the signals of one burst are counted in 32 bits"),
            is_held_for_a_burst: false,
            is_forced: true,
        });
        self.forced_signals.extend_from_slice(signals);
    }

    /// If something can be passed on that no frame of an agent came with now
    pub fn can_stimulate(&self) -> bool {
        let is_free = |stimulus: &Stimulus<FIQ>| {
            let mut sensors = self.sensors.iter();
            stimulus.sent_in.is_none()
                && !stimulus.parts.is_empty()
                && !sensors.any(|sensor| sensor.area == stimulus.area && sensor.sent_in.is_some())
        };
        !self.forced_areas.is_empty() || self.stimuli.iter().any(is_free)
    }

    /// If a stimulus waits or is on its way. The burst loop has to say what it used as long as that is so
    pub fn has_stimuli(&self) -> bool {
        !self.stimuli.is_empty()
    }

    /// If the values of this sensor wait for a stimulus of the same area
    pub fn is_sensor_waiting(&self, area: &AreaIndex<FIQ>) -> bool {
        let has_change = |stimulus: &Stimulus<FIQ>| stimulus.area == *area && stimulus.parts.iter().any(|part| part.is_change);
        self.sensors.iter().any(|sensor| sensor.is_new && sensor.area == *area) || self.stimuli.iter().any(has_change)
    }

    /// Moves all that can be passed on into this input. What is too old at `now_ms` is dropped instead
    pub fn write_into(&mut self, input: &mut BurstInput<FIQ>, now_ms: u32, period_us: u32) -> Written {
        let mut written = Written::default();
        for sensor in &mut self.sensors {
            if sensor.is_new && is_too_old(now_ms, sensor.echo_ms, period_us) {
                sensor.is_new = false;
                written.too_old.push(sensor.frame);
            }
        }
        for stimulus in &mut self.stimuli {
            stimulus.parts.retain(|part| {
                let old = part.from.filter(|(_, echo_ms)| is_too_old(now_ms, *echo_ms, period_us));
                let left_out = if part.is_change { &mut written.too_old_changes } else { &mut written.too_old };
                left_out.extend(old.map(|(frame, _)| frame));
                old.is_none()
            });
        }
        self.stimuli.retain(|stimulus| stimulus.sent_in.is_some() || !stimulus.parts.is_empty());

        let number = input.number;
        for stimulus in self.stimuli.iter_mut().filter(|stimulus| stimulus.sent_in.is_none()) {
            let sensor = self.sensors.iter_mut().find(|sensor| sensor.area == stimulus.area);
            // It would replace the values of the sensor that no burst used yet
            if sensor.as_ref().is_some_and(|sensor| sensor.sent_in.is_some()) {
                continue;
            }
            let before = input.signals.len();
            let mut signals = Vec::new();
            for part in stimulus.parts.drain(..) {
                if let Some((_, echo_ms)) = part.from {
                    written.note(echo_ms);
                }
                add_signals::<FIQ>(&mut signals, part.signals.into_iter());
            }
            input.signals.append(&mut signals);
            stimulus.sent_in = Some(number);
            if let Some(sensor) = sensor.filter(|sensor| sensor.is_new) {
                input.signals.extend_from_slice(&sensor.signals);
                sensor.is_new = false;
                sensor.sent_in = Some(number);
                written.note(sensor.echo_ms);
            }
            input.areas.push(BurstInputArea {
                area: stimulus.area,
                number_signals: u32::try_from(input.signals.len() - before).expect("the signals of one burst are counted in 32 bits"),
                // The stimulus would be given twice
                is_held_for_a_burst: false,
                is_forced: false,
            });
        }
        for sensor in self.sensors.iter_mut().filter(|sensor| sensor.is_new) {
            if self.stimuli.iter().any(|stimulus| stimulus.area == sensor.area) {
                continue;
            }
            sensor.is_new = false;
            sensor.sent_in = Some(number);
            written.note(sensor.echo_ms);
            input.areas.push(BurstInputArea {
                area: sensor.area,
                number_signals: u32::try_from(sensor.signals.len()).expect("the signals of one burst are counted in 32 bits"),
                is_held_for_a_burst: sensor.is_held_for_a_burst,
                is_forced: false,
            });
            input.signals.extend_from_slice(&sensor.signals);
        }
        input.areas.append(&mut self.forced_areas);
        input.signals.append(&mut self.forced_signals);
        written
    }

    /// A burst used this input and all before it
    pub fn mark_used(&mut self, newest_input: u32) {
        let is_used = |sent_in: &mut u32| !is_newer(*sent_in, newest_input);
        for sensor in &mut self.sensors {
            sensor.sent_in.take_if(is_used);
        }
        self.stimuli.retain_mut(|stimulus| {
            stimulus.sent_in.take_if(is_used);
            stimulus.sent_in.is_some() || !stimulus.parts.is_empty()
        });
    }

    /// The burst loop is paused, and throws all input away. Changes that weren't passed on yet wait like the values of
    /// sensors, as their data frame would otherwise count as used
    pub fn forget_stimuli(&mut self) {
        for stimulus in &mut self.stimuli {
            stimulus.parts.retain(|part| part.is_change);
            stimulus.sent_in = None;
        }
        self.stimuli.retain(|stimulus| !stimulus.parts.is_empty());
        for sensor in &mut self.sensors {
            sensor.sent_in = None;
        }
    }

    /// The areas are others now. A pause is no reason to call this, as neurons forced during it fire after it
    pub fn forget_forced(&mut self) {
        self.forced_areas.clear();
        self.forced_signals.clear();
    }

    pub fn keep_sensors(&mut self, is_kept: impl Fn(&AreaIndex<FIQ>) -> bool) {
        self.sensors.retain(|sensor| is_kept(&sensor.area));
        for stimulus in &mut self.stimuli {
            stimulus.parts.retain(|part| !part.is_change || is_kept(&stimulus.area));
        }
        self.stimuli.retain(|stimulus| stimulus.sent_in.is_some() || !stimulus.parts.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
    use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type Fiq = FeagiIndexQuantizationLegacy;

    fn area(number: usize) -> AreaIndex<Fiq> {
        EngineCorticalIndex::quant_from_usize_unchecked(number)
    }

    fn signal(neuron: usize, potential: f32) -> NeuronSignal<Fiq> {
        NeuronSignal {
            neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
            potential,
        }
    }

    /// Area, neurons with their charge, and if it is held for a burst
    type Sent = (usize, Vec<(usize, f32)>, bool);

    fn send(waiting: &mut WaitingInput<Fiq>, number: u32) -> Vec<Sent> {
        let mut input = BurstInput::new_for_recycler();
        input.number = number;
        waiting.write_into(&mut input, 0, 0);
        let mut signals = input.signals.iter().map(|signal| (signal.neuron.quant_to_usize(), signal.potential));
        input
            .areas
            .iter()
            .map(|sent| {
                let of_area = signals
                    .by_ref()
                    .take(usize::try_from(sent.number_signals).expect("a length of a list of this host"))
                    .collect();
                (sent.area.quant_to_usize(), of_area, sent.is_held_for_a_burst)
            })
            .collect()
    }

    fn stimulate(waiting: &mut WaitingInput<Fiq>, of_area: usize, neuron: usize, potential: f32) {
        waiting.stimulate(area(of_area), [signal(neuron, potential)].into_iter());
    }

    #[test]
    fn stimuli_add_up_and_are_given_once() {
        let mut waiting = WaitingInput::default();
        stimulate(&mut waiting, 3, 1, 0.5);
        stimulate(&mut waiting, 3, 0, 0.25);
        stimulate(&mut waiting, 3, 1, 0.5);
        assert_eq!(send(&mut waiting, 1), [(3, vec![(0, 0.25), (1, 1.0)], false)]);
        assert!(waiting.has_stimuli());
        assert_eq!(send(&mut waiting, 2), []);

        // Nothing more for this area until the first was used, but for others
        stimulate(&mut waiting, 3, 0, 0.5);
        stimulate(&mut waiting, 4, 0, 1.0);
        assert_eq!(send(&mut waiting, 3), [(4, vec![(0, 1.0)], false)]);
        waiting.mark_used(2);
        assert_eq!(send(&mut waiting, 4), [(3, vec![(0, 0.5)], false)]);
        waiting.mark_used(4);
        assert!(!waiting.has_stimuli());
        assert_eq!(send(&mut waiting, 5), []);
    }

    #[test]
    fn no_charge_gets_lost_or_doubled_however_fast_it_comes() {
        let mut waiting = WaitingInput::default();
        let mut arrived = 0.0;
        for number in 1..=1000 {
            stimulate(&mut waiting, 0, 0, 0.5);
            for (_, signals, _) in send(&mut waiting, number) {
                arrived += signals.iter().map(|(_, potential)| potential).sum::<f32>();
            }
            if number % 7 == 0 {
                waiting.mark_used(number);
            }
        }
        waiting.mark_used(1000);
        arrived += send(&mut waiting, 1001).iter().map(|(_, signals, _)| signals[0].1).sum::<f32>();
        assert_eq!(arrived, 500.0);
    }

    #[test]
    fn a_stimulated_sensor_keeps_its_values_and_others_do_not_wait() {
        let mut waiting = WaitingInput::default();
        let set = |waiting: &mut WaitingInput<Fiq>, of_area, potential| {
            waiting.set_sensor(area(of_area), true, frame(1, 1), 0, [signal(0, potential)].into_iter())
        };
        set(&mut waiting, 0, 0.1);
        assert_eq!(send(&mut waiting, 1), [(0, vec![(0, 0.1)], true)]);

        // The stimulus would replace the value that no burst used yet
        stimulate(&mut waiting, 0, 5, 1.0);
        set(&mut waiting, 0, 0.2);
        set(&mut waiting, 1, 0.3);
        assert_eq!(send(&mut waiting, 2), [(1, vec![(0, 0.3)], true)]);
        assert!(waiting.is_sensor_waiting(&area(0)) && !waiting.is_sensor_waiting(&area(1)));

        waiting.mark_used(2);
        assert_eq!(send(&mut waiting, 3), [(0, vec![(5, 1.0), (0, 0.2)], false)]);
        // Now a value would replace the stimulus
        set(&mut waiting, 0, 0.4);
        assert_eq!(send(&mut waiting, 4), []);
        waiting.mark_used(4);
        assert_eq!(send(&mut waiting, 5), [(0, vec![(0, 0.4)], true)]);
    }

    #[test]
    fn a_pause_frees_the_areas_and_drops_what_waits() {
        let mut waiting = WaitingInput::default();
        stimulate(&mut waiting, 0, 0, 1.0);
        send(&mut waiting, 1);
        stimulate(&mut waiting, 0, 0, 1.0);
        waiting.forget_stimuli();
        assert!(!waiting.has_stimuli());
        assert_eq!(send(&mut waiting, 2), []);
        stimulate(&mut waiting, 0, 0, 0.5);
        assert_eq!(send(&mut waiting, 3), [(0, vec![(0, 0.5)], false)]);
    }

    #[test]
    fn forced_neurons_are_passed_on_once_and_outlast_a_pause() {
        let mut waiting = WaitingInput::default();
        stimulate(&mut waiting, 3, 0, 0.5);
        send(&mut waiting, 1);
        assert!(!waiting.can_stimulate());

        // The area waits for the first stimulus to be used, but not for this
        stimulate(&mut waiting, 3, 0, 0.5);
        assert!(!waiting.can_stimulate());
        waiting.force(area(3), &[signal(0, 100.0), signal(1, 100.0)]);
        waiting.forget_stimuli();
        assert!(waiting.can_stimulate());
        stimulate(&mut waiting, 4, 0, 0.25);
        let mut input = BurstInput::new_for_recycler();
        waiting.write_into(&mut input, 0, 0);
        let forced: Vec<_> = input
            .areas
            .iter()
            .map(|sent| (sent.area.quant_to_usize(), sent.number_signals, sent.is_forced))
            .collect();
        assert_eq!(forced, [(4, 1, false), (3, 2, true)]);
        assert_eq!(input.signals, [signal(0, 0.25), signal(0, 100.0), signal(1, 100.0)]);

        assert!(!waiting.can_stimulate());
        waiting.force(area(3), &[signal(0, 100.0)]);
        waiting.forget_forced();
        assert!(!waiting.can_stimulate());
    }

    fn frame(session: u32, sequence: u32) -> Frame {
        (NonZeroU32::new(session).expect("not 0"), sequence)
    }

    #[test]
    fn what_is_too_old_is_left_out_also_of_a_sum() {
        let mut waiting = WaitingInput::default();
        let now = 20_u32;
        // Echoed before the clock wrapped around
        let old = u32::MAX - 500;
        waiting.set_sensor(area(0), false, frame(1, 7), old, [signal(0, 1.0)].into_iter());
        waiting.stimulate_from(area(1), frame(2, 3), old, [signal(0, 1.0)].into_iter());
        waiting.stimulate_from(area(1), frame(3, 4), u32::MAX - 100, [signal(0, 0.5)].into_iter());
        stimulate(&mut waiting, 1, 0, 0.25);
        let mut input = BurstInput::new_for_recycler();
        let written = waiting.write_into(&mut input, now, 0);
        assert_eq!(written.too_old, [frame(1, 7), frame(2, 3)]);
        assert_eq!(written.oldest_echo_ms, Some(u32::MAX - 100));
        assert_eq!(input.signals, [signal(0, 0.75)]);
    }

    #[test]
    fn changes_that_wait_add_up_and_each_ages_on_its_own() {
        let mut waiting = WaitingInput::default();
        let change = |waiting: &mut WaitingInput<Fiq>, sequence, echo_ms, potential| {
            waiting.add_change(area(0), frame(1, sequence), echo_ms, [signal(0, potential)].into_iter());
        };
        let now = 10_000;
        change(&mut waiting, 1, 0, 8.0);
        change(&mut waiting, 2, now, 0.5);
        change(&mut waiting, 3, now, 0.25);
        assert!(waiting.is_sensor_waiting(&area(0)));
        let mut input = BurstInput::new_for_recycler();
        let written = waiting.write_into(&mut input, now, 0);
        assert_eq!(input.signals, [signal(0, 0.75)]);
        assert_eq!((written.too_old, written.too_old_changes), (vec![], vec![frame(1, 1)]));
        assert!(!waiting.is_sensor_waiting(&area(0)));

        // At most a few wait while one is on its way
        for sequence in 0..MAX_WAITING_CHANGES as u32 + 2 {
            change(&mut waiting, sequence + 4, 0, 1.0);
        }
        waiting.mark_used(input.number);
        let mut next = BurstInput::new_for_recycler();
        waiting.write_into(&mut next, 0, 0);
        assert_eq!(next.signals, [signal(0, MAX_WAITING_CHANGES as f32)]);

        change(&mut waiting, 20, 0, 1.0);
        waiting.keep_sensors(|_| false);
        assert!(!waiting.is_sensor_waiting(&area(0)));
    }

    #[test]
    fn a_pause_keeps_the_changes_that_were_not_passed_on() {
        let mut waiting = WaitingInput::default();
        stimulate(&mut waiting, 0, 0, 2.0);
        waiting.add_change(area(0), frame(1, 1), 0, [signal(0, 0.5)].into_iter());
        waiting.forget_stimuli();
        assert!(waiting.is_sensor_waiting(&area(0)));
        assert_eq!(send(&mut waiting, 1), [(0, vec![(0, 0.5)], false)]);
    }

    #[test]
    fn a_replaced_agent_takes_what_waits_with_it() {
        let mut waiting = WaitingInput::default();
        waiting.set_sensor(area(0), false, frame(1, 1), 0, [signal(0, 1.0)].into_iter());
        waiting.stimulate_from(area(1), frame(1, 1), 0, [signal(0, 1.0)].into_iter());
        waiting.stimulate_from(area(2), frame(2, 1), 0, [signal(0, 1.0)].into_iter());
        waiting.forget_session(frame(1, 1).0);
        assert_eq!(send(&mut waiting, 1), [(2, vec![(0, 1.0)], false)]);
    }

    #[test]
    fn input_numbers_can_wrap_around() {
        let mut waiting = WaitingInput::default();
        stimulate(&mut waiting, 0, 0, 1.0);
        send(&mut waiting, u32::MAX);
        waiting.mark_used(u32::MAX - 1);
        assert!(waiting.has_stimuli());
        waiting.mark_used(1);
        assert!(!waiting.has_stimuli());
    }
}
