//! The frames sensor and motor data travel in. All numbers are little endian, and nothing here needs a heap
//!
//! ```text
//! sensor frame, agent to brain          brain frame, brain to agent
//!  0  u8   kind, 0xA1                    0  u8   kind, 0xB1
//!  1  u8   version                       1  u8   version
//!  2  u16  number of areas               2  u8   state
//!  4  u32  session                       3  u8   why a sensor frame was refused
//!  8  u32  sequence number               4  u32  session
//! 12  u32  the brain's time, echoed      8  u32  burst
//! 16       areas                        12  u32  sensor frame number: the newest used,
//!                                                 or with flag 8 the newest that arrived
//! area                                  16  u32  the refused sensor frame
//!  0  u16  number, from registration    20  u32  microseconds between bursts
//!  2  u8   encoding                     24  u16  number of areas
//!  3  u8   age, see below               26  u8   flags: 1 = has the motor values of this burst,
//!  4  u32  number of voxels                        2 = offset 12 holds a used number,
//!  8       voxels: u32 place,                      4 = offsets 3 and 16 are set,
//!          f32 strength                            8 = offset 12 holds an arrived number,
//!                                                 never together with 2
//!                                       27  u8   0
//!                                       28  u32  the brain's time in milliseconds
//!                                       32       areas
//! ```
//!
//! The brain's time is its own monotonic clock and wraps around. A sensor frame echoes the time of the newest brain
//! frame its oldest new value was set after, so the brain knows how old that value is without a shared clock. A brain
//! frame without motor values only says that the brain is there, and what it refused for its age. Unused bytes are 0
//! and not looked at
//!
//! A brain frame has an area once for the voxels of its burst, and once more for each earlier burst it repeats: what a
//! motor channel fired last, if that was shortly before. The Death area is repeated the same way, without voxels. The age
//! says how many bursts ago, 0 for the frame's own. It is 0 in sensor frames
//!
//! The place of a voxel is `x + X * (y + Y * z)` in an area of `X * Y * Z` voxels
//!
//! That is encoding 0. An area of a sensor frame whose strengths are bytes, as of a picture, may also come shorter,
//! where the strength of a voxel is its byte and 0 is no voxel:
//!
//! ```text
//! encoding 2, one byte per voxel            encoding 3, one bit per voxel, then a byte per set bit
//!  4  u32  number of voxels of the area      4  u32  number of values
//!  8       the bytes, by place               8  u32  number of voxels of the area
//!                                           12       a bit per place, lowest first, padded to 4 bytes
//!                                                    the values, by place
//! ```
//!
//! Both end padded to 4 bytes, and padding is not looked at. Encoding number 1 is not used

use core::num::NonZeroU8;
use crate::feagi_io_units::Voxel;

/// Both sides must have the same. The first two bytes of a frame stay as they are in every version
pub const FRAME_VERSION: u8 = 4;

/// Sensor data older than this is refused, or older than [`max_data_age_ms`] says for a slow brain. Both sides must have
/// the same, so another limit needs another version
pub const MAX_DATA_AGE_MS: u32 = 400;

/// A brain sends a frame to each agent at least this often
pub const MAX_TIME_BETWEEN_BRAIN_FRAMES_MS: u32 = 100;

/// Bursts after the brain's own pause in which brain frames still say what arrived, and in which the agent counts it
pub const BURSTS_AFTER_PAUSE: u8 = 3;

/// How old sensor data may be with this time between bursts: three bursts and the time between brain frames for a slow
/// brain, [`MAX_DATA_AGE_MS`] otherwise. 0 for a time that isn't known yet
pub const fn max_data_age_ms(microseconds_between_bursts: u32) -> u32 {
    let slow = MAX_TIME_BETWEEN_BRAIN_FRAMES_MS.saturating_add((microseconds_between_bursts / 1000).saturating_mul(3));
    if slow > MAX_DATA_AGE_MS {
        slow
    } else {
        MAX_DATA_AGE_MS
    }
}

/// If `then` is longer ago than data may be old. A time ahead of `now` counts as too old
pub const fn is_too_old(now_ms: u32, then_ms: u32, microseconds_between_bursts: u32) -> bool {
    now_ms.wrapping_sub(then_ms) > max_data_age_ms(microseconds_between_bursts)
}

