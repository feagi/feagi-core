//! Plays what single synapses went through in the previous burst engine on the new learning rule, and
//! compares the bits of every weight and trace after every burst

// The recording sits in a folder of the test's name, so cargo does not take it for a test
#[path = "plasticity_rule/recorded.rs"]
mod recorded;

use connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow, SynapseLearning};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{BurstLearning, SMV2VPlasticDataAxonBundleScratch};
use burst_cpu::synapse_cpu_parallel_dynamics::plasticity::{
    learn_synapse, start_burst, step_size, AssociativePairs, BurstSignal, FiredInWindow, PairRule, PlainPairs, Punished, Rewarded, TracesOnly,
};

pub const NEITHER: FiredInWindow = FiredInWindow::Neither;
pub const ONE: FiredInWindow = FiredInWindow::OnlyOne;
pub const BOTH: FiredInWindow = FiredInWindow::Both;

type SM = SMV2VPlasticFloat32Definition;

/// The constant and the two multipliers that give both steps of a recorded case: the constant is the greatest
/// common divisor of the steps, or 1 if both are 0
fn numbers_of_steps(step_up: u8, step_down: u8) -> (i64, i8, i8) {
    fn gcd(a: u8, b: u8) -> u8 {
        if b == 0 {
            a
        } else {
            gcd(b, a % b)
        }
    }
    let constant = gcd(step_up, step_down).max(1);
    let ltp_multiplier = i8::try_from(step_up / constant).expect("the multiplier fits");
    let ltd_multiplier = i8::try_from(step_down / constant).expect("the multiplier fits");
    assert_eq!(step_size(i64::from(constant), ltp_multiplier), step_up);
    assert_eq!(step_size(i64::from(constant), ltd_multiplier), step_down);
    (i64::from(constant), ltp_multiplier, ltd_multiplier)
}

pub struct Case {
    pub name: &'static str,
    pub window: u16,
    pub step_up: u8,
    pub step_down: u8,
    pub learning_rate: f32,
    pub trace_decay_bursts: u32,
    pub max_weight: Option<f32>,
    pub ignores_one_sided_firing: bool,
    pub is_associative: bool,
    pub start_weight: f32,
    /// The signal, which ends fired within the window, then the weight and the trace after the burst
    pub bursts: &'static [(u32, FiredInWindow, u32, u32)],
}

impl Case {
    fn settings(&self) -> PlasticityRuleSettings {
        let (constant, ltp_multiplier, ltd_multiplier) = numbers_of_steps(self.step_up, self.step_down);
        PlasticityRuleSettings {
            window: PlasticityWindow::new(self.window).unwrap(),
            constant,
            ltp_multiplier,
            ltd_multiplier,
            learning_rate: self.learning_rate,
            trace_decay_bursts: self.trace_decay_bursts,
            max_weight: self.max_weight,
            one_sided_firing: if self.ignores_one_sided_firing {
                OneSidedFiring::IsIgnored
            } else {
                OneSidedFiring::Weakens
            },
            is_associative: self.is_associative,
        }
    }

    /// The first burst after which the new rule holds other bits than the recording, if any
    fn first_difference(&self, settings: &PlasticityRuleSettings) -> Option<usize> {
        settings.check::<f32>().unwrap();
        let mut scratch = SMV2VPlasticDataAxonBundleScratch::<SM>::default();
        let mut synapse = SynapseLearning::new(self.start_weight);
        self.bursts.iter().position(|(signal, ends, weight, trace)| {
            start_burst(&mut scratch, settings, Some(f32::from_bits(*signal)));
            if settings.is_associative {
                learn::<AssociativePairs>(&scratch, &mut synapse, *ends);
            } else {
                learn::<PlainPairs>(&scratch, &mut synapse, *ends);
            }
            (synapse.weight.to_bits(), synapse.trace.to_bits()) != (*weight, *trace)
        })
    }
}

fn learn<P: PairRule>(
    scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
    synapse: &mut SynapseLearning<f32>,
    ends: FiredInWindow,
) {
    fn by<P: PairRule, S: BurstSignal>(
        scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
        synapse: &mut SynapseLearning<f32>,
        ends: FiredInWindow,
    ) {
        learn_synapse::<SM, P, S>(scratch, synapse, ends);
    }
    match scratch.learning {
        BurstLearning::Rests => {}
        BurstLearning::TracesOnly => by::<P, TracesOnly>(scratch, synapse, ends),
        BurstLearning::Reward => by::<P, Rewarded>(scratch, synapse, ends),
        BurstLearning::Punishment => by::<P, Punished>(scratch, synapse, ends),
    }
}

#[test]
fn synapses_learn_what_they_did_in_the_previous_engine() {
    let mut weight_changes = 0;
    for case in recorded::CASES {
        assert_eq!(case.first_difference(&case.settings()), None, "{}", case.name);
        weight_changes += case.bursts.windows(2).filter(|pair| pair[0].2 != pair[1].2).count();
    }
    assert!(
        recorded::CASES.len() >= 30 && weight_changes >= 300,
        "the recording holds too little: {weight_changes} weight changes"
    );
}

/// A rule that is only slightly off must not pass
#[test]
fn the_recording_finds_small_mistakes() {
    let found = |change: fn(&mut PlasticityRuleSettings)| {
        recorded::CASES
            .iter()
            .filter(|case| {
                let mut settings = case.settings();
                change(&mut settings);
                case.first_difference(&settings).is_some()
            })
            .count()
    };
    assert!(
        found(|settings| settings.learning_rate = settings.learning_rate.next_up()) > 0,
        "learning rate"
    );
    assert!(found(|settings| settings.trace_decay_bursts += 1) > 0, "trace decay");
    assert!(
        found(|settings| std::mem::swap(&mut settings.ltp_multiplier, &mut settings.ltd_multiplier)) > 0,
        "steps"
    );
    assert!(found(|settings| settings.max_weight = None) > 0, "limit");
    assert!(
        found(|settings| settings.one_sided_firing = OneSidedFiring::IsIgnored) > 0,
        "one-sided firing"
    );
    assert!(found(|settings| settings.is_associative = !settings.is_associative) > 0, "associative");
}
