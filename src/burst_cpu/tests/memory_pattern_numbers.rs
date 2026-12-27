//! The numbers of a few patterns. They are saved with a brain, so every burst engine has to give these
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;

/// The pattern a window as long as `bursts` holds after them. A burst is its sources: the key, and the tokens of the neurons that fired.
/// The token is the index of a neuron in its area, or its birth number in a memory area
fn number(bursts: &[&[(u64, &[u32])]]) -> Option<u64> {
    let mut ring = vec![0u64; bursts.len()];
    let mut position = PatternWindowPosition::default();
    let mut window = PatternWindow::new(&mut ring, &mut position);
    let mut last = None;
    for sources in bursts {
        let mut burst = BurstFingerprint::default();
        for (key, tokens) in *sources {
            let mut fires = FiringFingerprint::default();
            for &token in *tokens {
                fires.add(token.into());
            }
            burst.add_source(SourceKey::new(*key), fires);
        }
        last = window.push(burst);
    }
    last.map(|pattern| pattern.value())
}

#[test]
fn pattern_numbers_do_not_change() {
    let got = [
        // Ordinary neurons
        number(&[&[(1, &[0])]]),
        number(&[&[(1, &[0, 1, 2, 4_000_000])]]),
        number(&[&[(1, &[3])], &[(1, &[5, 8])], &[(1, &[13])]]),
        number(&[&[(1, &[3]), (u64::MAX, &[3, 9])]]),
        // A memory area as a source, told by birth numbers
        number(&[&[(2, &[0, 7, u32::MAX])]]),
        number(&[&[(1, &[3]), (2, &[41])], &[(2, &[42])]]),
        // Empty bursts
        number(&[&[], &[(1, &[3])]]),
        number(&[&[(1, &[3])], &[]]),
        number(&[&[(1, &[3])], &[], &[(1, &[4])], &[]]),
        number(&[&[], &[]]),
    ];
    let expected: [Option<u64>; 10] = [
        Some(1_503_484_933_290_097_231),
        Some(7_676_858_184_363_754_048),
        Some(4_822_811_761_104_724_311),
        Some(2_683_936_001_214_266_387),
        Some(936_893_332_730_133_729),
        Some(6_581_052_085_821_347_974),
        Some(2_676_507_908_887_085_032),
        Some(2_624_078_828_834_077_508),
        Some(6_856_535_590_894_907_174),
        None,
    ];
    assert_eq!(got, expected);
}
