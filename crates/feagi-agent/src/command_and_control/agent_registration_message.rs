use crate::FeagiAgentError;
use crate::{AgentCapabilities, AgentDescriptor, AuthToken, FeagiApiVersion};
use feagi_io::traits_and_enums::shared::{
    TransportProtocolEndpoint, TransportProtocolImplementation,
};
use feagi_io::AgentID;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRegistrationMessage {
    ClientRequestRegistration(RegistrationRequest),
    ServerRespondsRegistration(RegistrationResponse),
    /// Client-initiated request to tear down an active registration/session.
    ///
    /// This supports voluntary deregistration (graceful disconnect) where the
    /// client explicitly asks FEAGI to release all associated resources.
    ClientRequestDeregistration(DeregistrationRequest),
    /// Server response to a deregistration request.
    ///
    /// The server responds with either `Success` (resources released) or
    /// `NotRegistered` if the session was already absent.
    ServerRespondsDeregistration(DeregistrationResponse),
}

//region Registration Request

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegistrationRequest {
    agent_descriptor: AgentDescriptor,
    auth_token: AuthToken,
    requested_capabilities: Vec<AgentCapabilities>,
    connection_protocol: TransportProtocolImplementation,
    api_version: FeagiApiVersion,
    /// Permanent agent identity (UUIDv7), created and kept by the agent side. Absent for
    /// legacy agents, which are identified by descriptor only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_uuid: Option<Uuid>,
    /// Optional protocol features the client understands (see [`Self::IO_INDEX_ASSIGNMENT`]).
    /// Absent from older clients; an older server ignores the unknown field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    protocol_features: Vec<String>,
}

impl RegistrationRequest {
    /// Feature: the client decodes `ConfigurationAccepted` / `ConfigurationRefused` and
    /// accepts the unit indexes FEAGI assigns to its IO areas.
    pub const IO_INDEX_ASSIGNMENT: &'static str = "io_index_assignment";

    /// No request should be bigger than this many bytes. If so, assume something malicious is going on
    pub const MAX_REQUEST_SIZE: usize = 1024;

    /// Create a new registration request.
    ///
    /// # Arguments
    /// * `agent_descriptor` - Information identifying the agent
    /// * `auth_token` - Authentication token for secure access
    /// * `requested_capabilities` - List of capabilities the agent is requesting
    /// * `connection_protocol` - The protocol the agent wants to use for communication
    pub fn new(
        agent_descriptor: AgentDescriptor,
        auth_token: AuthToken,
        requested_capabilities: Vec<AgentCapabilities>,
        connection_protocol: TransportProtocolImplementation,
    ) -> Self {
        Self {
            agent_descriptor,
            auth_token,
            requested_capabilities,
            connection_protocol,
            api_version: FeagiApiVersion::get_current_api_version(),
            agent_uuid: None,
            protocol_features: Vec::new(),
        }
    }

    /// Declare a protocol feature (duplicates are ignored).
    pub fn with_protocol_feature(mut self, feature: &str) -> Self {
        if !self.protocol_features.iter().any(|f| f == feature) {
            self.protocol_features.push(feature.to_string());
        }
        self
    }

    /// Protocol features the client declared (empty for older clients).
    pub fn protocol_features(&self) -> &[String] {
        &self.protocol_features
    }

    /// Whether the client declared `feature`.
    pub fn declares_feature(&self, feature: &str) -> bool {
        self.protocol_features.iter().any(|f| f == feature)
    }

    /// Attach the agent's permanent id. Only version-7 UUIDs are accepted.
    pub fn with_agent_uuid(mut self, agent_uuid: Uuid) -> Result<Self, FeagiAgentError> {
        Self::check_agent_uuid(&agent_uuid)?;
        self.agent_uuid = Some(agent_uuid);
        Ok(self)
    }

    /// Attach an optional permanent id (`None` keeps the request legacy).
    pub fn with_optional_agent_uuid(
        self,
        agent_uuid: Option<Uuid>,
    ) -> Result<Self, FeagiAgentError> {
        match agent_uuid {
            Some(uuid) => self.with_agent_uuid(uuid),
            None => Ok(self),
        }
    }

    /// Ok only for a version-7 UUID.
    pub fn check_agent_uuid(agent_uuid: &Uuid) -> Result<(), FeagiAgentError> {
        if agent_uuid.get_version_num() == 7 {
            Ok(())
        } else {
            Err(FeagiAgentError::Other(format!(
                "agent uuid must be version 7, got version {}",
                agent_uuid.get_version_num()
            )))
        }
    }

    /// The agent's permanent id, if it sent one.
    pub fn agent_uuid(&self) -> Option<Uuid> {
        self.agent_uuid
    }

    /// Get the reported API version
    pub fn api_version(&self) -> &FeagiApiVersion {
        &self.api_version
    }

    /// Get the agent descriptor.
    pub fn agent_descriptor(&self) -> &AgentDescriptor {
        &self.agent_descriptor
    }

    /// Get the authentication token.
    pub fn auth_token(&self) -> &AuthToken {
        &self.auth_token
    }

    /// Get the requested capabilities.
    pub fn requested_capabilities(&self) -> &[AgentCapabilities] {
        &self.requested_capabilities
    }

    /// Get the connection protocol.
    pub fn connection_protocol(&self) -> &TransportProtocolImplementation {
        &self.connection_protocol
    }
}

//endregion

