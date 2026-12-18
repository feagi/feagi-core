//! Held-out split by speaker.
//!
//! Every token of a speaker stays in one split. Within each chosen group the speakers are
//! sorted by id, shuffled with [`crate::adapters::sample_draw::shuffled_order`], and the
//! first `round(count * fraction)` speakers of that permutation are held out. The group
//! changes the seed so two groups of the same size do not share a permutation:
//! `seed * 0x9E3779B97F4A7C15 + tag`, with tags 1, 2, and 3 for men, women, and children.

use crate::adapters::sample_draw::shuffled_order;
use crate::error::TrainerError;

use super::config::{GroupHeldOut, SpeakerGroup};

/// One speaker's assignment. Whole speakers move; tokens do not split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerAssignment {
    /// Group letter plus two-digit number.
    pub speaker_id: String,
    /// Group the speaker was drawn from.
    pub group: SpeakerGroup,
    /// True when every token of this speaker is held out.
    pub held_out: bool,
}

/// Assigns each speaker to train or held-out. `speakers` may arrive in any order.
pub fn assign_speakers(
    speakers: &[(String, SpeakerGroup)],
    fractions: &[GroupHeldOut],
    seed: u64,
) -> Result<Vec<SpeakerAssignment>, TrainerError> {
    let mut by_group: Vec<(SpeakerGroup, Vec<String>)> = Vec::new();
    for (speaker_id, group) in speakers {
        if speaker_id.is_empty() {
            return Err(TrainerError::Parse("speaker id is empty".to_string()));
        }
        match by_group.iter_mut().find(|(existing, _)| existing == group) {
            Some((_, ids)) => {
                if ids.iter().any(|id| id == speaker_id) {
                    return Err(TrainerError::Parse(format!(
                        "speaker {speaker_id} is listed more than once"
                    )));
                }
                ids.push(speaker_id.clone());
            }
            None => by_group.push((*group, vec![speaker_id.clone()])),
        }
    }
    let mut assigned = Vec::with_capacity(speakers.len());
    for (group, mut ids) in by_group {
        let fraction = fractions
            .iter()
            .find(|row| row.group == group)
            .map(|row| row.held_out_fraction)
            .ok_or_else(|| {
                TrainerError::Config(format!(
                    "speaker group {} has no held_out fraction",
                    group.as_str()
                ))
            })?;
        ids.sort();
        let hold = held_out_count(ids.len(), fraction).map_err(TrainerError::Config)?;
        let order = shuffled_order(ids.len(), group_seed(seed, group));
        for (place, index) in order.into_iter().enumerate() {
            assigned.push(SpeakerAssignment {
                speaker_id: ids[index].clone(),
                group,
                held_out: place < hold,
            });
        }
    }
    assigned.sort_by(|left, right| left.speaker_id.cmp(&right.speaker_id));
    Ok(assigned)
}

/// `round(count * fraction)`, half away from zero, in `0..=count`.
pub fn held_out_count(count: usize, fraction: f64) -> Result<usize, String> {
    if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
        return Err(format!(
            "held_out fraction must be finite and in [0, 1], got {fraction}"
        ));
    }
    let product = count as f64 * fraction;
    let rounded = product.round();
    if rounded < 0.0 || rounded > count as f64 {
        return Err(format!("held_out count {rounded} is outside 0..={count}"));
    }
    Ok(rounded as usize)
}

/// Per-group seed. Tags are 1 adult men, 2 adult women, 3 children.
pub fn group_seed(seed: u64, group: SpeakerGroup) -> u64 {
    let tag = match group {
        SpeakerGroup::AdultMen => 1u64,
        SpeakerGroup::AdultWomen => 2,
        SpeakerGroup::Children => 3,
    };
    seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speakers_are_not_split_across_arms_and_children_share_one_pool() {
        let speakers = vec![
            ("m02".to_string(), SpeakerGroup::AdultMen),
            ("m01".to_string(), SpeakerGroup::AdultMen),
            ("g02".to_string(), SpeakerGroup::Children),
            ("b01".to_string(), SpeakerGroup::Children),
            ("w03".to_string(), SpeakerGroup::AdultWomen),
            ("w01".to_string(), SpeakerGroup::AdultWomen),
        ];
        let fractions = vec![
            GroupHeldOut {
                group: SpeakerGroup::AdultMen,
                held_out_fraction: 0.5,
            },
            GroupHeldOut {
                group: SpeakerGroup::AdultWomen,
                held_out_fraction: 0.0,
            },
            GroupHeldOut {
                group: SpeakerGroup::Children,
                held_out_fraction: 0.5,
            },
        ];
        let first = assign_speakers(&speakers, &fractions, 7).expect("assign");
        let second = assign_speakers(&speakers, &fractions, 7).expect("assign");
        assert_eq!(first, second);
        let held = |group| {
            first
                .iter()
                .filter(|row| row.group == group && row.held_out)
                .count()
        };
        assert_eq!(held(SpeakerGroup::AdultMen), 1);
        assert_eq!(held(SpeakerGroup::AdultWomen), 0);
        assert_eq!(held(SpeakerGroup::Children), 1);
        let ids: Vec<&str> = first.iter().map(|row| row.speaker_id.as_str()).collect();
        assert!(ids.contains(&"b01") && ids.contains(&"g02"));
        assert!(!ids.contains(&"m05"));
    }
}
