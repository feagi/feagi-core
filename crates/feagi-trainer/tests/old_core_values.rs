//! The encoders, decoders and the audio score give the same values as in the old core, bit by bit.
//!
//! `old_core_values/values.json` was written by the old core from the inputs of
//! `old_core_values/cases.rs`.

#[path = "old_core_values/cases.rs"]
mod cases;

use cases::{
    motor_cases, sample_cases, spectral_cases, tick_cases, AreaValues, MotorCase, MotorDecoder,
    PredictionValues, RecordedValues, SampleEncoder,
};
use feagi_io_units::{MotorUnit, SensorUnit, Unit, Voxel};
use feagi_trainer::binding::{
    AreaPlace, ClassDecoder, ContinuousDecodeScheme, ContinuousMotorDecoder, DecoderPlugin,
    EncoderPlugin, ImageFrameEncoder, MiscClassDecoder, MiscStreamEncoder, PopulationEncoder,
    SegmentationMaskDecoder, SlotDecoder, TickEncoder, VoxelFrame,
};
use feagi_trainer::contracts::prediction_record::TypedPrediction;
use feagi_trainer::metrics::score_spectral_sequence;

fn recorded() -> RecordedValues {
    serde_json::from_str(include_str!("old_core_values/values.json")).unwrap()
}

fn name(place: &AreaPlace) -> String {
    let unit = match place.unit {
        Unit::Sensor(SensorUnit::MiscInput) => "misc",
        Unit::Sensor(SensorUnit::SimpleVision) => "simple vision",
        Unit::Sensor(SensorUnit::SegmentedVision) => "segmented vision",
        Unit::Sensor(SensorUnit::ObjectSegmentationInput) => "object segmentation",
        _ => panic!("no encoder writes {place:?}"),
    };
    format!("{unit} {} {}", place.group, place.area)
}

fn areas(frame: &VoxelFrame) -> Vec<AreaValues> {
    let mut areas: Vec<_> = frame
        .areas()
        .map(|(place, voxels)| AreaValues {
            area: name(place),
            voxels: voxels
                .iter()
                .map(|voxel| {
                    let [x, y, z] = voxel.xyz();
                    [x, y, z, voxel.strength_value().to_bits()]
                })
                .collect(),
        })
        .collect();
    areas.sort_by(|a, b| a.area.cmp(&b.area));
    areas
}

fn prediction_values(prediction: TypedPrediction) -> PredictionValues {
    match prediction {
        TypedPrediction::Class { scores, .. } | TypedPrediction::Vector(scores) => {
            PredictionValues {
                score_bits: scores.iter().map(|score| score.to_bits()).collect(),
                labels: Vec::new(),
            }
        }
        TypedPrediction::SegmentationMask { labels, .. } => PredictionValues {
            score_bits: Vec::new(),
            labels,
        },
        other => panic!("no decoder gives {other:?}"),
    }
}

fn decode(case: &MotorCase) -> Vec<TypedPrediction> {
    let unit = match case.decoder {
        MotorDecoder::MiscClass => MotorUnit::MiscOutput,
        MotorDecoder::SegmentationMask => MotorUnit::ObjectSegmentationOutput,
        MotorDecoder::Class | MotorDecoder::ContinuousSingle | MotorDecoder::ContinuousPair => {
            MotorUnit::CountOutput
        }
    };
    let voxels = case
        .voxels
        .iter()
        .map(|(x, y, z, strength)| Voxel::new(*x, *y, *z, *strength))
        .collect();
    let mut motor = VoxelFrame::new();
    motor.insert(AreaPlace::first_of(Unit::Motor(unit), 0), voxels);

    let continuous = |scheme, dims| ContinuousMotorDecoder::new(scheme, dims).unwrap();
    let profile = &case.profile;
    let decoded = match case.decoder {
        MotorDecoder::Class => ClassDecoder::new().decode(motor, profile),
        MotorDecoder::ContinuousSingle => {
            continuous(ContinuousDecodeScheme::BipolarSingleChannel, 4).decode(motor, profile)
        }
        MotorDecoder::ContinuousPair => {
            continuous(ContinuousDecodeScheme::BipolarOpposingPair, 2).decode(motor, profile)
        }
        MotorDecoder::SegmentationMask => SegmentationMaskDecoder::new().decode(motor, profile),
        MotorDecoder::MiscClass => {
            return MiscClassDecoder::new()
                .decode_slots(motor, profile, case.slots)
                .unwrap()
        }
    };
    vec![decoded.unwrap()]
}

#[test]
fn encoders_write_the_same_voxels() {
    let recorded = recorded().frames;
    let mut compared = 0;
    for case in sample_cases() {
        let frame = match case.encoder {
            SampleEncoder::Population => {
                PopulationEncoder::new().encode(&case.sample, &case.profile)
            }
            SampleEncoder::Image => ImageFrameEncoder::new().encode(&case.sample, &case.profile),
        };
        assert_eq!(
            areas(&frame.unwrap()),
            recorded[&case.name],
            "{}",
            case.name
        );
        compared += 1;
    }
    for case in tick_cases() {
        let frame = MiscStreamEncoder::new()
            .encode_tick(
                &case.amplitudes,
                &case.classes,
                &case.profile,
                case.class_count,
            )
            .unwrap();
        assert_eq!(areas(&frame), recorded[case.name], "{}", case.name);
        compared += 1;
    }
    assert_eq!(compared, recorded.len());
}

#[test]
fn decoders_give_the_same_scores() {
    let recorded = recorded().predictions;
    let cases = motor_cases();
    assert_eq!(cases.len(), recorded.len());
    for case in cases {
        let decoded: Vec<_> = decode(&case).into_iter().map(prediction_values).collect();
        assert_eq!(decoded, recorded[case.name], "{}", case.name);
    }
}

#[test]
fn the_audio_score_is_the_same() {
    let recorded = recorded().spectral;
    let cases = spectral_cases();
    assert_eq!(cases.len(), recorded.len());
    for case in cases {
        let score =
            score_spectral_sequence(&case.config, &case.target, &case.attempt, true).unwrap();
        let bits = [score.score, score.distance, score.silence_distance].map(f64::to_bits);
        assert_eq!(bits, recorded[case.name], "{}", case.name);
    }
}