//region Registration Response

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationResponse {
    FailedInvalidRequest, // This may not be sent back if the server ignores bad data
    FailedInvalidAuth, // Usually the auth token, may be the agent too. Server may not send this if configured to ignore invalid auth
    AlreadyRegistered,
    Success(
        AgentID,
        HashMap<AgentCapabilities, TransportProtocolEndpoint>,
    ),
}

//endregion

//region Deregistration Request/Response

/// Deregistration request sent by a registered client.
///
/// The optional `reason` is intended for observability and diagnostics and
/// does not affect deregistration semantics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeregistrationRequest {
    reason: Option<String>,
}

impl DeregistrationRequest {
    /// Create a request with an optional reason message.
    pub fn new(reason: Option<String>) -> Self {
        Self { reason }
    }

    /// Optional human-readable reason provided by the client.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
}

/// Deregistration response from the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeregistrationResponse {
    Success,
    NotRegistered,
}

//endregion

#[cfg(test)]
mod tests {
    use super::{
        AgentRegistrationMessage, DeregistrationRequest, DeregistrationResponse,
        RegistrationRequest,
    };
    use crate::{AgentCapabilities, AgentDescriptor, AuthToken};
    use feagi_io::traits_and_enums::shared::TransportProtocolImplementation;
    use uuid::Uuid;

    fn sample_request() -> RegistrationRequest {
        RegistrationRequest::new(
            AgentDescriptor::new("Acme", "agent-one", 1).unwrap(),
            AuthToken::new([7u8; 32]),
            vec![
                AgentCapabilities::SendSensorData,
                AgentCapabilities::ReceiveMotorData,
            ],
            TransportProtocolImplementation::WebSocket,
        )
    }

    #[test]
    fn request_without_uuid_has_no_key_and_round_trips_without_it() {
        let legacy = serde_json::to_string(&sample_request()).unwrap();
        assert!(!legacy.contains("agent_uuid"));
        let decoded: RegistrationRequest = serde_json::from_str(&legacy).unwrap();
        assert_eq!(decoded.agent_uuid(), None);
        assert_eq!(serde_json::to_string(&decoded).unwrap(), legacy);
    }

    #[test]
    fn request_with_v7_uuid_round_trips_and_fits_size_limit() {
        let id = Uuid::now_v7();
        let request = sample_request().with_agent_uuid(id).unwrap();
        let encoded = serde_json::to_string(&request).unwrap();
        println!("registration request with uuid: {} bytes", encoded.len());
        assert!(encoded.len() <= RegistrationRequest::MAX_REQUEST_SIZE);
        let decoded: RegistrationRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.agent_uuid(), Some(id));
        assert_eq!(decoded, request);
    }

    #[test]
    fn old_server_type_ignores_unknown_fields_and_new_fields_fit_size_limit() {
        // The server decodes with this very type: no `deny_unknown_fields`, so a field it does
        // not know (a future one) is ignored and the request still registers.
        let mut json: serde_json::Value = serde_json::to_value(sample_request()).unwrap();
        json["some_future_field"] = serde_json::json!({"x": 1});
        let decoded: RegistrationRequest = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, sample_request());

        // A request without `protocol_features` (an older client) decodes with none.
        assert!(decoded.protocol_features().is_empty());
        assert!(!serde_json::to_string(&sample_request())
            .unwrap()
            .contains("protocol_features"));

        // Both new-style fields together stay under the request size limit, also as the
        // FeagiMessage that goes on the wire.
        let request = sample_request()
            .with_agent_uuid(Uuid::now_v7())
            .unwrap()
            .with_protocol_feature(RegistrationRequest::IO_INDEX_ASSIGNMENT);
        let bare = serde_json::to_string(&request).unwrap();
        let wire = serde_json::to_string(
            &crate::command_and_control::FeagiMessage::AgentRegistration(
                AgentRegistrationMessage::ClientRequestRegistration(request.clone()),
            ),
        )
        .unwrap();
        println!(
            "registration request with agent_uuid + protocol_features: {} bytes bare, {} bytes as wire message",
            bare.len(),
            wire.len()
        );
        assert!(wire.len() <= RegistrationRequest::MAX_REQUEST_SIZE);
        let back: RegistrationRequest = serde_json::from_str(&bare).unwrap();
        assert!(back.declares_feature("io_index_assignment"));
        assert_eq!(back, request);
    }

    #[test]
    fn non_v7_uuid_is_rejected_by_setter() {
        assert!(sample_request()
            .with_agent_uuid(Uuid::from_u128(0x1234_5678_9abc_4def_8123_4567_89ab_cdef))
            .is_err());
        assert!(sample_request().with_agent_uuid(Uuid::nil()).is_err());
    }

    #[test]
    fn deregistration_request_round_trip_serialization_preserves_reason() {
        let request = AgentRegistrationMessage::ClientRequestDeregistration(
            DeregistrationRequest::new(Some("shutdown".to_string())),
        );
        let encoded =
            serde_json::to_string(&request).expect("deregistration request should serialize");
        let decoded: AgentRegistrationMessage =
            serde_json::from_str(&encoded).expect("deregistration request should deserialize");
        assert_eq!(request, decoded);
    }

    #[test]
    fn deregistration_response_round_trip_serialization_preserves_variant() {
        let response = AgentRegistrationMessage::ServerRespondsDeregistration(
            DeregistrationResponse::NotRegistered,
        );
        let encoded =
            serde_json::to_string(&response).expect("deregistration response should serialize");
        let decoded: AgentRegistrationMessage =
            serde_json::from_str(&encoded).expect("deregistration response should deserialize");
        assert_eq!(response, decoded);
    }
}
