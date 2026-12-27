//! The spectrum coder and the MIDI coder: sound as columns of frequency, and one instrument as notes and controls.

use core::num::NonZeroU16;

use crate::feagi_io_units::{
    AreaCoder, CoderError, Column, CorticalUnitSpawnRequest, MidiControl, MidiControls, MidiLayout, MotorUnit, PercentageLayout, Placement,
    SensorUnit, SinkFull, SpectrumColumn, SpectrumLayout, Unit, UnitCoder, ValueCount, Voxel, MAX_DEPTH,
};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn spectrum(n: u16, columns: u32, steps: u32) -> SpectrumLayout {
    SpectrumLayout::new(channels(n), columns, steps).expect("layout")
}

fn midi(n: u16, notes: u32, placement: Placement, depth: u32) -> MidiLayout {
    MidiLayout::new(channels(n), notes, placement, depth).expect("layout")
}

type Placed = Vec<(u32, u32, u32, f32)>;

fn placed(v: &Voxel) -> (u32, u32, u32, f32) {
    let [x, y, z] = v.xyz();
    (x, y, z, v.strength_value())
}

fn column(magnitude: f32, phase_step: u32) -> SpectrumColumn {
    SpectrumColumn { magnitude, phase_step }
}

fn encode_spectrum(l: &SpectrumLayout, channel: u16, columns: &[SpectrumColumn]) -> Result<Placed, CoderError> {
    let mut out = vec![];
    l.encode(channel, columns, |v| {
        out.push(placed(&v));
        Ok(())
    })?;
    Ok(out)
}

fn encode_notes(l: &MidiLayout, channel: u16, strengths: &[f32]) -> Result<Placed, CoderError> {
    let mut out = vec![];
    l.encode_notes(channel, strengths, |v| {
        out.push(placed(&v));
        Ok(())
    })?;
    Ok(out)
}

fn encode_controls(l: &MidiLayout, channel: u16, levels: &MidiControls) -> Result<Placed, CoderError> {
    let mut out = vec![];
    l.encode_controls(channel, levels, |v| {
        out.push(placed(&v));
        Ok(())
    })?;
    Ok(out)
}

fn controls(set: &[(MidiControl, f32)]) -> MidiControls {
    let mut levels = [None; MidiControl::COUNT];
    for (control, level) in set {
        levels[control.column()] = Some(*level);
    }
    levels
}

fn voxels(list: &[(u32, u32, u32, f32)]) -> Vec<Voxel> {
    list.iter().map(|(x, y, z, s)| Voxel::new(*x, *y, *z, *s)).collect()
}

//region Spectrum Encode

#[test]
fn a_column_above_zero_is_a_voxel_at_its_frequency_and_phase_step() {
    let l = spectrum(2, 4, 8);
    let spectrum = [column(0.5, 3), column(0.0, 0), column(1.0, 7), column(0.25, 0)];
    assert_eq!(
        encode_spectrum(&l, 0, &spectrum).unwrap(),
        [(0, 3, 0, 0.5), (2, 7, 0, 1.0), (3, 0, 0, 0.25)]
    );
    // the second channel starts after the columns of the first
    assert_eq!(
        encode_spectrum(&l, 1, &spectrum).unwrap(),
        [(4, 3, 0, 0.5), (6, 7, 0, 1.0), (7, 0, 0, 0.25)]
    );
    assert_eq!(encode_spectrum(&l, 2, &spectrum), Err(CoderError::UnknownChannel { channel: 2 }));
}

#[test]
fn a_magnitude_above_one_is_one_and_not_a_number_is_written_as_the_old_frame_kept_it() {
    let l = spectrum(1, 8, 1);
    let spectrum = [
        column(1.0f32.next_up(), 0),
        column(f32::INFINITY, 0),
        column(f32::MAX, 0),
        column(-0.0, 0),
        column(-1.0, 0),
        column(f32::NEG_INFINITY, 0),
        column(f32::NAN, 0),
        column(f32::MIN_POSITIVE, 0),
    ];
    let placed = encode_spectrum(&l, 0, &spectrum).unwrap();
    let kept: Vec<u32> = placed.iter().map(|p| p.0).collect();
    assert_eq!(kept, [0, 1, 2, 6, 7]);
    assert_eq!(&placed[..3].iter().map(|p| p.3).collect::<Vec<_>>(), &[1.0, 1.0, 1.0]);
    assert!(placed[3].3.is_nan());
    assert_eq!(placed[4].3, f32::MIN_POSITIVE);
}

