mod common;

use common::fixture;
use feagi_io_units::legacy::{unit_area_from_id, IdLayout};
use feagi_io_units::{AllowedFrames, AreaCoding, Frames, Placement, PoseSchema};

/// Units of the old core that this crate does not hold yet: direction and code
const NOT_PORTED_YET: &[(&str, &str)] = &[("sensor", "aud"), ("sensor", "mid"), ("motor", "aud"), ("motor", "mid")];

/// The group that the fixture's IDs were made with
const FIXTURE_GROUP: u16 = 0x0102;

/// The two differences of the analog pin sensor that the user decided on 2026-12-20 (U3): it has
/// ten levels by default and a depth up to 1024, where the old core had 8 x 8 x 1 and a depth of 1.
/// Nothing else may differ. To take U3 out, remove this constant and the lines marked `U3`.
const ANALOG_PINS_DECIDED: [(&str, &str, &str); 2] = [
    ("sensor AnalogGPIO: area 0 default size", "[1, 1, 10]", "[8, 8, 1]"),
    ("sensor AnalogGPIO: area 0 largest size", "[1024, 1024, 1024]", "[1024, 1024, 1]"),
];

/// The schema the fixture names.
fn schema_named(name: &str) -> PoseSchema {
    match name {
        "HumanBody" => PoseSchema::HumanBody,
        "HumanHand" => PoseSchema::HumanHand,
        "HumanFace" => PoseSchema::HumanFace,
        "Quadruped" => PoseSchema::Quadruped,
        "Avian" => PoseSchema::Avian,
        "Arthropod" => PoseSchema::Arthropod,
        "Object6DoF" => PoseSchema::Object6DoF,
        "Custom" => PoseSchema::Custom,
        other => panic!("no schema is called {other}"),
    }
}

#[derive(Default)]
struct Tally {
    compared: usize,
    differences: Vec<String>,
    /// U3: the differences that were decided, as what, new and old
    decided: Vec<(String, String, String)>,
}

impl Tally {
    fn same<T: PartialEq + core::fmt::Debug>(&mut self, what: &str, new: T, old: T) {
        self.compared += 1;
        if new != old {
            if ANALOG_PINS_DECIDED.iter().any(|(name, ..)| *name == what) {
                self.decided.push((what.to_string(), format!("{new:?}"), format!("{old:?}")));
            } else {
                self.differences.push(format!("{what}: new {new:?}, old {old:?}"));
            }
        }
    }
}

#[test]
fn old_commit_is_named() {
    assert_eq!(fixture().old_commit, "1e7c21b9");
}

#[test]
fn every_old_unit_is_in_the_table_or_not_ported_yet() {
    let fixture = fixture();
    assert_eq!(fixture.units.len(), 35);
    let mut ported = 0;
    for old in &fixture.units {
        let listed = NOT_PORTED_YET.contains(&(old.direction.as_str(), old.code.as_str()));
        match (old.ported().is_some(), listed) {
            (true, false) => ported += 1,
            (false, true) => {}
            (true, true) => panic!("{} {} is in the table and in NOT_PORTED_YET", old.direction, old.code),
            (false, false) => panic!("{} {} is neither in the table nor in NOT_PORTED_YET", old.direction, old.code),
        }
    }
    assert_eq!(ported, feagi_io_units::SensorUnit::ALL.len() + feagi_io_units::MotorUnit::ALL.len());
}

#[test]
fn what_no_unit_has_is_the_same_for_all() {
    for old in &fixture().units {
        assert_ne!(old.accumulates, Some(true), "{} accumulates", old.name);
        assert!(matches!(old.fire_limit, None | Some(0)), "{} has a fire limit", old.name);
        assert!(old.potential_drives_output, "{} does not drive output by potential", old.name);
    }
}

#[test]
fn table_equals_the_old_core() {
    let mut tally = Tally::default();
    for old in fixture().units.iter().filter(|old| old.ported().is_some()) {
        let Some(unit) = old.ported() else { continue };
        let new = unit.definition();
        let what = |part: &str| format!("{} {}: {part}", old.direction, old.old_variant);
        tally.same(&what("name"), new.name, old.name.as_str());
        let old_frames = match old.allowed_frames.as_deref() {
            Some([only]) if only == "Absolute" => AllowedFrames::AbsoluteOnly,
            _ => AllowedFrames::Any,
        };
        tally.same(&what("frames"), new.frames, old_frames);
        // the old threshold is a 32-bit number the fixture wrote as decimal text, so it is read back as one
        tally.same(&what("threshold"), new.firing_threshold, old.firing_threshold.unwrap_or(1.0) as f32);
        tally.same(&what("holds last frame"), new.holds_last_frame, old.holds_last_frame.unwrap_or(false));
        tally.same(&what("number of areas"), new.areas.len(), old.areas.len());
        for (index, (new_area, old_area)) in new.areas.iter().zip(&old.areas).enumerate() {
            let area = |part: &str| what(&format!("area {index} {part}"));
            tally.same(&area("position"), new_area.position, old_area.position);
            tally.same(&area("default size"), new_area.size_default, old_area.size_default);
            tally.same(&area("smallest size"), new_area.size_smallest, old_area.size_smallest);
            tally.same(&area("largest size"), new_area.size_largest, old_area.size_largest);
        }
        for ids in &old.ids {
            let frames = if ids.frames == "Absolute" {
                Frames::Absolute
            } else {
                Frames::Incremental
            };
            let placement = if ids.placement == "Linear" {
                Placement::Linear
            } else {
                Placement::Fractional
            };
            for (index, bytes) in ids.bytes.iter().enumerate() {
                let Some(new_area) = new.areas.get(index) else { continue };
                let read = unit_area_from_id(*bytes, IdLayout::Today, None, None);
                let area = |part: &str| what(&format!("area {index} {frames:?} {placement:?} {part}"));
                match read {
                    Ok(read) => {
                        tally.same(&area("unit"), read.unit(), unit);
                        tally.same(&area("area number"), usize::from(read.area()), index);
                        tally.same(&area("group"), read.group(), FIXTURE_GROUP);
                        // the table gives a pose the human body, the ID says which schema it is
                        let expected = match new_area.coding.resolve(frames, placement) {
                            AreaCoding::Pose { frames, .. } => AreaCoding::Pose {
                                frames,
                                schema: schema_named(&ids.schema),
                            },
                            other => other,
                        };
                        tally.same(&area("coding"), read.coding(), expected);
                    }
                    Err(error) => tally.differences.push(format!("{}: the old ID does not read: {error}", area("id"))),
                }
            }
        }
    }
    println!(
        "compared {} values, {} differences, {} decided (U3)",
        tally.compared,
        tally.differences.len(),
        tally.decided.len()
    );
    assert!(tally.compared >= 600);
    assert!(tally.differences.is_empty(), "{:#?}", tally.differences);
    // U3: exactly the two decided differences, with exactly these numbers
    let expected: Vec<_> = ANALOG_PINS_DECIDED
        .iter()
        .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        .collect();
    assert_eq!(tally.decided, expected);
}