/// If `number` comes after `than`. Both wrap around, so it is right as long as they are less than half a round apart
pub fn is_newer(number: u32, than: u32) -> bool {
    let ahead = number.wrapping_sub(than);
    ahead != 0 && ahead < 1 << 31
}

const FLAG_MOTOR_VALUES: u8 = 1;
const FLAG_USED: u8 = 2;
const FLAG_REFUSED: u8 = 4;
/// The sensor frame field holds what arrived, not what was used
const FLAG_RECEIVED: u8 = 8;

const KIND_SENSOR: u8 = 0xA1;
const KIND_BRAIN: u8 = 0xB1;

pub const SENSOR_HEADER_BYTES: usize = 16;
pub const BRAIN_HEADER_BYTES: usize = 32;
pub const AREA_HEADER_BYTES: usize = 8;
pub const VOXEL_BYTES: usize = 8;

/// Each voxel as its place and strength
const ENCODING_PLACE_AND_STRENGTH: u8 = 0;
/// A byte for every voxel of the area
const ENCODING_BYTE_PER_VOXEL: u8 = 2;
/// A bit for every voxel of the area, then a byte for every set one
const ENCODING_BIT_PER_VOXEL: u8 = 3;
/// The values of a shorter encoding, and its bits, end on a multiple of this
const PADDING: usize = 4;

/// The most bytes one area of a brain frame takes, with its repeats: every voxel once, and a header for each age. No
/// more ages than channels, as each channel is in one of them
pub const fn brain_area_bytes(voxels: u32, channels: u16) -> u32 {
    let ages = match channels {
        0 => 1,
        1..=255 => channels as u32,
        _ => u8::MAX as u32 + 1,
    };
    voxels.saturating_mul(VOXEL_BYTES as u32).saturating_add(ages * AREA_HEADER_BYTES as u32)
}

/// How many bytes the areas of a frame take up at most
pub fn areas_bytes(voxels_of_areas: impl Iterator<Item = u64>) -> u64 {
    voxels_of_areas.map(|voxels| AREA_HEADER_BYTES as u64 + voxels * VOXEL_BYTES as u64).sum()
}

/// Why a frame was refused. Nothing in a refused frame is used
#[non_exhaustive]
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("The data frame is incomplete")]
    TooShort = 1,
    #[error("The data frame is too long")]
    TooLong = 2,
    #[error("The data frame is of another kind")]
    WrongKind = 3,
    #[error("The version of the data frame is not supported")]
    WrongVersion = 4,
    #[error("The data frame belongs to an earlier connection of the agent")]
    WrongSession = 5,
    #[error("The data frame came twice, or after a newer one")]
    OldSequence = 6,
    #[error("The data frame contains an area that was not registered")]
    UnknownArea = 7,
    #[error("The data frame contains the same area twice")]
    AreaTwice = 8,
    #[error("The data frame contains an area with an encoding that is not supported")]
    UnknownEncoding = 9,
    #[error("The data frame contains a voxel outside of its area")]
    VoxelOutside = 10,
    #[error("The data frame contains a strength that is not a number")]
    BadStrength = 11,
    #[error("The data frame contains a motor area. Only the brain sends those")]
    WrongDirection = 12,
    #[error("The data frame is too old")]
    TooOld = 13,
    #[error("The data frame was refused for an unknown reason")]
    Unknown = 255,
}

impl FrameError {
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// [`Self::Unknown`] for a code of a newer brain
    pub const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::TooShort,
            2 => Self::TooLong,
            3 => Self::WrongKind,
            4 => Self::WrongVersion,
            5 => Self::WrongSession,
            6 => Self::OldSequence,
            7 => Self::UnknownArea,
            8 => Self::AreaTwice,
            9 => Self::UnknownEncoding,
            10 => Self::VoxelOutside,
            11 => Self::BadStrength,
            12 => Self::WrongDirection,
            13 => Self::TooOld,
            _ => Self::Unknown,
        }
    }
}

/// What the brain says about itself in every frame
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrainState {
    Running = 0,
    /// No bursts run. The registration stays
    Paused = 1,
    /// Another agent registered with the same name. The last frame of this registration
    Replaced = 2,
    /// The last frame of this registration
    Stopping = 3,
    /// The areas of the brain were replaced. The last frame of this registration. The agent may register again at once
    AreasChanged = 4,
    /// The brain stands still for a moment on its own, as for an edit. Nobody asked for it, and it goes on by itself
    Busy = 5,
    /// Of a newer brain
    Unknown = 255,
}

