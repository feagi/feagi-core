use super::*;
use connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

#[test]
fn keeps_learned_forms_read_outs_never_pause_bursting() {
    type F = FeagiIndexQuantizationStandard;
    let area = ConnectomeReshapeStepCorticalAreaReadOut::<F> { areas: Vec::new() };
    let bundle = ConnectomeReshapeStepAxonBundleReadOut::<F> {
        bundles: Vec::new(),
        first: AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(0),
    };
    assert!(!ConnectomeEditEnum::<F>::from(area).pauses_bursting());
    assert!(!ConnectomeEditEnum::<F>::from(bundle).pauses_bursting());
}
