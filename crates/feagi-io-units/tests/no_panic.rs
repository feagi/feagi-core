//! Nothing a robot or an old file can send may stop the program.

use feagi_io_units::legacy::{code, unit_area_from_id, IdLayout};
use feagi_io_units::{AllowedFrames, CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, SensorUnit, Unit, UnitArea};
use std::fmt::Write;
use std::num::NonZeroU16;

/// A small generator with a fixed seed, so a failure can be repeated
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Mostly zeros and ones, because the tags of the enums and options are made of them
    fn byte(&mut self) -> u8 {
        let n = self.next();
        let more = (n >> 8) as u8;
        match n % 10 {
            0..=4 => 0,
            5 | 6 => 1,
            7 => more % 14,
            8 => more % 5 + 2,
            _ => more,
        }
    }

    /// A number below `limit`, which must not be 0
    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    /// A number from `low` to `high`, both included
    fn between(&mut self, low: u32, high: u32) -> u32 {
        low + (self.next() % (u64::from(high) - u64::from(low) + 1)) as u32
    }
}

#[test]
fn random_bytes_decode_without_a_panic() {
    let mut random = XorShift(0x9E37_79B9_7F4A_7C15);
    let (mut requests, mut areas, mut listed) = (0usize, 0usize, 0usize);
    let mut text = String::new();
    for _ in 0..200_000 {
        let length = (random.next() % 40) as usize;
        let bytes: Vec<u8> = (0..length).map(|_| random.byte()).collect();
        if let Ok(request) = postcard::from_bytes::<CorticalUnitSpawnRequest>(&bytes) {
            requests += 1;
            match request.check() {
                Ok(checked) => {
                    for row in [0u16, 1, 300, u16::MAX] {
                        for area in checked.areas(row) {
                            text.clear();
                            write!(text, "{} {:?}", area.name(), area.position()).expect("a string takes text");
                            listed += 1;
                        }
                    }
                }
                Err(error) => {
                    text.clear();
                    write!(text, "{error}").expect("a string takes text");
                }
            }
        }
        if let Ok(area) = postcard::from_bytes::<UnitArea>(&bytes) {
            areas += 1;
            assert!(usize::from(area.area()) < area.unit().definition().areas.len());
            let _ = (area.coding(), area.hold_last_frame(), area.occupies_same_place(&area));
        }
    }
    println!("decoded {requests} requests ({listed} areas listed) and {areas} unit areas from 200000 strings");
    assert!(requests > 100 && areas > 100 && listed >= 50, "the strings should reach the checks");
}

#[test]
fn every_flag_value_with_every_code_reads_without_a_panic() {
    let mut random = XorShift(0x1234_5678_9ABC_DEF1);
    let sensors = SensorUnit::ALL.iter().map(|unit| (b'i', code(Unit::Sensor(*unit))));
    let motors = MotorUnit::ALL.iter().map(|unit| (b'o', code(Unit::Motor(*unit))));
    let codes: Vec<(u8, [u8; 3])> = sensors.chain(motors).chain([(b'i', *b"???"), (b'x', *b"inf")]).collect();
    let (mut read, mut refused) = (0u64, 0u64);
    for flags in 0..=u16::MAX {
        let [low, high] = flags.to_le_bytes();
        for (direction, code) in &codes {
            let [six, seven] = [random.byte(), random.byte()];
            let id = [*direction, code[0], code[1], code[2], low, high, six, seven];
            for layout in [IdLayout::Today, IdLayout::Earlier] {
                match unit_area_from_id(id, layout, None, None) {
                    Ok(_) => read += 1,
                    Err(error) => {
                        refused += 1;
                        assert!(!error.to_string().is_empty());
                    }
                }
            }
        }
    }
    println!("read {read} IDs and refused {refused}");
    assert!(read > 0 && refused > 0);
}

