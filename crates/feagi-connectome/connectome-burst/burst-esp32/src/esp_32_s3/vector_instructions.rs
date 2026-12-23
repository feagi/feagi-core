//! The potential loops for `f32`, and those over spike trains, on the vector unit of the ESP32-S3. The unit loads, stores and compares four values at once,
//! but can't add or multiply floats, so those go through the float registers four at a time.
//!
//! Also has the one other instruction that Rust doesn't use by itself, `nsau`.
//!
//! This is the only file of the engine with `unsafe`. Its safe functions hand each loop potentials that start at a multiple
//! of 16 bytes and a whole number of groups of 4, and leave the rest to the plain loops.
//!
//! What the program around it has to see to:
//! - The vector unit is switched on for the core (`CPENABLE`).
//! - Nothing else on that core uses it, as interrupts don't save its registers.

use super::neuron_block::NeuronMask;
use super::neuron_model_dynamics::InverseOutgoingConnectionCount;
use super::potential_loops::{plain, PotentialLoops};
use core::arch::asm;
use feagi_basis::neurons::CorticalAreaNeuronPotential;

type Potential = CorticalAreaNeuronPotential<f32>;

const GROUP: usize = 4;
/// Below this many neurons it is less work to go through them one by one. Measured on a board with three brains: with 8 or 12
/// nearly all bursts take longer
const FEWEST_NEURONS: u32 = 5;

/// The bit each neuron of a block has in its mask, one group of 4 after another
#[repr(align(16))]
struct Bits([u32; 32]);

static BIT_OF_NEURON: Bits = {
    let mut bits = [0; 32];
    let mut neuron = 0;
    while neuron < bits.len() {
        bits[neuron] = 1 << neuron;
        neuron += 1;
    }
    Bits(bits)
};

/// Begins a hardware loop over `n` groups that ends at the label 2. The chip hangs unless the first instruction in the loop
/// lies within one aligned block of 8 bytes, which Rust's assembler doesn't see to. `loopnez` has 3 bytes, so it is put 5
/// bytes into a block. The padding is jumped over
macro_rules! for_each_group {
    () => {
        "j 9f\n.balign 8\nnop.n\nnop\n9:\nloopnez {n}, 2f"
    };
}

impl PotentialLoops for f32 {
    fn add_to_all(potentials: &mut [Potential], value: Potential) {
        let to_boundary = potentials.as_ptr().align_offset(align_of::<Bits>()).min(potentials.len());
        let (first, rest) = potentials.split_at_mut(to_boundary);
        let (groups, last) = rest.split_at_mut(rest.len() / GROUP * GROUP);
        plain::add_to_all(first, value);
        // SAFETY: `groups` starts at a multiple of 16 bytes, or is empty
        unsafe { add_to_groups(groups.as_mut_ptr().cast(), groups.len() / GROUP, value.dewrap()) };
        plain::add_to_all(last, value);
    }

    fn within(potentials: &[Potential], neurons: NeuronMask, lowest: Potential, highest: Option<Potential>) -> NeuronMask {
        let (lowest, highest) = (lowest.dewrap(), highest.map(CorticalAreaNeuronPotential::dewrap));
        let highest_or_infinity = highest.unwrap_or(f32::INFINITY);
        let groups = groups_worth_it(potentials, neurons);
        // Not `highest < lowest`, as either can be NaN. The bits of floats above 0 are in the same order as the floats
        if groups == 0 || !(lowest > 0.0 && highest_or_infinity >= lowest) {
            return plain::within(potentials, neurons, Potential::new(lowest), highest.map(Potential::new));
        }
        // SAFETY: there are that many groups, and they start at a multiple of 16 bytes
        let in_groups = unsafe { groups_within(potentials.as_ptr().cast(), groups, lowest.to_bits(), highest_or_infinity.to_bits()) };
        let rest = neurons & !NeuronMask::first(groups * GROUP);
        neurons & NeuronMask::from_bits(in_groups) | plain::within(potentials, rest, Potential::new(lowest), highest.map(Potential::new))
    }

