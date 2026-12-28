//! The lasting UUID of an agent, which what a brain keeps for it is found by. Needs no `std` and no heap

use crate::basis::feagi_id::feagi_id;
use crate::basis::feagi_id::feagi_id::FeagiID;

/// Text is not the hyphenated form of a UUID, or all of its bytes are zero
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Not a UUID, or a UUID of zeros only")]
pub struct NotAnAgentUuid;

fn refuse_zeros(bytes: [u8; 16]) -> Result<AgentUuidBytes, NotAnAgentUuid> {
    if bytes == [0; 16] {
        return Err(NotAnAgentUuid);
    }
    Ok(AgentUuidBytes(bytes))
}

feagi_id! {
    /// The UUID of an agent, of any version. `Display` writes plain bytes: for texts and REST use
    /// [`AgentUuidBytes::write_uuid_text`] and [`AgentUuidBytes::from_uuid_text`]
    pub AgentUuidBytes: 16,
    try_from = (NotAnAgentUuid, refuse_zeros),
}

/// How long the text of a UUID with hyphens is
pub const AGENT_UUID_TEXT_LENGTH: usize = 36;

impl AgentUuidBytes {
    /// Writes the usual text with hyphens, in lower case, into the buffer
    pub fn write_uuid_text(self, buffer: &mut [u8; AGENT_UUID_TEXT_LENGTH]) -> &str {
        uuid::Uuid::from_bytes(*self.get_id_bytes()).hyphenated().encode_lower(buffer)
    }

    /// Reads the text with hyphens, in either case. No other way of writing a UUID is taken
    pub fn from_uuid_text(text: &str) -> Result<Self, NotAnAgentUuid> {
        if text.len() != AGENT_UUID_TEXT_LENGTH {
            return Err(NotAnAgentUuid);
        }
        let uuid = uuid::Uuid::try_parse(text).map_err(|_| NotAnAgentUuid)?;
        refuse_zeros(uuid.into_bytes())
    }
}

#[cfg(test)]
pub(crate) fn test_uuid(name: &str) -> AgentUuidBytes {
    let mut bytes = [1; 16];
    bytes.iter_mut().zip(name.bytes()).for_each(|(byte, letter)| *byte = letter);
    AgentUuidBytes::try_from_id_bytes(bytes).expect("not zeros")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";

    fn text_of(uuid: AgentUuidBytes) -> heapless::String<AGENT_UUID_TEXT_LENGTH> {
        heapless::String::try_from(uuid.write_uuid_text(&mut [0; AGENT_UUID_TEXT_LENGTH])).unwrap()
    }

    #[test]
    fn a_uuid_reads_and_writes_its_hyphenated_text() {
        let uuid = AgentUuidBytes::from_uuid_text(TEXT).unwrap();
        assert_eq!(text_of(uuid).as_str(), TEXT);
        assert_eq!(uuid.get_id_bytes()[..4], [0x1b, 0x4e, 0x28, 0xba]);
        assert_eq!(AgentUuidBytes::from_uuid_text("1B4E28BA-2FA1-11D2-883F-0016D3CCA427"), Ok(uuid));
        // Any version, also none that is defined
        let other = AgentUuidBytes::try_from_id_bytes([0xff; 16]).unwrap();
        assert_eq!(AgentUuidBytes::from_uuid_text(&text_of(other)), Ok(other));
    }

    #[test]
    fn zeros_and_other_ways_of_writing_are_no_uuid() {
        assert!(AgentUuidBytes::try_from_id_bytes([0; 16]).is_err());
        assert!(postcard::from_bytes::<AgentUuidBytes>(&[0; 16]).is_err());
        for text in [
            "00000000-0000-0000-0000-000000000000",
            "1b4e28ba2fa111d2883f0016d3cca427",
            "{1b4e28ba-2fa1-11d2-883f-0016d3cca427}",
            "urn:uuid:1b4e28ba-2fa1-11d2-883f-0016d3cca427",
            "1b4e28ba2fa111d2883f0016d3cca4270000",
            "",
        ] {
            assert!(AgentUuidBytes::from_uuid_text(text).is_err(), "{text}");
        }
    }
}