/// A size for one area, in the five forms the brief names: within the limits, at a limit, next to a
/// limit, or any number. `frames` lets about half of the sizes of an area with variants take a width
/// that a variant has.
fn random_size(random: &mut XorShift, area: &feagi_io_units::AreaDefinition, frames: Frames) -> [u32; 3] {
    let mut size = [0u32; 3];
    let kind = random.below(10);
    for (axis, slot) in size.iter_mut().enumerate() {
        let (smallest, largest) = (area.size_smallest[axis], area.size_largest[axis]);
        *slot = match kind {
            0..=3 => random.between(smallest, largest),
            4..=6 => [smallest, largest][random.below(2) as usize],
            7 | 8 => {
                let edge = [
                    smallest.wrapping_sub(1),
                    smallest.wrapping_add(1),
                    largest.wrapping_sub(1),
                    largest.wrapping_add(1),
                ];
                edge[random.below(4) as usize]
            }
            _ => random.next() as u32,
        };
    }
    if let Some(variant) = area
        .variants
        .iter()
        .filter(|variant| variant.frames == frames)
        .nth(random.below(3) as usize)
    {
        if random.below(2) == 0 {
            size[0] = variant.width;
        }
    }
    size
}

#[test]
fn requests_built_from_random_fields_list_areas_without_a_panic() {
    const TRIES: usize = 20_000;
    let mut random = XorShift(0x0DDB_1A5E_5BAD_5EED);
    let units: Vec<Unit> = SensorUnit::ALL
        .iter()
        .map(|unit| Unit::Sensor(*unit))
        .chain(MotorUnit::ALL.iter().map(|unit| Unit::Motor(*unit)))
        .collect();
    let (mut passed, mut listed) = (0usize, 0usize);
    let mut text = String::new();
    for _ in 0..TRIES {
        let unit = units[random.below(units.len() as u64) as usize];
        let definition = unit.definition();
        // Most requests ask for what the unit allows; the rest may ask for too much
        let frames = if matches!(definition.frames, AllowedFrames::AbsoluteOnly) && random.below(10) != 0 || random.below(2) == 0 {
            Frames::Absolute
        } else {
            Frames::Incremental
        };
        let placement = if random.below(2) == 0 {
            Placement::Linear
        } else {
            Placement::Fractional
        };
        let group = if random.below(4) == 0 {
            random.next() as u16
        } else {
            random.below(4) as u16
        };
        let channels = if random.below(10) == 0 {
            random.next() as u16
        } else {
            random.between(1, 8) as u16
        };
        let channels = NonZeroU16::new(channels).unwrap_or(NonZeroU16::MIN);
        let mut request = CorticalUnitSpawnRequest::new(unit)
            .with_group(group)
            .with_channels(channels)
            .with_frames(frames)
            .with_placement(placement);
        // A motor given a hold is refused, so only one in twenty of them gets one
        let hold = random.below(3);
        if hold != 0 && (matches!(unit, Unit::Sensor(_)) || random.below(20) == 0) {
            request = request.with_hold_last_frame(hold == 1);
        }
        let mut chosen: Vec<Option<[u32; 3]>> = Vec::new();
        for (index, area) in definition.areas.iter().enumerate() {
            if random.below(10) < 4 {
                chosen.push(None);
            } else {
                let size = random_size(&mut random, area, frames);
                request = request.with_channel_size(index as u8, size).expect("the unit has this area");
                chosen.push(Some(size));
            }
        }
        // And now and then a size for an area the unit does not have
        if random.below(50) == 0 {
            let missing = definition.areas.len() as u8 + random.below(3) as u8;
            assert!(request.with_channel_size(missing, [1, 1, 1]).is_err());
        }
        let Ok(checked) = request.check() else { continue };
        passed += 1;
        for row in [0u16, 1, u16::MAX] {
            let mut count = 0;
            for (index, area) in checked.areas(row).enumerate() {
                count += 1;
                listed += 1;
                text.clear();
                write!(text, "{} {:?}", area.name(), area.position()).expect("a string takes text");
                assert!(!text.is_empty());
                let definition_area = &definition.areas[index];
                let one_channel = match chosen[index] {
                    Some(size) => size,
                    None => match definition_area.variants.iter().find(|variant| variant.frames == frames) {
                        Some(variant) => [variant.width, definition_area.size_default[1], definition_area.size_default[2]],
                        None => definition_area.size_default,
                    },
                };
                let expected = [one_channel[0] * u32::from(channels.get()), one_channel[1], one_channel[2]];
                assert_eq!(area.size(), expected, "{unit:?} area {index}: one channel times the channels");
            }
            assert_eq!(count, definition.areas.len(), "{unit:?} lists every area");
        }
    }
    println!("{passed} of {TRIES} random requests passed check ({listed} areas listed)");
    assert!(passed * 4 >= TRIES, "at least a quarter should pass check: {passed} of {TRIES}");
}