    fn clear(potentials: &mut [Potential], neurons: NeuronMask) {
        let groups = groups_worth_it(potentials, neurons);
        if groups > 0 {
            // SAFETY: there are that many groups, and they start at a multiple of 16 bytes
            unsafe { clear_in_groups(potentials.as_mut_ptr().cast(), groups, neurons.bits()) };
        }
        plain::clear(potentials, neurons & !NeuronMask::first(groups * GROUP));
    }

    fn set(potentials: &mut [Potential], neurons: NeuronMask, value: Potential) {
        let groups = groups_worth_it(potentials, neurons);
        if groups > 0 {
            // SAFETY: there are that many groups, and they start at a multiple of 16 bytes
            unsafe { set_in_groups(potentials.as_mut_ptr().cast(), groups, neurons.bits(), value.dewrap()) };
        }
        plain::set(potentials, neurons & !NeuronMask::first(groups * GROUP), value);
    }

    fn take_shares(potentials: &mut [Potential], neurons: NeuronMask, shares: &[InverseOutgoingConnectionCount<f32>]) {
        let groups = groups_worth_it(potentials, neurons).min(shares.len() / GROUP);
        if groups > 0 {
            // SAFETY: both have that many groups, and the potentials start at a multiple of 16 bytes. A share is only a number
            unsafe { take_shares_in_groups(potentials.as_mut_ptr().cast(), shares.as_ptr().cast(), groups, neurons.bits()) };
        }
        plain::take_shares(potentials, neurons & !NeuronMask::first(groups * GROUP), shares);
    }

    fn set_to_shares(potentials: &mut [Potential], neurons: NeuronMask, value: Potential, shares: &[InverseOutgoingConnectionCount<f32>]) {
        let groups = groups_worth_it(potentials, neurons).min(shares.len() / GROUP);
        if groups > 0 {
            // SAFETY: both have that many groups, and the potentials start at a multiple of 16 bytes. A share is only a number
            unsafe {
                set_to_shares_in_groups(
                    potentials.as_mut_ptr().cast(),
                    shares.as_ptr().cast(),
                    groups,
                    neurons.bits(),
                    value.dewrap(),
                )
            };
        }
        plain::set_to_shares(potentials, neurons & !NeuronMask::first(groups * GROUP), value, shares);
    }

    fn scale(potentials: &mut [Potential], neurons: NeuronMask, by: Potential) -> NeuronMask {
        let groups = groups_worth_it(potentials, neurons);
        let mut not_zero = NeuronMask::NONE;
        if groups > 0 {
            // SAFETY: there are that many groups, and they start at a multiple of 16 bytes
            not_zero = NeuronMask::from_bits(unsafe { scale_in_groups(potentials.as_mut_ptr().cast(), groups, neurons.bits(), by.dewrap()) });
        }
        not_zero | plain::scale(potentials, neurons & !NeuronMask::first(groups * GROUP), by)
    }

    fn add_inputs(potentials: &mut [Potential], sums: &mut [Potential], neurons: NeuronMask, takes_negative: bool) {
        let groups = groups_worth_it(potentials, neurons).min(groups_worth_it(sums, neurons));
        if groups > 0 {
            // As whole numbers, the bits of all floats below 0 are below 0, and only those of NaNs are above infinity
            let (above, highest) = if takes_negative {
                (i32::MIN, i32::MAX)
            } else {
                (-1, f32::INFINITY.to_bits() as i32)
            };
            // SAFETY: both have that many groups, which start at a multiple of 16 bytes
            unsafe { add_inputs_in_groups(potentials.as_mut_ptr().cast(), sums.as_mut_ptr().cast(), groups, above, highest) };
        }
        plain::add_inputs(potentials, sums, neurons & !NeuronMask::first(groups * GROUP), takes_negative);
    }
}

/// [`plain`](super::spike_train::plain::add_burst) for the trains before the first multiple of 16 bytes and behind the last group
pub(super) fn add_burst(trains: &mut [u32], fired: NeuronMask) {
    let (first, groups) = groups_of_trains(trains);
    let (before, rest) = trains.split_at_mut(first);
    let (in_groups, behind) = rest.split_at_mut(groups * GROUP);
    super::spike_train::plain::add_burst(before, fired);
    if groups > 0 {
        // SAFETY: there are that many groups, and they start at a multiple of 16 bytes
        unsafe { add_burst_in_groups(in_groups.as_mut_ptr(), groups, fired.bits() >> first) };
    }
    if !behind.is_empty() {
        super::spike_train::plain::add_burst(behind, NeuronMask::from_bits(fired.bits() >> (first + groups * GROUP)));
    }
}