impl BrainState {
    const fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Running,
            1 => Self::Paused,
            2 => Self::Replaced,
            3 => Self::Stopping,
            4 => Self::AreasChanged,
            5 => Self::Busy,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorHeader {
    pub session: u32,
    /// From 1, and 1 more for every frame. Wraps around
    pub sequence: u32,
    /// [`BrainHeader::time_ms`] as it was when the oldest new value of this frame was set
    pub echo_ms: u32,
}

/// What a brain frame says of the agent's sensor frames
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorNote {
    Nothing,
    /// The newest one that was used in this burst or before
    Used(u32),
    /// The newest one that arrived. Only during the brain's own pause and just after it, when nothing is used
    Received(u32),
}

impl SensorNote {
    pub const fn used(self) -> Option<u32> {
        match self {
            Self::Used(sequence) => Some(sequence),
            Self::Nothing | Self::Received(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrainHeader {
    pub state: BrainState,
    pub session: u32,
    /// Only tells bursts apart. Wraps around
    pub burst: u32,
    pub sensor_note: SensorNote,
    /// The last sensor frame that was refused since the last brain frame
    pub refused: Option<(u32, FrameError)>,
    pub microseconds_between_bursts: u32,
    /// Off for a frame that only says that the brain is there
    pub has_motor_values: bool,
    /// The brain's monotonic time. Wraps around
    pub time_ms: u32,
}

//region Voxels

/// Where the voxel of a frame is. None if outside of an area of this size
pub fn place_of([x, y, z]: [u32; 3], [size_x, size_y, size_z]: [u32; 3]) -> Option<u32> {
    if x >= size_x || y >= size_y || z >= size_z {
        return None;
    }
    let place = u64::from(x) + u64::from(size_x) * (u64::from(y) + u64::from(size_y) * u64::from(z));
    u32::try_from(place).ok()
}

/// The reverse of [`place_of`]
pub fn voxel_at(place: u32, size: [u32; 3]) -> Option<[u32; 3]> {
    let [size_x, size_y, size_z] = size;
    let x = place.checked_rem(size_x)?;
    let layer = place.checked_div(size_x)?;
    let y = layer.checked_rem(size_y)?;
    let z = layer.checked_div(size_y)?;
    (z < size_z).then_some([x, y, z])
}

//endregion

//region Writing

/// The buffer has no room left for what was to be written
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("The buffer is too short for the data frame")]
pub struct BufferFull;

/// Writes a frame into a buffer, area after area
pub struct FrameWriter<'a> {
    buffer: &'a mut [u8],
    used: usize,
    number_areas: u16,
    number_areas_at: usize,
    /// Where the number of voxels of the current area is
    number_voxels_at: Option<usize>,
    number_voxels: u32,
}

impl<'a> FrameWriter<'a> {
    pub fn new_sensor(buffer: &'a mut [u8], header: SensorHeader) -> Result<Self, BufferFull> {
        let mut writer = Self::new(buffer, 2);
        writer.write(&[KIND_SENSOR, FRAME_VERSION, 0, 0])?;
        writer.write(&header.session.to_le_bytes())?;
        writer.write(&header.sequence.to_le_bytes())?;
        writer.write(&header.echo_ms.to_le_bytes())?;
        Ok(writer)
    }

    pub fn new_brain(buffer: &'a mut [u8], header: BrainHeader) -> Result<Self, BufferFull> {
        let mut flags = if header.has_motor_values { FLAG_MOTOR_VALUES } else { 0 };
        let (note_flag, noted) = match header.sensor_note {
            SensorNote::Nothing => (0, 0),
            SensorNote::Used(sequence) => (FLAG_USED, sequence),
            SensorNote::Received(sequence) => (FLAG_RECEIVED, sequence),
        };
        flags |= note_flag;
        if header.refused.is_some() {
            flags |= FLAG_REFUSED;
        }
        // Not looked at without their flag
        let (refused_sequence, refused) = header.refused.map_or((0, 0), |(sequence, error)| (sequence, error.code()));
        let mut writer = Self::new(buffer, 24);
        writer.write(&[KIND_BRAIN, FRAME_VERSION, header.state as u8, refused])?;
        for number in [
            header.session,
            header.burst,
            noted,
            refused_sequence,
            header.microseconds_between_bursts,
        ] {
            writer.write(&number.to_le_bytes())?;
        }
        // The number of areas is written by `finish`
        writer.write(&[0, 0, flags, 0])?;
        writer.write(&header.time_ms.to_le_bytes())?;
        Ok(writer)
    }

    fn new(buffer: &'a mut [u8], number_areas_at: usize) -> Self {
        Self {
            buffer,
            used: 0,
            number_areas: 0,
            number_areas_at,
            number_voxels_at: None,
            number_voxels: 0,
        }
    }

    /// The voxels written from now on are of this area
    pub fn start_area(&mut self, number: u16) -> Result<(), BufferFull> {
        self.start_repeated_area(number, 0)
    }

    /// Like [`Self::start_area`], for voxels that fired `age` bursts before the one of a brain frame
    pub fn start_repeated_area(&mut self, number: u16, age: u8) -> Result<(), BufferFull> {
        self.end_area();
        let start = self.used;
        let [low, high] = number.to_le_bytes();
        self.write(&[low, high, ENCODING_PLACE_AND_STRENGTH, age, 0, 0, 0, 0])?;
        self.number_areas = self.number_areas.checked_add(1).ok_or(BufferFull)?;
        self.number_voxels_at = Some(start + 4);
        Ok(())
    }

    /// A whole area of a sensor frame whose strengths are bytes, in the shortest encoding. `value_at` is asked about
    /// every voxel twice and the second answer counts. After an error nothing of the area stays in the frame
    pub fn byte_area(
        &mut self,
        number: u16,
        size: [u32; 3],
        mut value_at: impl FnMut([u32; 3]) -> Option<NonZeroU8>,
    ) -> Result<(), BufferFull> {
        self.end_area();
        let [size_x, size_y, size_z] = size;
        let places = size_x.checked_mul(size_y).and_then(|layer| layer.checked_mul(size_z)).ok_or(BufferFull)?;
        let every_voxel = move || (0..size_z).flat_map(move |z| (0..size_y).flat_map(move |y| (0..size_x).map(move |x| [x, y, z])));
        let values = every_voxel().filter(|voxel| value_at(*voxel).is_some()).count();

        let padded = |bytes: usize| bytes.checked_next_multiple_of(PADDING).ok_or(BufferFull);
        let listed = values.checked_mul(VOXEL_BYTES).ok_or(BufferFull)?;
        let byte_each = padded(places as usize)?;
        let bit_each = 4 + padded(places.div_ceil(8) as usize)? + padded(values)?;

        let (start, number_areas) = (self.used, self.number_areas);
        let written = if listed <= byte_each && listed <= bit_each {
            self.start_area(number).and_then(|()| {
                for (place, voxel) in (0..places).zip(every_voxel()) {
                    if let Some(value) = value_at(voxel) {
                        self.write_voxel(place, f32::from(value.get()))?;
                    }
                }
                self.end_area();
                Ok(())
            })
        } else if byte_each <= bit_each {
            self.byte_per_voxel(number, places, every_voxel().map(value_at))
        } else {
            self.bit_per_voxel(number, places, every_voxel().map(value_at))
        };
        if written.is_err() {
            (self.used, self.number_areas, self.number_voxels_at, self.number_voxels) = (start, number_areas, None, 0);
        }
        written
    }

    fn byte_per_voxel(&mut self, number: u16, places: u32, values: impl Iterator<Item = Option<NonZeroU8>>) -> Result<(), BufferFull> {
        self.shorter_area(number, ENCODING_BYTE_PER_VOXEL, places)?;
        for value in values {
            self.write(&[value.map_or(0, NonZeroU8::get)])?;
        }
        self.pad()
    }

    fn bit_per_voxel(&mut self, number: u16, places: u32, values: impl Iterator<Item = Option<NonZeroU8>>) -> Result<(), BufferFull> {
        let count_at = self.used + 4;
        self.shorter_area(number, ENCODING_BIT_PER_VOXEL, 0)?;
        self.write(&places.to_le_bytes())?;
        let bits = self.used;
        let bytes_of_bits = (places.div_ceil(8) as usize).checked_next_multiple_of(PADDING).ok_or(BufferFull)?;
        let end = bits.checked_add(bytes_of_bits).ok_or(BufferFull)?;
        self.buffer.get_mut(bits..end).ok_or(BufferFull)?.fill(0);
        self.used = end;
        let mut count = 0u32;
        for (place, value) in (0..places).zip(values) {
            if let Some(value) = value {
                self.write(&[value.get()])?;
                self.buffer[bits + place as usize / 8] |= 1 << (place % 8);
                count += 1;
            }
        }
        self.buffer[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
        self.pad()
    }

    fn shorter_area(&mut self, number: u16, encoding: u8, count: u32) -> Result<(), BufferFull> {
        let [low, high] = number.to_le_bytes();
        let [a, b, c, d] = count.to_le_bytes();
        self.write(&[low, high, encoding, 0, a, b, c, d])?;
        self.number_areas = self.number_areas.checked_add(1).ok_or(BufferFull)?;
        Ok(())
    }

    /// Areas start and end on a multiple of [`PADDING`], so the bytes written since the start of one tell what is missing
    fn pad(&mut self) -> Result<(), BufferFull> {
        let zeros = [0; PADDING];
        self.write(&zeros[..self.used.next_multiple_of(PADDING) - self.used])
    }

    /// Does nothing before the first area is started, and after an area of [`Self::byte_area`]
    pub fn write_voxel(&mut self, place: u32, strength: f32) -> Result<(), BufferFull> {
        if self.number_voxels_at.is_some() {
            let [a, b, c, d] = place.to_le_bytes();
            let [e, f, g, h] = strength.to_le_bytes();
            self.write(&[a, b, c, d, e, f, g, h])?;
            self.number_voxels += 1;
        }
        Ok(())
    }

    /// Gives the frame
    pub fn finish(mut self) -> &'a [u8] {
        self.end_area();
        let number_areas = self.number_areas.to_le_bytes();
        self.buffer[self.number_areas_at..self.number_areas_at + 2].copy_from_slice(&number_areas);
        &self.buffer[..self.used]
    }

    fn end_area(&mut self) {
        if let Some(at) = self.number_voxels_at.take() {
            self.buffer[at..at + 4].copy_from_slice(&self.number_voxels.to_le_bytes());
            self.number_voxels = 0;
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), BufferFull> {
        let end = self.used + bytes.len();
        self.buffer.get_mut(self.used..end).ok_or(BufferFull)?.copy_from_slice(bytes);
        self.used = end;
        Ok(())
    }
}

//endregion

//region Reading

/// Areas of a registration, by their numbers in the frames
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AreaSet(u128);

impl AreaSet {
    /// One more than the highest number it takes
    pub const NUMBERS: u16 = 128;

    /// A number from [`Self::NUMBERS`] up is not taken
    pub fn insert(&mut self, number: u16) {
        self.0 |= 1_u128.checked_shl(number.into()).unwrap_or(0);
    }

    pub fn contains(self, number: u16) -> bool {
        1_u128.checked_shl(number.into()).is_some_and(|bit| self.0 & bit != 0)
    }
}

/// The areas of a frame whose lengths and encodings are right. Anything else about them is not checked yet. Of a brain
/// frame only those of its own burst, unless [`Self::up_to_age`] says otherwise
#[derive(Debug, Clone)]
pub struct FrameAreas<'a> {
    bytes: &'a [u8],
    left_out: AreaSet,
    youngest: u8,
    oldest: u8,
}

impl<'a> FrameAreas<'a> {
    /// The same without these areas
    pub fn without(mut self, left_out: AreaSet) -> Self {
        self.left_out = left_out;
        self
    }

    /// Also the repeats of bursts up to `oldest` bursts ago. Apply them oldest first, see [`Self::ages`]
    pub fn up_to_age(mut self, oldest: u8) -> Self {
        (self.youngest, self.oldest) = (0, oldest);
        self
    }

    /// Only those of one age
    pub fn of_age(mut self, age: u8) -> Self {
        (self.youngest, self.oldest) = (age, age);
        self
    }

    /// The ages to read one after the other: those of the areas, oldest first, and always 0 at the end
    pub fn ages(&self) -> impl Iterator<Item = u8> + 'a {
        let areas = self.clone();
        let next_below = move |below: u16| areas.clone().map(|area| area.age).filter(|age| u16::from(*age) < below).max().unwrap_or(0);
        let oldest = next_below(u16::from(u8::MAX) + 1);
        core::iter::successors(Some(oldest), move |&age| (age > 0).then(|| next_below(u16::from(age))))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FrameArea<'a> {
    pub number: u16,
    /// How many bursts before the frame's own these fired
    pub age: u8,
    /// Of an area of a shorter encoding
    places: Option<u32>,
    /// Encoding 0
    listed: &'a [u8],
    /// Encoding 2, a byte per voxel
    every: &'a [u8],
    /// Encoding 3
    bits: &'a [u8],
    values: &'a [u8],
}

impl<'a> FrameArea<'a> {
    pub fn number_voxels(&self) -> usize {
        self.voxels().count()
    }

    /// How many voxels the area has, as the frame says it. Only an area of a shorter encoding says it
    pub const fn places(&self) -> Option<u32> {
        self.places
    }

    /// The places and strengths
    pub fn voxels(&self) -> impl Iterator<Item = (u32, f32)> + Clone + 'a {
        let listed = self
            .listed
            .as_chunks::<VOXEL_BYTES>()
            .0
            .iter()
            .map(|&[a, b, c, d, e, f, g, h]| (u32::from_le_bytes([a, b, c, d]), f32::from_le_bytes([e, f, g, h])));
        let every = (0u32..).zip(self.every).map(|(place, &value)| (place, value));
        let set = (0u32..)
            .step_by(8)
            .zip(self.bits)
            .flat_map(|(first, &byte)| (0..8).filter(move |bit| byte & (1 << bit) != 0).map(move |bit| first + bit))
            .zip(self.values.iter().copied());
        // Only one of the three has anything. A byte of 0 is no voxel
        let bytes = every.chain(set).filter(|(_, value)| *value != 0).map(|(place, value)| (place, f32::from(value)));
        listed.chain(bytes)
    }

    /// As the decoders take them. Those outside of an area of this size are left out
    pub fn voxels_in(&self, size: [u32; 3]) -> impl Iterator<Item = Voxel> + Clone + 'a {
        self.voxels()
            .filter_map(move |(place, strength)| voxel_at(place, size).map(|[x, y, z]| Voxel::new(x, y, z, strength)))
    }
}

impl<'a> Iterator for FrameAreas<'a> {
    type Item = FrameArea<'a>;

