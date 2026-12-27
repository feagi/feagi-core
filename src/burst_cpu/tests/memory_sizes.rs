//! Sizes of the stored types, and the basics of the fingerprints and the window
use super::support;

use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::replay::ReplayBlock;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
use core::mem::size_of;
use support::{burst_of, pattern_of, Fiq, MemoryNeuron};

fn fingerprint(tokens: &[u32]) -> FiringFingerprint {
    let mut fires = FiringFingerprint::default();
    for &token in tokens {
        fires.add(token.into());
    }
    fires
}

#[test]
fn stored_types_have_the_planned_sizes() {
    assert_eq!(size_of::<MemoryNeuron>(), 40);
    assert_eq!(
        size_of::<crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataNeuronInternal<crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit>>(
        ),
        56
    );
    assert_eq!(size_of::<ReplayBlock<Fiq>>(), 32);
}

#[test]
fn neuron_zero_is_seen_and_silence_is_visible() {
    let silence = FiringFingerprint::default();
    let zero = fingerprint(&[0]);
    let one = fingerprint(&[1]);
    assert!(silence.is_silent());
    assert!(!zero.is_silent());
    assert_ne!(zero, silence);
    assert_ne!(zero, one);
    // The same through a burst and a pattern
    assert_ne!(burst_of(&[0]), burst_of(&[]));
    assert_ne!(burst_of(&[0]), burst_of(&[1]));
    assert_ne!(pattern_of(&[0]), pattern_of(&[1]));
}

#[test]
fn fingerprints_do_not_depend_on_order_or_parts() {
    let forward = fingerprint(&[3, 9, 27, 81]);
    let backward = fingerprint(&[81, 27, 9, 3]);
    assert_eq!(forward, backward);
    assert_eq!(fingerprint(&[3, 9]).merge(fingerprint(&[27, 81])), forward);
    assert_eq!(fingerprint(&[27, 81]).merge(fingerprint(&[3, 9])), forward);

    let key_a = SourceKey::new(11);
    let key_b = SourceKey::new(22);
    let mut first = BurstFingerprint::default();
    first.add_source(key_a, fingerprint(&[1, 2]));
    first.add_source(key_b, fingerprint(&[3]));
    let mut second = BurstFingerprint::default();
    second.add_source(key_b, fingerprint(&[3]));
    second.add_source(key_a, fingerprint(&[1, 2]));
    assert_eq!(first, second);
    // The same neurons in the other source are another burst
    let mut swapped = BurstFingerprint::default();
    swapped.add_source(key_a, fingerprint(&[3]));
    swapped.add_source(key_b, fingerprint(&[1, 2]));
    assert_ne!(first, swapped);
    // A silent source adds nothing
    let mut with_silence = first;
    with_silence.add_source(SourceKey::new(33), FiringFingerprint::default());
    assert_eq!(with_silence, first);
    assert_eq!(SourceKey::new(11).value(), 11);
}

#[test]
fn window_gives_a_pattern_only_when_full_and_not_quiet() {
    let mut ring = [0u64; 3];
    let mut position = PatternWindowPosition::default();
    let mut window = PatternWindow::new(&mut ring, &mut position);
    assert!(window.push(burst_of(&[1])).is_none());
    assert!(window.push(burst_of(&[2])).is_none());
    let full = window.push(burst_of(&[3]));
    assert!(full.is_some());
    // Three silent bursts in a row leave no fires in the window
    assert!(window.push(burst_of(&[])).is_some());
    assert!(window.push(burst_of(&[])).is_some());
    assert!(window.push(burst_of(&[])).is_none());
}

#[test]
fn window_order_and_silence_count() {
    let make = |bursts: &[&[u32]]| {
        let mut ring = [0u64; 3];
        let mut position = PatternWindowPosition::default();
        let mut window = PatternWindow::new(&mut ring, &mut position);
        let mut last = None;
        for tokens in bursts {
            last = window.push(burst_of(tokens));
        }
        last.expect("a pattern")
    };
    let a: &[u32] = &[1, 2];
    let b: &[u32] = &[3, 4];
    let quiet: &[u32] = &[];
    assert_ne!(make(&[a, b, a]), make(&[b, a, b]));
    assert_ne!(make(&[a, b, quiet]), make(&[quiet, a, b]));
    assert_ne!(make(&[quiet, a, quiet]), make(&[quiet, quiet, a]));
    // The window forgets what is older than its length
    assert_eq!(make(&[b, a, b, a]), make(&[a, b, a]));
}

#[test]
fn window_of_length_zero_gives_nothing() {
    let mut ring: [u64; 0] = [];
    let mut position = PatternWindowPosition::default();
    assert!(PatternWindow::new(&mut ring, &mut position).push(burst_of(&[1])).is_none());
}