/// As above
pub(super) fn with_fires(trains: &[u32], neurons: NeuronMask, fires: u32) -> NeuronMask {
    let (first, groups) = groups_of_trains(trains);
    if groups == 0 || !has_enough(neurons) {
        return super::spike_train::plain::with_fires(trains, neurons, fires);
    }
    // SAFETY: there are that many groups, and they start at a multiple of 16 bytes
    let in_groups = unsafe { groups_with_fires(trains[first..].as_ptr(), groups, fires) } << first;
    let rest = neurons & (NeuronMask::first(first) | !NeuronMask::first(first + groups * GROUP));
    neurons & NeuronMask::from_bits(in_groups) | super::spike_train::plain::with_fires(trains, rest, fires)
}

/// Of the trains of a block, how many are before the first multiple of 16 bytes, at most 3, and how many groups there are from it
fn groups_of_trains(trains: &[u32]) -> (usize, usize) {
    let trains_of_block = trains.len().min(BIT_OF_NEURON.0.len());
    let first = (trains.as_ptr().addr().wrapping_neg() / size_of::<u32>() % GROUP).min(trains_of_block);
    (first, (trains_of_block - first) / GROUP)
}

/// Where the lowest bit is that is set. `bits` must not be 0
#[inline(always)]
pub(super) fn lowest_bit(bits: u32) -> u32 {
    let zeros_above: u32;
    // SAFETY: reads one register and writes one
    unsafe { asm!("nsau {0}, {1}", out(reg) zeros_above, in(reg) bits & bits.wrapping_neg(), options(pure, nomem, nostack)) };
    31 - zeros_above
}

/// If there are at least [`FEWEST_NEURONS`]. Quicker than `count_ones`, which the chip has no instruction for
fn has_enough(neurons: NeuronMask) -> bool {
    let mut left = neurons.bits();
    for _ in 1..FEWEST_NEURONS {
        left &= left.wrapping_sub(1);
    }
    left != 0
}

/// How many groups of a block to go through at once. 0 if it isn't worth it, or if they don't start at a multiple of 16 bytes
fn groups_worth_it(potentials: &[Potential], neurons: NeuronMask) -> usize {
    let potentials_of_block = &potentials[..potentials.len().min(BIT_OF_NEURON.0.len())];
    if has_enough(neurons) && potentials.as_ptr().cast::<Bits>().is_aligned() {
        potentials_of_block.len() / GROUP
    } else {
        0
    }
}

// Each of the loops below is a function that is never inlined, as the chip has one hardware loop and the compiler may use it
// in the code around

/// # Safety
/// `potentials` is a multiple of 16 bytes, or `groups` is 0. That many groups of 4 can be read and written
#[inline(never)]
unsafe fn add_to_groups(potentials: *mut f32, groups: usize, value: f32) {
    // SAFETY: reads and writes only the groups
    unsafe {
        asm!(
            for_each_group!(),
            "ee.ldf.128.ip f3, f2, f1, f0, {p}, 0",
            "add.s f0, f0, {value}",
            "add.s f1, f1, {value}",
            "add.s f2, f2, {value}",
            "add.s f3, f3, {value}",
            "ee.stf.128.ip f3, f2, f1, f0, {p}, 16",
            "2:",
            n = in(reg) groups, p = inout(reg) potentials => _, value = in(freg) value,
            out("f0") _, out("f1") _, out("f2") _, out("f3") _,
        );
    }
}

