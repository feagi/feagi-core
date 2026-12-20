//! The spectrum and MIDI coders against recorded answers of the old core.
//!
//! `data/old_sound_coders.json` holds what the old audio spectrum encoder and decoder, the old MIDI input encoder
//! and the old MIDI output decoder (`feagi-sensorimotor`, old core commit 1e7c21b9) answered for chosen inputs. The
//! file is written by a program that contains only the old code. Every voxel, value and flag is compared bit for bit.

mod common;

use core::num::NonZeroU16;

use common::{same_voxels, strength, voxels};
use feagi_io_units::{Column, MidiControl, MidiControls, MidiLayout, Placement, SpectrumColumn, SpectrumLayout, Voxel};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Fixture {
    old_commit: String,
    audio_encode: Vec<AudioEncode>,
    audio_decode: Vec<AudioDecode>,
    midi_encode: Vec<MidiEncode>,
    midi_decode: Vec<MidiDecode>,
}

/// The columns and phase steps of a channel, the channels, the spectra, and the voxels (null: the old code refused)
#[derive(Deserialize)]
struct AudioEncode {
    columns: u32,
    steps: u32,
    channels: u32,
    spectra: Vec<Vec<(Value, u32)>>,
    voxels: Value,
}

/// The sizes, the strengths and levels per channel, and the voxels of the notes and of the controls
#[derive(Deserialize)]
struct MidiEncode {
    notes: u32,
    depth: u32,
    fractional: u8,
    channels: u32,
    strengths: Vec<Vec<Value>>,
    levels: Vec<Vec<Value>>,
    note_voxels: Value,
    control_voxels: Value,
}

/// The bits of the magnitude and the phase step of every column, per channel
type SpectrumBits = Vec<Vec<[u32; 2]>>;

#[derive(Deserialize)]
struct AudioDecode {
    sound: [u32; 3],
    bursts: Vec<(Value, SpectrumBits, Vec<u8>)>,
}

/// The bits of the strengths of the notes, and of the levels of the controls, of one channel
type FrameBits = (Vec<u32>, Vec<Option<u32>>);

#[derive(Deserialize)]
struct MidiDecode {
    midi: [u32; 4],
    bursts: Vec<(Value, Value, Vec<FrameBits>, Vec<u8>)>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("data/old_sound_coders.json")).expect("the fixture is not valid")
}

fn channels(n: u32) -> NonZeroU16 {
    NonZeroU16::new(n as u16).expect("channels")
}

fn flags(values: &[u8]) -> Vec<bool> {
    values.iter().map(|c| *c == 1).collect()
}

fn placement(fractional: u8) -> Placement {
    if fractional == 1 {
        Placement::Fractional
    } else {
        Placement::Linear
    }
}

#[test]
fn the_fixture_names_its_old_commit_and_stays_small() {
    let f = fixture();
    assert_eq!(f.old_commit, "1e7c21b9");
    let size = include_str!("data/old_sound_coders.json").len();
    println!(
        "fixture: {} audio encodes, {} audio decode groups, {} MIDI encodes, {} MIDI decode groups, {size} bytes",
        f.audio_encode.len(),
        f.audio_decode.len(),
        f.midi_encode.len(),
        f.midi_decode.len()
    );
    assert!(size < 40_000, "the fixture is {size} bytes");
}

#[test]
fn the_spectrum_encoder_writes_what_the_old_encoder_wrote() {
    let (mut written, mut refused, mut voxels_compared) = (0, 0, 0);
    for (index, case) in fixture().audio_encode.iter().enumerate() {
        let AudioEncode {
            columns,
            steps,
            channels: n,
            spectra,
            voxels: old,
        } = case;
        let layout = SpectrumLayout::new(channels(*n), *columns, *steps).expect("layout");
        let mut out = vec![];
        let result: Result<(), _> = spectra.iter().enumerate().try_for_each(|(channel, spectrum)| {
            let spectrum: Vec<SpectrumColumn> = spectrum
                .iter()
                .map(|(magnitude, phase_step)| SpectrumColumn {
                    magnitude: strength(magnitude),
                    phase_step: *phase_step,
                })
                .collect();
            layout.encode(channel as u16, &spectrum, |v| {
                out.push(v);
                Ok(())
            })
        });
        match old {
            Value::Null => {
                assert!(result.is_err(), "case {index}: the old code refused and the new one did not");
                refused += 1;
            }
            old => {
                result.unwrap_or_else(|e| panic!("case {index}: {e}"));
                let old = voxels(old);
                assert!(
                    same_voxels(&out, &old),
                    "case {index}: {columns}x{steps} {n} channels: new {out:?}, old {old:?}"
                );
                voxels_compared += old.len();
                written += 1;
            }
        }
    }
    println!("spectrum encoder: {written} written ({voxels_compared} voxels), {refused} refused by both, 0 differences");
    assert!(written >= 12 && refused >= 4);
}

