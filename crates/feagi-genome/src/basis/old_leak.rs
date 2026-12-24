//! The words and defaults of the old core's `rate_modulated_leak` block, used by its bridges

// The self regulating leak of an old area: the words the old core takes, and what it uses for a
// setting that is not given
pub const OLD_LEAK_ONE_SIDED: &str = "one_sided";
pub const OLD_LEAK_UNREGULATED: &str = "unregulated";
pub const OLD_LEAK_AREA: &str = "area";
pub const OLD_LEAK_PER_NEURON: &str = "per_neuron";
pub const OLD_LEAK_PROPORTIONAL: &str = "proportional";
pub const OLD_LEAK_COUNTER: &str = "counter";
pub const OLD_LEAK_COEFFICIENT: &str = "coefficient";
pub const OLD_LEAK_CURRENT: &str = "current";
pub const OLD_LEAK_TARGET_RATE: f32 = 0.1;
pub const OLD_LEAK_RATE_TAU: f32 = 50.0;
pub const OLD_LEAK_GAIN: f32 = 0.2;
pub const OLD_LEAK_MIN: f32 = 0.02;
pub const OLD_LEAK_MAX: f32 = 0.5;
pub const OLD_LEAK_UPDATE_EVERY: u32 = 1;
pub const OLD_LEAK_ARM_BURSTS: u32 = 500;
pub const OLD_LEAK_MIN_TARGET_RATE: f32 = 0.001;
pub const OLD_LEAK_LEVELS: u32 = 2;
pub const OLD_LEAK_COUNTER_TIMEOUT: u32 = 1;
