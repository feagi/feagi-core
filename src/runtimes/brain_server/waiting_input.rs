//! What waits to be passed on to the burst loop: the newest values of sensors, and stimuli. Plain data: no threads, no
//! network, no clock
//!
//! The burst loop keeps one set of signals per area until a burst uses it, and a newer one replaces it. That is right for a
//! sensor. A stimulus must be given once, whatever comes after it. So only one input with a stimulus for an area is on its way
//! at a time, and what comes meanwhile is added up here. Neurons that are forced to fire replace nothing and add to nothing,
//! so they are only passed on

use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInput, BurstInputArea, NeuronSignal};
use feagi_pns::registry::is_newer;

type AreaIndex<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

struct SensorValues<FIQ: FeagiIndexQuantization> {
    area: AreaIndex<FIQ>,
    is_held_for_a_burst: bool,
    is_new: bool,
    signals: Vec<NeuronSignal<FIQ>>,
    /// The input with the last values, until a burst used it
    sent_in: Option<u32>,
}

struct Stimulus<FIQ: FeagiIndexQuantization> {
    area: AreaIndex<FIQ>,
    /// In the order of the neurons, each once. Empty if nothing waits
    signals: Vec<NeuronSignal<FIQ>>,
    /// The input with the last stimulus, until a burst used it
    sent_in: Option<u32>,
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
    pub fn set_sensor(&mut self, area: AreaIndex<FIQ>, is_held_for_a_burst: bool, signals: impl Iterator<Item = NeuronSignal<FIQ>>) {
        let index = self.sensors.iter().position(|sensor| sensor.area == area).unwrap_or_else(|| {
            self.sensors.push(SensorValues {
                area,
                is_held_for_a_burst,
                is_new: false,
                signals: Vec::new(),
                sent_in: None,
            });
            self.sensors.len() - 1
        });
        let sensor = &mut self.sensors[index];
        sensor.is_held_for_a_burst = is_held_for_a_burst;
        sensor.is_new = true;
        sensor.signals.clear();
        sensor.signals.extend(signals);
    }

    /// Adds to what already waits for the area
    pub fn stimulate(&mut self, area: AreaIndex<FIQ>, signals: impl Iterator<Item = NeuronSignal<FIQ>>) {
        let index = self.stimuli.iter().position(|stimulus| stimulus.area == area).unwrap_or_else(|| {
            self.stimuli.push(Stimulus {
                area,
                signals: Vec::new(),
                sent_in: None,
            });
            self.stimuli.len() - 1
        });
        let waiting = &mut self.stimuli[index].signals;
        waiting.extend(signals);
        // Each neuron once, so that no more can wait than the area has neurons
        waiting.sort_unstable_by_key(|signal| signal.neuron.quant_to_usize());
        waiting.dedup_by(|added, kept| {
            let is_same = added.neuron == kept.neuron;
            if is_same {
                kept.potential = (kept.potential + added.potential).clamp(f32::MIN, f32::MAX);
            }
            is_same
        });
        if waiting.is_empty() && self.stimuli[index].sent_in.is_none() {
            self.stimuli.swap_remove(index);
        }
    }

    /// Makes neurons fire in the next burst, whatever their model says. If the burst loop is paused, in the first one after it
    pub fn force(&mut self, area: AreaIndex<FIQ>, signals: &[NeuronSignal<FIQ>]) {
        self.forced_areas.push(BurstInputArea {
            area,
            number_signals: signals.len() as u64,
            is_held_for_a_burst: false,
            is_forced: true,
        });
        self.forced_signals.extend_from_slice(signals);
    }

    /// If something can be passed on that no frame of an agent came with now
    pub fn can_stimulate(&self) -> bool {
        let is_free = |stimulus: &Stimulus<FIQ>| {
            let mut sensors = self.sensors.iter();
            stimulus.sent_in.is_none() && !sensors.any(|sensor| sensor.area == stimulus.area && sensor.sent_in.is_some())
        };
        !self.forced_areas.is_empty() || self.stimuli.iter().any(is_free)
    }

    /// If a stimulus waits or is on its way. The burst loop has to say what it used as long as that is so
    pub fn has_stimuli(&self) -> bool {
        !self.stimuli.is_empty()
    }

    /// If the values of this sensor wait for a stimulus of the same area
    pub fn is_sensor_waiting(&self, area: &AreaIndex<FIQ>) -> bool {
        self.sensors.iter().any(|sensor| sensor.is_new && sensor.area == *area)
    }

    /// Moves all that can be passed on into this input
    pub fn write_into(&mut self, input: &mut BurstInput<FIQ>) {
        let number = input.number;
        for stimulus in self.stimuli.iter_mut().filter(|stimulus| stimulus.sent_in.is_none()) {
            let sensor = self.sensors.iter_mut().find(|sensor| sensor.area == stimulus.area);
            // It would replace the values of the sensor that no burst used yet
            if sensor.as_ref().is_some_and(|sensor| sensor.sent_in.is_some()) {
                continue;
            }
            let before = input.signals.len();
            input.signals.append(&mut stimulus.signals);
            stimulus.sent_in = Some(number);
            if let Some(sensor) = sensor.filter(|sensor| sensor.is_new) {
                input.signals.extend_from_slice(&sensor.signals);
                sensor.is_new = false;
                sensor.sent_in = Some(number);
            }
            input.areas.push(BurstInputArea {
                area: stimulus.area,
                number_signals: (input.signals.len() - before) as u64,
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
            input.areas.push(BurstInputArea {
                area: sensor.area,
                number_signals: sensor.signals.len() as u64,
                is_held_for_a_burst: sensor.is_held_for_a_burst,
                is_forced: false,
            });
            input.signals.extend_from_slice(&sensor.signals);
        }
        input.areas.append(&mut self.forced_areas);
        input.signals.append(&mut self.forced_signals);
    }

    /// A burst used this input and all before it
    pub fn mark_used(&mut self, newest_input: u32) {
        let is_used = |sent_in: &mut u32| !is_newer(*sent_in, newest_input);
        for sensor in &mut self.sensors {
            sensor.sent_in.take_if(is_used);
        }
        self.stimuli.retain_mut(|stimulus| {
            stimulus.sent_in.take_if(is_used);
            stimulus.sent_in.is_some() || !stimulus.signals.is_empty()
        });
    }

    /// The burst loop is paused, and throws all input away
    pub fn forget_stimuli(&mut self) {
        self.stimuli.clear();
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
    use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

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
        waiting.write_into(&mut input);
        let mut signals = input.signals.iter().map(|signal| (signal.neuron.quant_to_usize(), signal.potential));
        input
            .areas
            .iter()
            .map(|sent| {
                let of_area = signals.by_ref().take(usize::try_from(sent.number_signals).expect("a length of a list of this host")).collect();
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
        let set = |waiting: &mut WaitingInput<Fiq>, of_area, potential| waiting.set_sensor(area(of_area), true, [signal(0, potential)].into_iter());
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
        waiting.write_into(&mut input);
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