#[test]
fn the_spectrum_decoder_reads_what_the_old_decoder_read() {
    let (mut bursts_compared, mut columns_compared) = (0, 0);
    for group in &fixture().audio_decode {
        let [columns, steps, n] = group.sound;
        let layout = SpectrumLayout::new(channels(n), columns, steps).expect("layout");
        let mut spectra = vec![SpectrumColumn::default(); layout.columns_total()];
        for (index, (input, want, want_changed)) in group.bursts.iter().enumerate() {
            let mut changed = vec![false; n as usize];
            layout.decode(voxels(input).iter(), &mut spectra, &mut changed).expect("decodes");
            let got: SpectrumBits = spectra
                .chunks(columns as usize)
                .map(|channel| channel.iter().map(|c| [c.magnitude.to_bits(), c.phase_step]).collect())
                .collect();
            assert_eq!(&got, want, "{:?} burst {index}", group.sound);
            assert_eq!(changed, flags(want_changed), "{:?} burst {index}", group.sound);
            bursts_compared += 1;
            columns_compared += spectra.len();
        }
    }
    println!("spectrum decoder: {bursts_compared} bursts, {columns_compared} columns, 0 differences");
    assert!(bursts_compared >= 40);
}

#[test]
fn the_midi_encoder_writes_what_the_old_encoder_wrote() {
    let (mut compared, mut voxels_compared) = (0, 0);
    for (index, case) in fixture().midi_encode.iter().enumerate() {
        let MidiEncode {
            notes,
            depth,
            fractional,
            channels: n,
            strengths,
            levels,
            note_voxels: old_notes,
            control_voxels: old_controls,
        } = case;
        let layout = MidiLayout::new(channels(*n), *notes, placement(*fractional), *depth).expect("layout");
        let (mut note_voxels, mut control_voxels) = (vec![], vec![]);
        for (channel, strengths) in strengths.iter().enumerate() {
            let strengths: Vec<f32> = strengths.iter().map(strength).collect();
            layout
                .encode_notes(channel as u16, &strengths, |v| {
                    note_voxels.push(v);
                    Ok(())
                })
                .unwrap_or_else(|e| panic!("case {index}: {e}"));
        }
        for (channel, levels) in levels.iter().enumerate() {
            let mut set: MidiControls = [None; MidiControl::COUNT];
            for (slot, level) in set.iter_mut().zip(levels) {
                *slot = (!level.is_null()).then(|| strength(level));
            }
            layout
                .encode_controls(channel as u16, &set, |v| {
                    control_voxels.push(v);
                    Ok(())
                })
                .unwrap_or_else(|e| panic!("case {index}: {e}"));
        }
        let (old_notes, old_controls) = (voxels(old_notes), voxels(old_controls));
        assert!(
            same_voxels(&note_voxels, &old_notes),
            "case {index}: notes: new {note_voxels:?}, old {old_notes:?}"
        );
        // the old core lit every voxel from Z 149 on of a fractional level, whatever its weight; the new coder stops
        // where the weight is gone, so a fractional area of more than 149 is compared on the voxels below
        if *fractional == 1 && *depth > 149 {
            // (a level of 0 lights its last bin only, in the old core as in the new)
            let zero: Vec<u32> = levels
                .iter()
                .enumerate()
                .flat_map(|(channel, levels)| {
                    levels
                        .iter()
                        .enumerate()
                        .map(move |(control, level)| (channel * MidiControl::COUNT + control, level))
                })
                .filter(|(_, level)| !level.is_null() && strength(level).clamp(0.0, 1.0) == 0.0)
                .map(|(column, _)| column as u32)
                .collect();
            let below: Vec<Voxel> = old_controls
                .iter()
                .copied()
                .filter(|v| v.xyz()[2] < 149 || zero.contains(&v.xyz()[0]))
                .collect();
            assert!(
                same_voxels(&control_voxels, &below),
                "case {index}: controls: new {control_voxels:?}, old {old_controls:?}"
            );
        } else {
            assert!(
                same_voxels(&control_voxels, &old_controls),
                "case {index}: controls: new {control_voxels:?}, old {old_controls:?}"
            );
        }
        voxels_compared += old_notes.len() + old_controls.len();
        compared += 1;
    }
    println!("MIDI encoder: {compared} cases, {voxels_compared} voxels, 0 differences");
    assert!(compared >= 15);
}

#[test]
fn the_midi_decoder_reads_what_the_old_decoder_read() {
    let (mut bursts_compared, mut values_compared) = (0, 0);
    for group in &fixture().midi_decode {
        let [notes, depth, fractional, n] = group.midi;
        let layout = MidiLayout::new(channels(n), notes, placement(fractional as u8), depth).expect("layout");
        let mut held_notes = vec![0.0f32; layout.notes_total()];
        let mut held_levels = vec![None; layout.controls_total()];
        let mut columns = vec![Column::default(); layout.scratch_columns()];
        for (index, (note_input, control_input, want, want_changed)) in group.bursts.iter().enumerate() {
            let mut changed = vec![false; n as usize];
            layout
                .decode(
                    voxels(note_input).iter(),
                    voxels(control_input).iter(),
                    &mut held_notes,
                    &mut held_levels,
                    &mut columns,
                    &mut changed,
                )
                .expect("decodes");
            let got: Vec<FrameBits> = held_notes
                .chunks(notes as usize)
                .zip(held_levels.chunks(MidiControl::COUNT))
                .map(|(notes, levels)| {
                    (
                        notes.iter().map(|s| s.to_bits()).collect(),
                        levels.iter().map(|l| l.map(f32::to_bits)).collect(),
                    )
                })
                .collect();
            assert_eq!(&got, want, "{:?} burst {index}", group.midi);
            assert_eq!(changed, flags(want_changed), "{:?} burst {index}", group.midi);
            bursts_compared += 1;
            values_compared += held_notes.len() + held_levels.len();
        }
    }
    println!("MIDI decoder: {bursts_compared} bursts, {values_compared} values, 0 differences");
    assert!(bursts_compared >= 40);
}