/// The bits of those from `lowest` to `highest`, both given as bits of floats above 0. A float below 0 has the bits of a whole
/// number below 0, and those of a NaN above 0 are higher than the bits of infinity
///
/// # Safety
/// `potentials` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read
#[inline(never)]
unsafe fn groups_within(potentials: *const f32, groups: usize, lowest: u32, highest: u32) -> u32 {
    let below_lowest = lowest - 1;
    let (a, b, c, d): (u32, u32, u32, u32);
    // SAFETY: reads only the groups and as many of the bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {below_lowest}",
            "ee.vldbc.32 q2, {highest}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q3, {p}, 16",
            "ee.vld.128.ip q4, {bits}, 16",
            "ee.vcmp.gt.s32 q5, q3, q1",
            "ee.vcmp.gt.s32 q6, q3, q2",
            "ee.notq q6, q6",
            "ee.andq q5, q5, q4",
            "ee.andq q5, q5, q6",
            "ee.orq q0, q0, q5",
            "2:",
            "ee.movi.32.a q0, {a}, 0",
            "ee.movi.32.a q0, {b}, 1",
            "ee.movi.32.a q0, {c}, 2",
            "ee.movi.32.a q0, {d}, 3",
            n = in(reg) groups, p = inout(reg) potentials => _, bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _,
            below_lowest = in(reg) &raw const below_lowest, highest = in(reg) &raw const highest,
            a = lateout(reg) a, b = lateout(reg) b, c = lateout(reg) c, d = lateout(reg) d,
        );
    }
    a | b | c | d
}

/// # Safety
/// `potentials` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read and written
#[inline(never)]
unsafe fn clear_in_groups(potentials: *mut f32, groups: usize, neurons: u32) {
    // SAFETY: reads and writes only the groups, and reads as many of the bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {neurons}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q2, {p}, 0",
            "ee.vld.128.ip q3, {bits}, 16",
            "ee.andq q3, q3, q1",
            "ee.vcmp.eq.s32 q3, q3, q0",
            "ee.andq q2, q2, q3",
            "ee.vst.128.ip q2, {p}, 16",
            "2:",
            n = in(reg) groups, p = inout(reg) potentials => _, bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _,
            neurons = in(reg) &raw const neurons,
        );
    }
}

/// # Safety
/// `potentials` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read and written
#[inline(never)]
unsafe fn set_in_groups(potentials: *mut f32, groups: usize, neurons: u32, value: f32) {
    // SAFETY: reads and writes only the groups, and reads as many of the bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {neurons}",
            "ee.vldbc.32 q4, {value}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q2, {p}, 0",
            "ee.vld.128.ip q3, {bits}, 16",
            "ee.andq q3, q3, q1",
            "ee.vcmp.eq.s32 q3, q3, q0",
            "ee.andq q2, q2, q3",
            "ee.notq q3, q3",
            "ee.andq q3, q3, q4",
            "ee.orq q2, q2, q3",
            "ee.vst.128.ip q2, {p}, 16",
            "2:",
            n = in(reg) groups, p = inout(reg) potentials => _, bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _,
            neurons = in(reg) &raw const neurons, value = in(reg) &raw const value,
        );
    }
}

/// Multiplies all, then puts back the ones that aren't in `neurons`
///
/// # Safety
/// `potentials` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read and written. As many `shares` can be
/// read, which begin at any float
#[inline(never)]
unsafe fn take_shares_in_groups(potentials: *mut f32, shares: *const f32, groups: usize, neurons: u32) {
    // SAFETY: reads and writes only the groups, and reads as many of the shares and bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {neurons}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q2, {p}, 0",
            "ee.ldf.128.ip f3, f2, f1, f0, {p}, 0",
            "lsi f4, {s}, 0",
            "lsi f5, {s}, 4",
            "lsi f6, {s}, 8",
            "lsi f7, {s}, 12",
            "mul.s f0, f0, f4",
            "mul.s f1, f1, f5",
            "mul.s f2, f2, f6",
            "mul.s f3, f3, f7",
            "ee.vld.128.ip q3, {bits}, 16",
            "ee.andq q3, q3, q1",
            "ee.vcmp.eq.s32 q3, q3, q0",
            "ee.stf.128.ip f3, f2, f1, f0, {p}, 0",
            "ee.andq q2, q2, q3",
            "ee.vld.128.ip q4, {p}, 0",
            "ee.notq q3, q3",
            "ee.andq q4, q4, q3",
            "ee.orq q2, q2, q4",
            "ee.vst.128.ip q2, {p}, 16",
            "addi {s}, {s}, 16",
            "2:",
            n = in(reg) groups, p = inout(reg) potentials => _, s = inout(reg) shares => _,
            bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _, neurons = in(reg) &raw const neurons,
            out("f0") _, out("f1") _, out("f2") _, out("f3") _, out("f4") _, out("f5") _, out("f6") _, out("f7") _,
        );
    }
}

