//! What each motor channel fired last, for the brain frames of the bursts that follow: an agent that didn't get the
//! frame of the firing hears of it from a later one. The age and window rule also serves the Death area

use core::num::NonZeroU32;
use std::collections::BTreeMap;

/// What of the values of a motor area goes into later frames
#[derive(Debug, Clone, Copy)]
pub(super) enum Repeat<Area> {
    Never,
    /// The last firing of each channel. A channel takes this many columns
    Values { channel_width: NonZeroU32 },
    /// Moves, which are never given twice. One ends what is kept of the same channel in the area of the positions
    Steps { channel_width: NonZeroU32, positions: Area },
}

/// What a channel fired in the last burst it fired in
pub(super) struct Firing {
    burst: u32,
    at_ms: u32,
    /// Places and strengths
    voxels: Vec<(u32, f32)>,
}

/// The areas, and in each the channels by their numbers
pub(super) struct KeptMotors<Area> {
    areas: Vec<(Area, BTreeMap<u32, Firing>)>,
}

impl<Area> Default for KeptMotors<Area> {
    fn default() -> Self {
        Self { areas: Vec::new() }
    }
}

impl<Area: Copy + PartialEq> KeptMotors<Area> {
    pub(super) fn clear(&mut self) {
        self.areas.clear();
    }

    /// One voxel of a burst. The first one of a channel takes the place of what it fired before
    pub(super) fn keep(&mut self, area: Area, channel: u32, burst: u32, at_ms: u32, voxel: (u32, f32)) {
        let index = self.areas.iter().position(|(of, _)| *of == area).unwrap_or_else(|| {
            self.areas.push((area, BTreeMap::new()));
            self.areas.len() - 1
        });
        let new = || Firing { burst, at_ms, voxels: Vec::new() };
        let firing = self.areas[index].1.entry(channel).or_insert_with(new);
        if firing.burst != burst {
            (firing.burst, firing.at_ms) = (burst, at_ms);
            firing.voxels.clear();
        }
        firing.voxels.push(voxel);
    }

    /// Forgets what a channel fired before `burst`
    pub(super) fn end_before(&mut self, area: Area, channel: u32, burst: u32) {
        if let Some((_, channels)) = self.areas.iter_mut().find(|(of, _)| *of == area) {
            if channels.get(&channel).is_some_and(|firing| firing.burst != burst) {
                channels.remove(&channel);
            }
        }
    }

    /// Ages are one byte in a frame, so what is older is dropped
    pub(super) fn drop_old(&mut self, burst: u32) {
        for (_, channels) in &mut self.areas {
            channels.retain(|_, firing| u8::try_from(burst.wrapping_sub(firing.burst)).is_ok());
        }
    }

    /// The age and voxels of each channel of an area that fired before `burst`, at most `window_ms` ago
    pub(super) fn repeats(&self, area: Area, burst: u32, now_ms: u32, window_ms: u32) -> impl Iterator<Item = (u8, &[(u32, f32)])> {
        let channels = self.areas.iter().filter(move |(of, _)| *of == area).flat_map(|(_, channels)| channels.values());
        channels.filter_map(move |firing| {
            let age = repeat_age(firing.burst, firing.at_ms, burst, now_ms, window_ms)?;
            Some((age, firing.voxels.as_slice()))
        })
    }
}

/// The age under which a frame of `burst` repeats what fired in the burst `fired_in`: more than none, at most what a byte
/// holds, and only until `window_ms` after `at_ms`
pub(super) fn repeat_age(fired_in: u32, at_ms: u32, burst: u32, now_ms: u32, window_ms: u32) -> Option<u8> {
    let age = u8::try_from(burst.wrapping_sub(fired_in)).ok().filter(|age| *age > 0)?;
    (now_ms.wrapping_sub(at_ms) <= window_ms).then_some(age)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ages(kept: &KeptMotors<u8>, burst: u32, now_ms: u32) -> Vec<u8> {
        kept.repeats(1, burst, now_ms, 500).map(|(age, _)| age).collect()
    }

    #[test]
    fn a_firing_is_repeated_for_the_window_and_for_255_bursts_at_most() {
        // Over the wrap of the bursts and of the clock
        let (burst, at) = (u32::MAX - 1, u32::MAX - 10);
        let mut kept = KeptMotors::default();
        kept.keep(1u8, 0, burst, at, (0, 1.0));
        assert_eq!(ages(&kept, burst, at), Vec::<u8>::new(), "that is the burst's own frame");
        assert_eq!(ages(&kept, burst.wrapping_add(255), at.wrapping_add(500)), [255]);
        assert_eq!(ages(&kept, burst.wrapping_add(256), at), Vec::<u8>::new(), "dropped, not said to be younger");
        assert_eq!(ages(&kept, burst.wrapping_add(1), at.wrapping_add(501)), Vec::<u8>::new());
        kept.drop_old(burst.wrapping_add(256));
        assert_eq!(ages(&kept, burst.wrapping_add(1), at), Vec::<u8>::new());
    }

    #[test]
    fn a_channel_keeps_its_last_firing_and_a_later_step_ends_it() {
        let mut kept = KeptMotors::default();
        kept.keep(1u8, 0, 1, 0, (0, 1.0));
        kept.keep(1u8, 1, 1, 0, (1, 1.0));
        kept.keep(1u8, 0, 2, 0, (2, 1.0));
        kept.keep(1u8, 0, 2, 0, (3, 1.0));
        let found: Vec<_> = kept.repeats(1, 3, 0, 500).map(|(age, voxels)| (age, voxels.len())).collect();
        assert_eq!(found, [(1, 2), (2, 1)]);
        // A step of the same burst does not end what fired with it
        kept.end_before(1, 0, 2);
        assert_eq!(ages(&kept, 3, 0), [1, 2]);
        kept.end_before(1, 0, 3);
        assert_eq!(ages(&kept, 3, 0), [2]);
    }
}