    fn next(&mut self) -> Option<FrameArea<'a>> {
        loop {
            // Checked before, so the only error is the end
            let (area, rest) = split_area(self.bytes).ok()?;
            self.bytes = rest;
            if !self.left_out.contains(area.number) && (self.youngest..=self.oldest).contains(&area.age) {
                return Some(area);
            }
        }
    }
}

pub fn read_sensor_frame(bytes: &[u8]) -> Result<(SensorHeader, FrameAreas<'_>), FrameError> {
    check_start(bytes, KIND_SENSOR)?;
    let header = bytes.first_chunk::<SENSOR_HEADER_BYTES>().ok_or(FrameError::TooShort)?;
    // Every area of a sensor frame counts, whatever its age byte says
    let areas = check_areas(&bytes[SENSOR_HEADER_BYTES..], u16::from_le_bytes([header[2], header[3]]))?.up_to_age(u8::MAX);
    Ok((
        SensorHeader {
            session: u32_at(header, 4),
            sequence: u32_at(header, 8),
            echo_ms: u32_at(header, 12),
        },
        areas,
    ))
}

pub fn read_brain_frame(bytes: &[u8]) -> Result<(BrainHeader, FrameAreas<'_>), FrameError> {
    check_start(bytes, KIND_BRAIN)?;
    let header = bytes.first_chunk::<BRAIN_HEADER_BYTES>().ok_or(FrameError::TooShort)?;
    let areas = check_areas(&bytes[BRAIN_HEADER_BYTES..], u16::from_le_bytes([header[24], header[25]]))?;
    // The brain sends no shorter encoding, and none with repeats
    if areas.clone().up_to_age(u8::MAX).any(|area| area.places.is_some()) {
        return Err(FrameError::UnknownEncoding);
    }
    let header = BrainHeader {
        state: BrainState::from_byte(header[2]),
        session: u32_at(header, 4),
        burst: u32_at(header, 8),
        sensor_note: match header[26] & (FLAG_USED | FLAG_RECEIVED) {
            0 => SensorNote::Nothing,
            FLAG_USED => SensorNote::Used(u32_at(header, 12)),
            FLAG_RECEIVED => SensorNote::Received(u32_at(header, 12)),
            _ => return Err(FrameError::WrongKind),
        },
        refused: (header[26] & FLAG_REFUSED != 0).then(|| (u32_at(header, 16), FrameError::from_code(header[3]))),
        microseconds_between_bursts: u32_at(header, 20),
        has_motor_values: header[26] & FLAG_MOTOR_VALUES != 0,
        time_ms: u32_at(header, 28),
    };
    Ok((header, areas))
}

