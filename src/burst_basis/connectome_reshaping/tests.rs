use super::*;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;

#[test]
fn keeps_learned_forms_read_outs_never_pause_bursting() {
    type F = FeagiIndexQuantizationStandard;
    let area = ConnectomeReshapeStepCorticalAreaReadOut::<F> { areas: Vec::new() };
    let bundle = ConnectomeReshapeStepAxonBundleReadOut::<F> { ranges: Vec::new() };
    assert!(!ConnectomeEditEnum::<F>::from(area).pauses_bursting());
    assert!(!ConnectomeEditEnum::<F>::from(bundle).pauses_bursting());
}