/// Sets all to their shares of `value`, then puts back the ones that aren't in `neurons`
///
/// # Safety
/// `potentials` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read and written. As many `shares` can be
/// read, which begin at any float
#[inline(never)]
unsafe fn set_to_shares_in_groups(potentials: *mut f32, shares: *const f32, groups: usize, neurons: u32, value: f32) {
    // SAFETY: reads and writes only the groups, and reads as many of the shares and bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {neurons}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q2, {p}, 0",
            "lsi f0, {s}, 0",
            "lsi f1, {s}, 4",
            "lsi f2, {s}, 8",
            "lsi f3, {s}, 12",
            "mul.s f0, f0, {value}",
            "mul.s f1, f1, {value}",
            "mul.s f2, f2, {value}",
            "mul.s f3, f3, {value}",
            "ee.vld.128.ip q3, {bits}, 16",
            "ee.andq q3, q3, q1",
            "ee.vcmp.eq.s32 q3, q3, q0",
            "ee.stf.128.ip f3, f2, f1, f0, {p}, 0",
            "ee.andq q2, q2, q3",
            "ee.vld.128.ip q4, {p}, 0",
            "ee.notq q3, q3",
            "ee.andq q4, q4, q3",
            "ee.orq q2, q2, q4",
            "ee.vst.128.ip q2, {p}, 16",
            "addi {s}, {s}, 16",
            "2:",
            n = in(reg) groups, p = inout(reg) potentials => _, s = inout(reg) shares => _,
            bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _, neurons = in(reg) &raw const neurons, value = in(freg) value,
            out("f0") _, out("f1") _, out("f2") _, out("f3") _,
        );
    }
}

/// Multiplies all, then puts back the ones that aren't in `neurons`. Gives the bits of those in it that are not 0 after it
///
/// # Safety
/// `potentials` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read and written
#[inline(never)]
unsafe fn scale_in_groups(potentials: *mut f32, groups: usize, neurons: u32, by: f32) -> u32 {
    // -0 counts as 0
    let all_but_the_sign = !(1u32 << 31);
    let (a, b, c, d): (u32, u32, u32, u32);
    // SAFETY: reads and writes only the groups, and reads as many of the bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {neurons}",
            "ee.vldbc.32 q2, {all_but_the_sign}",
            "ee.zero.q q0",
            "ee.zero.q q7",
            for_each_group!(),
            "ee.vld.128.ip q5, {p}, 0",
            "ee.ldf.128.ip f3, f2, f1, f0, {p}, 0",
            "ee.vld.128.ip q4, {bits}, 16",
            "mul.s f0, f0, {by}",
            "mul.s f1, f1, {by}",
            "mul.s f2, f2, {by}",
            "mul.s f3, f3, {by}",
            "ee.andq q4, q4, q1",
            "ee.vcmp.eq.s32 q6, q4, q7",
            "ee.stf.128.ip f3, f2, f1, f0, {p}, 0",
            "ee.andq q5, q5, q6",
            "ee.vld.128.ip q3, {p}, 0",
            "ee.notq q6, q6",
            "ee.andq q3, q3, q6",
            "ee.orq q5, q5, q3",
            "ee.vst.128.ip q5, {p}, 16",
            "ee.andq q3, q3, q2",
            "ee.vcmp.eq.s32 q3, q3, q7",
            "ee.notq q3, q3",
            "ee.andq q3, q3, q4",
            "ee.orq q0, q0, q3",
            "2:",
            "ee.movi.32.a q0, {a}, 0",
            "ee.movi.32.a q0, {b}, 1",
            "ee.movi.32.a q0, {c}, 2",
            "ee.movi.32.a q0, {d}, 3",
            n = in(reg) groups, p = inout(reg) potentials => _, bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _,
            neurons = in(reg) &raw const neurons, all_but_the_sign = in(reg) &raw const all_but_the_sign, by = in(freg) by,
            a = lateout(reg) a, b = lateout(reg) b, c = lateout(reg) c, d = lateout(reg) d,
            out("f0") _, out("f1") _, out("f2") _, out("f3") _,
        );
    }
    a | b | c | d
}