#[test]
fn a_phase_step_outside_the_layout_is_an_error_also_in_a_silent_column_and_nothing_is_written() {
    let l = spectrum(1, 3, 4);
    let mut written = 0;
    for spectrum in [
        [column(0.5, 0), column(0.5, 1), column(0.5, 4)],
        [column(0.5, 0), column(0.0, 99), column(0.5, 1)],
        [column(0.5, u32::MAX), column(0.5, 0), column(0.5, 0)],
    ] {
        let result = l.encode(0, &spectrum, |_| {
            written += 1;
            Ok(())
        });
        assert!(matches!(result, Err(CoderError::PhaseStepOutOfRange { steps: 4, .. })), "{spectrum:?}");
    }
    assert_eq!(written, 0);
    assert_eq!(
        l.encode(0, &[column(0.5, 4), column(0.5, 0), column(0.5, 0)], |_| Ok(())),
        Err(CoderError::PhaseStepOutOfRange { phase_step: 4, steps: 4 })
    );
    assert!(!CoderError::PhaseStepOutOfRange { phase_step: 4, steps: 4 }.to_string().is_empty());
}

#[test]
fn a_spectrum_of_another_length_is_an_error_and_a_full_sink_is_not_a_panic() {
    let l = spectrum(1, 3, 2);
    assert_eq!(
        encode_spectrum(&l, 0, &[column(0.5, 0); 2]),
        Err(CoderError::WrongGridLength { expected: 3, got: 2 })
    );
    assert_eq!(
        encode_spectrum(&l, 0, &[column(0.5, 0); 4]),
        Err(CoderError::WrongGridLength { expected: 3, got: 4 })
    );
    let mut taken = 0;
    let result = l.encode(0, &[column(0.5, 0); 3], |_| {
        taken += 1;
        if taken > 1 {
            Err(SinkFull)
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err(CoderError::SinkFull));
}

#[test]
fn spectrum_layouts_that_cannot_be_are_refused() {
    let n = channels(2);
    assert_eq!(SpectrumLayout::new(n, 0, 1).err(), Some(CoderError::BadLayout));
    assert_eq!(SpectrumLayout::new(n, 1, 0).err(), Some(CoderError::BadLayout));
    assert_eq!(SpectrumLayout::new(n, 1 << 16, 1 << 16).err(), Some(CoderError::AreaTooLarge));
    assert_eq!(SpectrumLayout::new(n, u32::MAX, 1).err(), Some(CoderError::AreaTooLarge));
    let l = spectrum(3, 513, 16);
    assert_eq!((l.columns(), l.phase_steps(), l.columns_total(), l.scratch_columns()), (513, 16, 1539, 0));
}

//endregion

//region Spectrum Decode

struct Heard {
    spectra: Vec<SpectrumColumn>,
    changed: Vec<bool>,
}

impl Heard {
    fn new(l: &SpectrumLayout, fill: SpectrumColumn) -> Self {
        Self {
            spectra: vec![fill; l.columns_total()],
            changed: vec![false; usize::from(l.channels().get())],
        }
    }

    fn decode(&mut self, l: &SpectrumLayout, list: &[Voxel]) {
        l.decode(list.iter(), &mut self.spectra, &mut self.changed).expect("decodes");
    }
}

#[test]
fn every_decode_silences_everything_and_marks_every_channel_also_without_voxels() {
    let l = spectrum(2, 3, 4);
    let mut heard = Heard::new(&l, column(0.9, 2));
    heard.decode(&l, &[]);
    assert!(heard.spectra.iter().all(|c| *c == SpectrumColumn::default()));
    assert_eq!(heard.changed, [true, true]);
    // voxels that all fall outside do the same
    let mut heard = Heard::new(&l, column(0.9, 2));
    heard.decode(&l, &voxels(&[(6, 0, 0, 1.0), (0, 4, 0, 1.0), (0, 0, 1, 1.0)]));
    assert!(heard.spectra.iter().all(|c| *c == SpectrumColumn::default()));
    assert_eq!(heard.changed, [true, true]);
    // a later burst silences what an earlier one wrote
    heard.decode(&l, &voxels(&[(1, 2, 0, 0.5)]));
    assert_eq!(heard.spectra[1], column(0.5, 2));
    heard.decode(&l, &[]);
    assert!(heard.spectra.iter().all(|c| *c == SpectrumColumn::default()));
}

#[test]
fn a_silent_column_has_no_magnitude_and_phase_step_zero() {
    assert_eq!(SpectrumColumn::default(), column(0.0, 0));
}

#[test]
fn strengths_are_kept_in_zero_to_one_and_zero_or_less_is_skipped() {
    let l = spectrum(1, 6, 2);
    let mut heard = Heard::new(&l, SpectrumColumn::default());
    heard.decode(
        &l,
        &voxels(&[
            (0, 1, 0, 5.0),
            (1, 1, 0, f32::INFINITY),
            (2, 1, 0, 0.0),
            (3, 1, 0, -0.5),
            (4, 1, 0, f32::NEG_INFINITY),
            (5, 1, 0, f32::NAN),
        ]),
    );
    assert_eq!(
        heard.spectra,
        [
            column(1.0, 1),
            column(1.0, 1),
            column(0.0, 0),
            column(0.0, 0),
            column(0.0, 0),
            column(0.0, 0)
        ]
    );
}

#[test]
fn the_strongest_voxel_of_a_column_wins_and_the_first_of_equals() {
    let l = spectrum(1, 2, 4);
    let mut heard = Heard::new(&l, SpectrumColumn::default());
    heard.decode(
        &l,
        &voxels(&[
            (0, 1, 0, 0.5),
            (0, 2, 0, 0.75),
            (0, 3, 0, 0.25),
            (1, 3, 0, 0.5),
            (1, 0, 0, 0.5),
            (1, 2, 0, 0.5),
        ]),
    );
    assert_eq!(heard.spectra, [column(0.75, 2), column(0.5, 3)]);
    // a NaN never wins and never replaces a strength
    heard.decode(&l, &voxels(&[(0, 1, 0, f32::NAN), (0, 2, 0, 0.1), (0, 3, 0, f32::NAN)]));
    assert_eq!(heard.spectra[0], column(0.1, 2));
}

#[test]
fn voxels_outside_the_area_or_above_z_zero_are_skipped() {
    let l = spectrum(2, 2, 3);
    let mut heard = Heard::new(&l, SpectrumColumn::default());
    heard.decode(
        &l,
        &voxels(&[
            (4, 0, 0, 1.0),
            (u32::MAX, 0, 0, 1.0),
            (0, 3, 0, 1.0),
            (0, u32::MAX, 0, 1.0),
            (0, 0, 1, 1.0),
            (1, 2, u32::MAX, 1.0),
            (3, 2, 0, 0.5),
        ]),
    );
    assert_eq!(heard.spectra, [column(0.0, 0), column(0.0, 0), column(0.0, 0), column(0.5, 2)]);
}

#[test]
fn a_spectrum_comes_back_from_its_voxels_up_to_the_phase_and_magnitude_it_has() {
    let l = spectrum(2, 5, 6);
    let sent = [
        [column(0.5, 5), column(0.0, 0), column(1.0, 1), column(0.125, 0), column(0.75, 3)],
        [column(0.0, 0); 5],
    ];
    let mut list = vec![];
    for (channel, spectrum) in sent.iter().enumerate() {
        list.extend(
            encode_spectrum(&l, channel as u16, spectrum)
                .unwrap()
                .iter()
                .map(|p| Voxel::new(p.0, p.1, p.2, p.3)),
        );
    }
    let mut heard = Heard::new(&l, SpectrumColumn::default());
    heard.decode(&l, &list);
    let want: Vec<SpectrumColumn> = sent.iter().flatten().copied().collect();
    assert_eq!(heard.spectra, want);
}

#[test]
fn spectrum_buffers_that_are_short_are_named() {
    let l = spectrum(2, 3, 2);
    let none: [Voxel; 0] = [];
    assert_eq!(
        l.decode(none.iter(), &mut [SpectrumColumn::default(); 5], &mut [false; 2]),
        Err(CoderError::BufferTooSmall { needed: 6 })
    );
    assert_eq!(
        l.decode(none.iter(), &mut [SpectrumColumn::default(); 6], &mut [false; 1]),
        Err(CoderError::BufferTooSmall { needed: 2 })
    );
    // flags past the channels are not touched
    let mut changed = [false; 3];
    l.decode(none.iter(), &mut [SpectrumColumn::default(); 7], &mut changed).unwrap();
    assert_eq!(changed, [true, true, false]);
}

//endregion

//region Midi Controls And Notes

#[test]
fn the_controls_are_five_in_the_order_of_their_columns() {
    assert_eq!(MidiControl::COUNT, 5);
    for (column, control) in MidiControl::ALL.into_iter().enumerate() {
        assert_eq!(control.column(), column);
        assert_eq!(MidiControl::from_column(column), Some(control));
    }
    assert_eq!(MidiControl::from_column(5), None);
    assert_eq!(MidiControl::from_column(usize::MAX), None);
    assert_eq!(
        MidiControl::ALL,
        [
            MidiControl::PitchBendUp,
            MidiControl::PitchBendDown,
            MidiControl::Modulation,
            MidiControl::Sustain,
            MidiControl::Volume
        ]
    );
}

#[test]
fn a_note_above_zero_is_a_voxel_with_its_strength_times_255() {
    let l = midi(2, 4, Placement::Linear, 10);
    let strengths = [0.5, 0.0, 1.0, 2.0];
    assert_eq!(
        encode_notes(&l, 0, &strengths).unwrap(),
        [(0, 0, 0, 127.5), (2, 0, 0, 255.0), (3, 0, 0, 510.0)]
    );
    assert_eq!(
        encode_notes(&l, 1, &strengths).unwrap(),
        [(4, 0, 0, 127.5), (6, 0, 0, 255.0), (7, 0, 0, 510.0)]
    );
    // zero, negative and not-a-number write nothing; infinity is written as it is
    let odd = [-0.0, -1.0, f32::NAN, f32::INFINITY];
    assert_eq!(encode_notes(&l, 0, &odd).unwrap(), [(3, 0, 0, f32::INFINITY)]);
    // every velocity of MIDI
    let l = midi(1, 128, Placement::Linear, 10);
    let velocities: Vec<f32> = (0..128).map(|v| v as f32 / 127.0).collect();
    assert_eq!(encode_notes(&l, 0, &velocities).unwrap().len(), 127);
}

#[test]
fn notes_of_another_length_or_for_another_channel_are_errors() {
    let l = midi(2, 4, Placement::Linear, 10);
    assert_eq!(encode_notes(&l, 0, &[0.5; 3]), Err(CoderError::WrongGridLength { expected: 4, got: 3 }));
    assert_eq!(encode_notes(&l, 2, &[0.5; 4]), Err(CoderError::UnknownChannel { channel: 2 }));
}

#[test]
fn a_control_is_a_percentage_column_per_control_and_channel() {
    let l = midi(2, 4, Placement::Linear, 10);
    // z 0 is the full level, the last z is none, as for every unsigned linear percentage
    let levels = controls(&[
        (MidiControl::PitchBendDown, 1.0),
        (MidiControl::Volume, 0.0),
        (MidiControl::Modulation, 0.5),
    ]);
    assert_eq!(encode_controls(&l, 0, &levels).unwrap(), [(1, 0, 0, 1.0), (2, 0, 5, 1.0), (4, 0, 9, 1.0)]);
    assert_eq!(encode_controls(&l, 1, &levels).unwrap(), [(6, 0, 0, 1.0), (7, 0, 5, 1.0), (9, 0, 9, 1.0)]);
    // a control that is not driven writes nothing
    assert_eq!(encode_controls(&l, 0, &[None; MidiControl::COUNT]).unwrap(), []);
    assert_eq!(encode_controls(&l, 2, &levels), Err(CoderError::UnknownChannel { channel: 2 }));
}

/// No second formula: every level gives the voxels the percentage coder gives for the same column.
#[test]
fn the_levels_are_written_by_the_percentage_coder() {
    for placement in [Placement::Linear, Placement::Fractional] {
        for depth in [1, 2, 10, 149, 150, 1024] {
            let l = midi(3, 2, placement, depth);
            let percentage = PercentageLayout::new(channels(15), ValueCount::One, false, placement, depth).expect("layout");
            for k in 0..=4096 {
                let level = k as f32 / 4096.0;
                let mut want = vec![];
                percentage
                    .encode(2 * 5 + 3, &[level], |v| {
                        want.push(placed(&v));
                        Ok(())
                    })
                    .unwrap();
                let got = encode_controls(&l, 2, &controls(&[(MidiControl::Sustain, level)])).unwrap();
                assert_eq!(got, want, "{placement:?} depth {depth} level {level}");
            }
        }
    }
}

#[test]
fn a_level_is_kept_in_zero_to_one_and_not_a_number_is_an_error_with_nothing_written() {
    let l = midi(1, 1, Placement::Linear, 10);
    let one = encode_controls(&l, 0, &controls(&[(MidiControl::Volume, 1.0)])).unwrap();
    let zero = encode_controls(&l, 0, &controls(&[(MidiControl::Volume, 0.0)])).unwrap();
    for high in [1.5, f32::INFINITY, f32::MAX] {
        assert_eq!(encode_controls(&l, 0, &controls(&[(MidiControl::Volume, high)])).unwrap(), one);
    }
    for low in [-0.5, f32::NEG_INFINITY, -0.0] {
        assert_eq!(encode_controls(&l, 0, &controls(&[(MidiControl::Volume, low)])).unwrap(), zero);
    }
    let mut written = 0;
    let levels = controls(&[(MidiControl::PitchBendUp, 0.5), (MidiControl::Sustain, f32::NAN)]);
    let result = l.encode_controls(0, &levels, |_| {
        written += 1;
        Ok(())
    });
    assert_eq!(result, Err(CoderError::ValueOutOfRange { value: 3 }));
    assert_eq!(written, 0);
}

#[test]
fn a_fractional_level_stops_where_the_weight_is_gone() {
    // from Z 149 on the weight of a bin is 0 in 32 bits; the old core lit every further voxel of the column
    let l = midi(1, 1, Placement::Fractional, 1024);
    let placed = encode_controls(&l, 0, &controls(&[(MidiControl::Modulation, 1.0f32.next_down())])).unwrap();
    assert!(placed.len() <= 24 && placed.iter().all(|p| p.2 < 149), "{} voxels", placed.len());
    // a level of 0 lights the last bin
    assert_eq!(
        encode_controls(&l, 0, &controls(&[(MidiControl::Modulation, 0.0)])).unwrap(),
        [(2, 0, 1023, 1.0)]
    );
}

#[test]
fn midi_layouts_that_cannot_be_are_refused_and_a_full_sink_is_not_a_panic() {
    let n = channels(2);
    assert_eq!(MidiLayout::new(n, 0, Placement::Linear, 10).err(), Some(CoderError::BadLayout));
    assert_eq!(MidiLayout::new(n, 4, Placement::Linear, 0).err(), Some(CoderError::NoDepth));
    assert_eq!(
        MidiLayout::new(n, 4, Placement::Linear, MAX_DEPTH + 1).err(),
        Some(CoderError::TooDeep {
            depth: MAX_DEPTH + 1,
            largest: MAX_DEPTH
        })
    );
    assert_eq!(MidiLayout::new(n, u32::MAX, Placement::Linear, 10).err(), Some(CoderError::AreaTooLarge));
    assert_eq!(
        MidiLayout::new(channels(u16::MAX), 4, Placement::Linear, 10).err(),
        Some(CoderError::AreaTooLarge)
    );
    assert!(MidiLayout::new(channels(13_000), 4, Placement::Linear, 10).is_ok());
    let l = midi(3, 128, Placement::Fractional, 20);
    assert_eq!((l.notes(), l.depth(), l.placement()), (128, 20, Placement::Fractional));
    assert_eq!((l.notes_total(), l.controls_total(), l.scratch_columns()), (384, 15, 15));
    let mut taken = 0;
    let result = l.encode_notes(0, &[1.0; 128], |_| {
        taken += 1;
        if taken > 5 {
            Err(SinkFull)
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err(CoderError::SinkFull));
}

//endregion

//region Midi Decode

struct Played {
    notes: Vec<f32>,
    levels: Vec<Option<f32>>,
    columns: Vec<Column>,
    changed: Vec<bool>,
}

impl Played {
    fn new(l: &MidiLayout) -> Self {
        Self {
            notes: vec![0.9; l.notes_total()],
            levels: vec![Some(0.9); l.controls_total()],
            columns: vec![Column::default(); l.scratch_columns()],
            changed: vec![false; usize::from(l.channels().get())],
        }
    }

    fn decode(&mut self, l: &MidiLayout, notes: &[Voxel], controls: &[Voxel]) {
        l.decode(
            notes.iter(),
            controls.iter(),
            &mut self.notes,
            &mut self.levels,
            &mut self.columns,
            &mut self.changed,
        )
        .expect("decodes");
    }
}

#[test]
fn every_midi_decode_silences_everything_and_marks_every_channel_also_without_voxels() {
    let l = midi(2, 3, Placement::Linear, 10);
    let mut played = Played::new(&l);
    played.decode(&l, &[], &[]);
    assert!(played.notes.iter().all(|s| *s == 0.0));
    assert!(played.levels.iter().all(Option::is_none));
    assert_eq!(played.changed, [true, true]);
    // voxels that all fall outside do the same, and one area can be active alone
    let mut played = Played::new(&l);
    played.decode(
        &l,
        &voxels(&[(6, 0, 0, 100.0), (0, 1, 0, 100.0), (0, 0, 1, 100.0)]),
        &voxels(&[(10, 0, 0, 1.0), (0, 1, 0, 1.0), (0, 0, 10, 1.0)]),
    );
    assert!(played.notes.iter().all(|s| *s == 0.0) && played.levels.iter().all(Option::is_none));
    played.decode(&l, &voxels(&[(1, 0, 0, 51.0)]), &[]);
    assert_eq!(played.notes, [0.0, 0.2, 0.0, 0.0, 0.0, 0.0]);
    assert!(played.levels.iter().all(Option::is_none));
    played.decode(&l, &[], &voxels(&[(7, 0, 0, 1.0)]));
    assert!(played.notes.iter().all(|s| *s == 0.0));
    assert_eq!(played.levels[7], Some(1.0));
    assert_eq!(played.levels.iter().filter(|level| level.is_some()).count(), 1);
}

#[test]
fn a_note_is_its_strength_over_255_kept_in_zero_to_one_and_the_strongest_wins() {
    let l = midi(1, 8, Placement::Linear, 10);
    let mut played = Played::new(&l);
    played.decode(
        &l,
        &voxels(&[
            (0, 0, 0, 255.0),
            (1, 0, 0, 300.0),
            (2, 0, 0, 1.0),
            (3, 0, 0, 0.0),
            (4, 0, 0, -5.0),
            (5, 0, 0, f32::NAN),
            (6, 0, 0, f32::INFINITY),
            (7, 0, 0, f32::NEG_INFINITY),
        ]),
        &[],
    );
    assert_eq!(played.notes, [1.0, 1.0, 1.0 / 255.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    played.decode(
        &l,
        &voxels(&[(0, 0, 0, 51.0), (0, 0, 0, 102.0), (0, 0, 0, 51.0), (1, 0, 0, 128.0), (1, 0, 0, 128.0)]),
        &[],
    );
    assert_eq!(played.notes[..2], [102.0 / 255.0, 128.0 / 255.0]);
}

#[test]
fn a_control_with_strength_zero_is_skipped_and_a_negative_one_counts() {
    let l = midi(1, 1, Placement::Linear, 11);
    let mut played = Played::new(&l);
    played.decode(&l, &[], &voxels(&[(0, 0, 0, 0.0), (1, 0, 0, -1.0), (2, 0, 10, 0.25), (3, 0, 5, 1000.0)]));
    assert_eq!(played.levels, [None, Some(1.0), Some(0.0), Some(0.5), None]);
}

/// No second formula: the levels read are those the percentage coder reads from the same voxels.
#[test]
fn the_levels_are_read_by_the_percentage_coder() {
    for placement in [Placement::Linear, Placement::Fractional] {
        for depth in [1, 2, 7, 149, 150, 300] {
            let l = midi(2, 1, placement, depth);
            let percentage = PercentageLayout::new(channels(10), ValueCount::One, false, placement, depth).expect("layout");
            let mut seed = 0x2545_F491_4F6C_DD1Du64 ^ u64::from(depth);
            for _ in 0..300 {
                let burst: Vec<Voxel> = (0..8)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        Voxel::new(
                            (seed % 11) as u32,
                            0,
                            ((seed >> 8) % (depth as u64 + 1)) as u32,
                            [1.0, 0.5, -1.0, 0.0][((seed >> 20) % 4) as usize],
                        )
                    })
                    .collect();
                let mut played = Played::new(&l);
                played.decode(&l, &[], &burst);
                let (mut values, mut changed) = (vec![-7.0; 10], vec![false; 10]);
                percentage
                    .decode(burst.iter(), &mut [Column::default(); 10], &mut values, &mut changed)
                    .unwrap();
                for (control, level) in played.levels.iter().enumerate() {
                    let want = changed[control].then_some(values[control]);
                    assert_eq!(
                        level.map(f32::to_bits),
                        want.map(f32::to_bits),
                        "{placement:?} depth {depth} control {control}"
                    );
                }
            }
        }
    }
}

#[test]
fn notes_and_levels_come_back_from_the_voxels_they_were_written_as() {
    let l = midi(2, 5, Placement::Linear, 33);
    let strengths = [[0.5, 0.0, 1.0, 0.25, 0.75], [0.0; 5]];
    let levels = [
        controls(&[(MidiControl::PitchBendUp, 0.0), (MidiControl::Volume, 1.0)]),
        controls(&[(MidiControl::Sustain, 0.5)]),
    ];
    let (mut notes, mut expressions) = (vec![], vec![]);
    for channel in 0..2u16 {
        notes.extend(
            encode_notes(&l, channel, &strengths[usize::from(channel)])
                .unwrap()
                .iter()
                .map(|p| Voxel::new(p.0, p.1, p.2, p.3)),
        );
        expressions.extend(
            encode_controls(&l, channel, &levels[usize::from(channel)])
                .unwrap()
                .iter()
                .map(|p| Voxel::new(p.0, p.1, p.2, p.3)),
        );
    }
    let mut played = Played::new(&l);
    played.decode(&l, &notes, &expressions);
    for (read, sent) in played.notes.iter().zip(strengths.iter().flatten()) {
        assert!((read - sent).abs() < 1e-6, "{read} against {sent}");
    }
    for (read, sent) in played.levels.iter().zip(levels.iter().flatten()) {
        match (read, sent) {
            (None, None) => {}
            (Some(read), Some(sent)) => assert!((read - sent).abs() <= 1.0 / 32.0, "{read} against {sent}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn midi_buffers_that_are_short_are_named() {
    let l = midi(2, 3, Placement::Linear, 4);
    let none: [Voxel; 0] = [];
    let run = |notes: usize, levels: usize, columns: usize, flags: usize| {
        l.decode(
            none.iter(),
            none.iter(),
            &mut vec![0.0; notes],
            &mut vec![None; levels],
            &mut vec![Column::default(); columns],
            &mut vec![false; flags],
        )
    };
    assert_eq!(run(6, 10, 10, 2), Ok(()));
    assert_eq!(run(5, 10, 10, 2), Err(CoderError::BufferTooSmall { needed: 6 }));
    assert_eq!(run(6, 9, 10, 2), Err(CoderError::BufferTooSmall { needed: 10 }));
    assert_eq!(run(6, 10, 9, 2), Err(CoderError::BufferTooSmall { needed: 10 }));
    assert_eq!(run(6, 10, 10, 1), Err(CoderError::BufferTooSmall { needed: 2 }));
}

//endregion

//region Units

#[test]
fn a_request_gives_the_spectrum_layout_of_each_audio_unit() {
    for unit in [Unit::Sensor(SensorUnit::AudioInput), Unit::Motor(MotorUnit::AudioOutput)] {
        let checked = CorticalUnitSpawnRequest::new(unit)
            .with_channels(channels(3))
            .with_channel_size(0, [33, 7, 1])
            .and_then(|r| r.check())
            .expect("passes");
        let UnitCoder::Areas(coders) = checked.coder().expect("coder") else {
            panic!("areas")
        };
        assert_eq!(coders.len(), 1);
        assert_eq!(coders.get(0), Some(&AreaCoder::Spectrum(spectrum(3, 33, 7))), "{unit:?}");
        // the default is 513 columns of 16 phase steps, and the area is as wide as all channels
        let by_default = CorticalUnitSpawnRequest::new(unit).with_channels(channels(2)).check().expect("passes");
        let area = by_default.areas(0).next().expect("an area");
        assert_eq!(area.size(), [1026, 16, 1]);
        let UnitCoder::Areas(coders) = by_default.coder().expect("coder") else {
            panic!("areas")
        };
        assert_eq!(coders.get(0), Some(&AreaCoder::Spectrum(spectrum(2, 513, 16))), "{unit:?}");
    }
}

#[test]
fn a_request_gives_the_midi_layout_of_each_midi_unit_and_its_scratch_is_that_of_the_larger_area() {
    for unit in [Unit::Sensor(SensorUnit::MidiInput), Unit::Motor(MotorUnit::MidiOutput)] {
        for placement in [Placement::Linear, Placement::Fractional] {
            for n in [1u16, 3] {
                let checked = CorticalUnitSpawnRequest::new(unit)
                    .with_channels(channels(n))
                    .with_placement(placement)
                    .with_channel_size(0, [24, 1, 1])
                    .and_then(|r| r.with_channel_size(1, [5, 1, 77]))
                    .and_then(|r| r.check())
                    .expect("passes");
                let coder = checked.coder().expect("coder");
                assert_eq!(coder, UnitCoder::Midi(midi(n, 24, placement, 77)), "{unit:?} {placement:?} {n}");
                // the notes need no scratch and the controls need one column each: the unit needs the larger
                assert_eq!(coder.scratch_columns(), 5 * usize::from(n), "{unit:?} {n}");
                let areas: Vec<_> = checked.areas(0).collect();
                assert_eq!((areas[0].size(), areas[1].size()), ([24 * u32::from(n), 1, 1], [5 * u32::from(n), 1, 77]));
            }
        }
    }
}

#[test]
fn the_midi_areas_are_named_by_their_unit_title_and_group() {
    for (unit, name) in [
        (Unit::Sensor(SensorUnit::MidiInput), "MIDI Input"),
        (Unit::Motor(MotorUnit::MidiOutput), "MIDI Output"),
    ] {
        let checked = CorticalUnitSpawnRequest::new(unit).with_group(3).check().expect("passes");
        let names: Vec<String> = checked.areas(3).map(|area| area.name().to_string()).collect();
        assert_eq!(names, [format!("{name} (Notes) Unit 3"), format!("{name} (Expression) Unit 3")]);
    }
}

#[test]
fn a_midi_expression_area_that_is_not_five_wide_is_not_asked_for() {
    for width in [0, 1, 4, 6] {
        let request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MidiInput)).with_channel_size(1, [width, 1, 10]);
        assert!(request.and_then(|r| r.check()).is_err(), "width {width}");
    }
}

//endregion
