//! The layout of a genome's sensor and motor IDs, one made-up genome for each step of the rule.
#![cfg(feature = "legacy-genomes")]

use crate::migrator_legacy_v7::io_ids::{IdLayout, LegacyIdError, unit_area_from_id};
use crate::migrator_legacy_v7::io_layout::{FoundLayout, LayoutError, Undecided, find_layout};

/// An ID from its direction and letters, the two flag bytes and the two bytes after them
fn id(kind: &[u8; 4], flags: u16, byte_six: u8, byte_seven: u8) -> [u8; 8] {
    let [low, high] = flags.to_le_bytes();
    [kind[0], kind[1], kind[2], kind[3], low, high, byte_six, byte_seven]
}

fn found(ids: &[[u8; 8]]) -> FoundLayout {
    find_layout(ids).expect("sensor and motor IDs")
}

#[test]
fn step_1_group_0_and_area_0_read_the_same() {
    let ids = [id(b"iinf", 1, 0, 0), id(b"irim", 7, 0, 0), id(b"omot", 5, 0, 0)];
    assert_eq!(found(&ids), FoundLayout::NothingToDecide);
    assert_eq!(found(&ids).layout(), IdLayout::Today);
    assert_eq!(found(&[]), FoundLayout::NothingToDecide);
}

#[test]
fn step_2_an_area_that_cannot_be_rules_a_layout_out() {
    // An area number in the flags, which the earlier layout does not have
    let today = found(&[id(b"irim", 7 | (1 << 4), 0, 0)]);
    assert_eq!(today, FoundLayout::OtherLayoutRuledOut(IdLayout::Today));
    assert_eq!(today.layout(), IdLayout::Today);
    // Read today this is the gaze centre with the coding of its size, which it never had
    let earlier = found(&[id(b"ogaz", 1, 1, 0)]);
    assert_eq!(earlier, FoundLayout::OtherLayoutRuledOut(IdLayout::Earlier));
    assert_eq!(earlier.layout(), IdLayout::Earlier);
    // Read earlier this is infrared area 1, and infrared has one area
    assert_eq!(found(&[id(b"iinf", 1, 1, 0)]), FoundLayout::OtherLayoutRuledOut(IdLayout::Today));
}

#[test]
fn step_2_the_codings_of_the_areas() {
    let earlier = FoundLayout::OtherLayoutRuledOut(IdLayout::Earlier);
    // Each is area 1 or 2 in the earlier layout. Today it would be area 0, which never had this
    // coding: the size of a gaze (percentage), expression of a MIDI port (percentage)
    assert_eq!(found(&[id(b"ogaz", 1, 1, 0)]), earlier);
    assert_eq!(found(&[id(b"imid", 1, 1, 0)]), earlier);
    assert_eq!(found(&[id(b"omid", 1, 1, 0)]), earlier);
    // The first area of a servo could have both signs, so both layouts stay
    assert_eq!(
        found(&[id(b"opse", 5 | (1 << 8), 1, 0)]),
        FoundLayout::Undecided(Undecided::SameAreasMissing(2))
    );
    // A grid is no coding of a servo in either layout
    assert_eq!(found(&[id(b"opse", 10, 1, 0)]), FoundLayout::Undecided(Undecided::NeitherLayoutFits));
    // Speed (area 1) is incremental and position (area 2) absolute. Read today, both are area 0
    let speed_without_frames = [id(b"opse", 5, 1, 0)];
    assert_eq!(find_layout(&speed_without_frames), Ok(FoundLayout::OtherLayoutRuledOut(IdLayout::Today)));
    let signed_position = [id(b"opse", 5, 2, 0)];
    assert_eq!(find_layout(&signed_position), Ok(FoundLayout::OtherLayoutRuledOut(IdLayout::Today)));
}

#[test]
fn step_3_a_high_group_without_the_units_means_the_earlier_layout() {
    // Group 1 in byte 7: today's layout reads 256, with one unit of the kind
    let one = [id(b"iinf", 1, 0, 1)];
    assert_eq!(found(&one), FoundLayout::HighGroup);
    assert_eq!(found(&one).layout(), IdLayout::Earlier);
    // With 256 units or more, such a group is a real one
    let many: Vec<[u8; 8]> = (0..=256u16)
        .map(|group| {
            let [six, seven] = group.to_le_bytes();
            id(b"iinf", 1, six, seven)
        })
        .collect();
    assert_eq!(found(&many), FoundLayout::OtherLayoutRuledOut(IdLayout::Today));
}

#[test]
fn step_4_the_layout_with_fewer_missing_areas() {
    // The three areas of one Raw IMU in the earlier layout. Today they would be three units
    let ids = [id(b"irim", 7, 0, 0), id(b"irim", 7, 1, 0), id(b"irim", 7, 2, 0)];
    assert_eq!(
        found(&ids),
        FoundLayout::FewerAreasMissing {
            layout: IdLayout::Earlier,
            missing: 0,
            other_missing: 6
        }
    );
    assert_eq!(found(&ids).layout(), IdLayout::Earlier);
}

#[test]
fn step_5_undecided_reads_as_today() {
    // One Raw IMU area, alone in either layout
    let same = found(&[id(b"irim", 7, 1, 0)]);
    assert_eq!(same, FoundLayout::Undecided(Undecided::SameAreasMissing(2)));
    assert_eq!(same.layout(), IdLayout::Today);
    // An area number in the flags that infrared does not have
    let neither = found(&[id(b"iinf", 1 | (1 << 4), 0, 0)]);
    assert_eq!(neither, FoundLayout::Undecided(Undecided::NeitherLayoutFits));
    assert_eq!(neither.layout(), IdLayout::Today);
    // A high group, and an area number only today's layout has
    let contradicting = found(&[id(b"irim", 7 | (1 << 4), 0, 0), id(b"iinf", 1, 0, 1)]);
    assert_eq!(contradicting, FoundLayout::Undecided(Undecided::SignsContradict));
    assert_eq!(contradicting.layout(), IdLayout::Today);
}

#[test]
fn what_is_not_an_id_is_an_error() {
    let good = id(b"iinf", 1, 0, 0);
    let short: &[u8] = &good[..7];
    let long: &[u8] = &[b'i', b'i', b'n', b'f', 1, 0, 0, 0, 0];
    assert_eq!(find_layout(&[&good[..], short]), Err(LayoutError::NotEightBytes { length: 7 }));
    assert_eq!(find_layout(&[long]), Err(LayoutError::NotEightBytes { length: 9 }));
    assert_eq!(find_layout(&[&[][..]]), Err(LayoutError::NotEightBytes { length: 0 }));
    assert_eq!(find_layout(&[id(b"cinf", 1, 0, 0)]), Err(LayoutError::WrongDirection(b'c')));
    assert!(!LayoutError::WrongDirection(b'c').to_string().is_empty());
}

#[test]
fn an_unknown_unit_does_not_stop_the_others_and_is_refused_when_read() {
    let unknown = id(b"izzz", 1, 0, 1);
    let ids = [unknown, id(b"iinf", 1, 0, 1)];
    assert_eq!(found(&ids), FoundLayout::HighGroup);
    assert_eq!(
        unit_area_from_id(unknown, found(&ids).layout(), None, None).err(),
        Some(LegacyIdError::UnknownUnit(*b"zzz"))
    );
}