/// The header a refused sensor frame claims to have, to say which one it was
pub fn claimed_sequence(bytes: &[u8]) -> u32 {
    bytes.first_chunk::<SENSOR_HEADER_BYTES>().map_or(0, |header| u32_at(header, 8))
}

fn u32_at<const N: usize>(bytes: &[u8; N], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn check_start(bytes: &[u8], kind: u8) -> Result<(), FrameError> {
    let [found_kind, version] = bytes.first_chunk::<2>().ok_or(FrameError::TooShort)?;
    if *found_kind != kind {
        return Err(FrameError::WrongKind);
    }
    if *version != FRAME_VERSION {
        return Err(FrameError::WrongVersion);
    }
    Ok(())
}

fn check_areas(bytes: &[u8], number_areas: u16) -> Result<FrameAreas<'_>, FrameError> {
    let mut rest = bytes;
    for _ in 0..number_areas {
        (_, rest) = split_area(rest)?;
    }
    if !rest.is_empty() {
        return Err(FrameError::TooLong);
    }
    Ok(FrameAreas { bytes, left_out: AreaSet::default(), youngest: 0, oldest: 0 })
}

fn split_area(bytes: &[u8]) -> Result<(FrameArea<'_>, &[u8]), FrameError> {
    let (header, rest) = bytes.split_first_chunk::<AREA_HEADER_BYTES>().ok_or(FrameError::TooShort)?;
    let count = u32_at(header, 4) as usize;
    let mut area = FrameArea {
        number: u16::from_le_bytes([header[0], header[1]]),
        age: header[3],
        places: None,
        listed: &[],
        every: &[],
        bits: &[],
        values: &[],
    };
    let rest = match header[2] {
        ENCODING_PLACE_AND_STRENGTH => {
            let number_bytes = count.checked_mul(VOXEL_BYTES).ok_or(FrameError::TooShort)?;
            let (listed, rest) = rest.split_at_checked(number_bytes).ok_or(FrameError::TooShort)?;
            area.listed = listed;
            rest
        }
        ENCODING_BYTE_PER_VOXEL => {
            area.places = Some(u32_at(header, 4));
            let (every, rest) = split_padded(rest, count)?;
            area.every = every;
            rest
        }
        ENCODING_BIT_PER_VOXEL => {
            let (places, rest) = rest.split_first_chunk::<4>().ok_or(FrameError::TooShort)?;
            let places = u32::from_le_bytes(*places);
            area.places = Some(places);
            let (bits, rest) = split_padded(rest, places.div_ceil(8) as usize)?;
            if places % 8 != 0 && bits.last().is_some_and(|last| last >> (places % 8) != 0) {
                return Err(FrameError::VoxelOutside);
            }
            if bits.iter().map(|byte| byte.count_ones() as usize).sum::<usize>() != count {
                return Err(FrameError::TooShort);
            }
            let (values, rest) = split_padded(rest, count)?;
            (area.bits, area.values) = (bits, values);
            rest
        }
        _ => return Err(FrameError::UnknownEncoding),
    };
    Ok((area, rest))
}

/// `number` bytes, and what follows their padding
fn split_padded(bytes: &[u8], number: usize) -> Result<(&[u8], &[u8]), FrameError> {
    let padded = number.checked_next_multiple_of(PADDING).ok_or(FrameError::TooShort)?;
    let (of_area, rest) = bytes.split_at_checked(padded).ok_or(FrameError::TooShort)?;
    Ok((&of_area[..number], rest))
}

//endregion