/// Adds each sum whose bits, as a whole number, are above `above` and not above `highest`. Sets all sums to 0
///
/// # Safety
/// Both are multiples of 16 bytes, and that many groups of 4 can be read and written in each
#[inline(never)]
unsafe fn add_inputs_in_groups(potentials: *mut f32, sums: *mut f32, groups: usize, above: i32, highest: i32) {
    // SAFETY: reads and writes only the groups
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {above}",
            "ee.vldbc.32 q2, {highest}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q3, {s}, 0",
            "ee.vcmp.gt.s32 q4, q3, q1",
            "ee.vcmp.gt.s32 q5, q3, q2",
            "ee.notq q5, q5",
            "ee.andq q3, q3, q4",
            "ee.andq q3, q3, q5",
            "ee.vst.128.ip q3, {s}, 0",
            "ee.ldf.128.ip f3, f2, f1, f0, {p}, 0",
            "ee.ldf.128.ip f7, f6, f5, f4, {s}, 0",
            "add.s f0, f0, f4",
            "add.s f1, f1, f5",
            "add.s f2, f2, f6",
            "add.s f3, f3, f7",
            "ee.vst.128.ip q0, {s}, 16",
            "ee.stf.128.ip f3, f2, f1, f0, {p}, 16",
            "2:",
            n = in(reg) groups, p = inout(reg) potentials => _, s = inout(reg) sums => _,
            above = in(reg) &raw const above, highest = in(reg) &raw const highest,
            out("f0") _, out("f1") _, out("f2") _, out("f3") _, out("f4") _, out("f5") _, out("f6") _, out("f7") _,
        );
    }
}

/// Shifts each train by a burst, and sets the new lowest bit of the ones in `fired`
///
/// # Safety
/// `trains` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read and written
#[inline(never)]
unsafe fn add_burst_in_groups(trains: *mut u32, groups: usize, fired: u32) {
    let one = 1u32;
    // SAFETY: reads and writes only the groups, and reads as many of the bits. The shift register belongs to the function that is
    // called, as the calling convention says
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {fired}",
            "ee.vldbc.32 q2, {one}",
            "ssr {shift}",
            for_each_group!(),
            "ee.vld.128.ip q0, {t}, 0",
            "ee.vld.128.ip q3, {bits}, 16",
            "ee.vsl.32 q0, q0",
            "ee.andq q4, q3, q1",
            "ee.vcmp.eq.s32 q4, q4, q3",
            "ee.andq q4, q4, q2",
            "ee.orq q0, q0, q4",
            "ee.vst.128.ip q0, {t}, 16",
            "2:",
            n = in(reg) groups, t = inout(reg) trains => _, bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _,
            fired = in(reg) &raw const fired, one = in(reg) &raw const one, shift = in(reg) one,
        );
    }
}

/// The bits of the trains that have all these fires
///
/// # Safety
/// `trains` is a multiple of 16 bytes, and that many groups of 4, at most 8, can be read
#[inline(never)]
unsafe fn groups_with_fires(trains: *const u32, groups: usize, fires: u32) -> u32 {
    let (a, b, c, d): (u32, u32, u32, u32);
    // SAFETY: reads only the groups and as many of the bits
    unsafe {
        asm!(
            "ee.vldbc.32 q1, {fires}",
            "ee.zero.q q0",
            for_each_group!(),
            "ee.vld.128.ip q2, {t}, 16",
            "ee.vld.128.ip q3, {bits}, 16",
            "ee.andq q2, q2, q1",
            "ee.vcmp.eq.s32 q2, q2, q1",
            "ee.andq q2, q2, q3",
            "ee.orq q0, q0, q2",
            "2:",
            "ee.movi.32.a q0, {a}, 0",
            "ee.movi.32.a q0, {b}, 1",
            "ee.movi.32.a q0, {c}, 2",
            "ee.movi.32.a q0, {d}, 3",
            n = in(reg) groups, t = inout(reg) trains => _, bits = inout(reg) BIT_OF_NEURON.0.as_ptr() => _,
            fires = in(reg) &raw const fires,
            a = lateout(reg) a, b = lateout(reg) b, c = lateout(reg) c, d = lateout(reg) d,
        );
    }
    a | b | c | d
}
