use crate::command_and_control::agent_embodiment_configuration_message::{
    AgentEmbodimentConfigurationMessage, ConfigurationClash, IoIndexAssignment,
};
use crate::command_and_control::agent_registration_message::{
    AgentRegistrationMessage, DeregistrationRequest, DeregistrationResponse, RegistrationRequest,
    RegistrationResponse,
};
use crate::command_and_control::FeagiMessage;
use crate::{AgentCapabilities, AgentDescriptor, AuthToken, FeagiAgentError};
use feagi_io::traits_and_enums::client::{FeagiClientRequester, FeagiClientRequesterProperties};
use feagi_io::traits_and_enums::shared::{FeagiEndpointState, TransportProtocolEndpoint};
use feagi_io::AgentID;
use feagi_serialization::FeagiByteContainer;
use std::collections::HashMap;

/// The last `ConfigurationRefused` FEAGI sent to this client.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigurationRefusal {
    pub error_code: String,
    pub clashes: Vec<ConfigurationClash>,
}

pub struct CommandControlAgent {
    properties: Box<dyn FeagiClientRequesterProperties>,
    requester: Option<Box<dyn FeagiClientRequester>>,
    request_buffer: FeagiByteContainer,
    send_buffer: FeagiByteContainer,
    registration_status: AgentRegistrationStatus,
    /// Declare `io_index_assignment` at registration (opt-in, default off).
    declare_io_index_assignment: bool,
    last_io_assignments: Option<(Vec<IoIndexAssignment>, Vec<String>)>,
    /// Digest of the last `ConfigurationAccepted` (what `acknowledge_io_assignments` sends back).
    last_io_assignment_digest: Option<String>,
    last_configuration_refusal: Option<ConfigurationRefusal>,
}

impl CommandControlAgent {
    pub fn new(endpoint_properties: Box<dyn FeagiClientRequesterProperties>) -> Self {
        Self {
            registration_status: AgentRegistrationStatus::NotRegistered,
            properties: endpoint_properties,
            requester: None,
            request_buffer: FeagiByteContainer::new_empty(),
            send_buffer: FeagiByteContainer::new_empty(),
            declare_io_index_assignment: false,
            last_io_assignments: None,
            last_io_assignment_digest: None,
            last_configuration_refusal: None,
        }
    }

    /// Opt in to declaring the `io_index_assignment` protocol feature at registration: FEAGI
    /// then sends `ConfigurationAccepted` / `ConfigurationRefused`. Off by default. This client
    /// only records them; it does not apply the assignments.
    pub fn with_io_index_assignment(mut self, enabled: bool) -> Self {
        self.declare_io_index_assignment = enabled;
        self
    }

    /// Unit indexes of the last `ConfigurationAccepted`, if one arrived.
    pub fn last_io_assignments(&self) -> Option<&[IoIndexAssignment]> {
        self.last_io_assignments.as_ref().map(|(a, _)| a.as_slice())
    }

    /// Digest of the last `ConfigurationAccepted`, if one arrived.
    pub fn last_io_assignment_digest(&self) -> Option<&str> {
        self.last_io_assignment_digest.as_deref()
    }

    /// Tell FEAGI that the assignments of the last `ConfigurationAccepted` are applied (the
    /// caller rebuilt its encoders and decoders with the assigned unit indexes). Until FEAGI
    /// gets this, it drops the session's data when an assignment differs from the declared
    /// index. Never called automatically. Errors when no `ConfigurationAccepted` arrived.
    pub fn acknowledge_io_assignments(&mut self) -> Result<(), FeagiAgentError> {
        let Some(digest) = self.last_io_assignment_digest.clone() else {
            return Err(FeagiAgentError::UnableToSendData(
                "No ConfigurationAccepted received; nothing to acknowledge".to_string(),
            ));
        };
        self.send_message(
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::AssignmentsApplied {
                    assignment_digest: digest,
                },
            ),
            0,
        )
    }

    /// Notices of the last `ConfigurationAccepted`, if one arrived.
    pub fn last_io_notices(&self) -> Option<&[String]> {
        self.last_io_assignments.as_ref().map(|(_, n)| n.as_slice())
    }

    /// The last `ConfigurationRefused`, if one arrived and no later acceptance replaced it.
    pub fn last_configuration_refusal(&self) -> Option<&ConfigurationRefusal> {
        self.last_configuration_refusal.as_ref()
    }

    //region Properties
    pub fn registration_status(&self) -> &AgentRegistrationStatus {
        &self.registration_status
    }

    pub fn registered_endpoint_target(&mut self) -> TransportProtocolEndpoint {
        self.properties.get_endpoint_target()
    }
    //endregion

    //region Helpers

    pub fn request_connect(&mut self) -> Result<(), FeagiAgentError> {
        if self.registration_status != AgentRegistrationStatus::NotRegistered {
            return Err(FeagiAgentError::ConnectionFailed(
                "Agent already connected and registered!".to_string(),
            ));
        }

        if self.requester.is_none() {
            self.requester = Some(self.properties.as_boxed_client_requester());
        }

        let mut requester = self.requester.take().unwrap();

        match requester.poll() {
            FeagiEndpointState::Inactive => {
                requester.request_connect()?;
                self.requester = Some(requester);
                Ok(())
            }
            _ => {
                self.requester = Some(requester);
                Err(FeagiAgentError::ConnectionFailed(
                    "Socket is already active!".to_string(),
                ))
            }
        }
    }

    pub fn request_registration(
        &mut self,
        agent_descriptor: AgentDescriptor,
        auth_token: AuthToken,
        requested_capabilities: Vec<AgentCapabilities>,
    ) -> Result<(), FeagiAgentError> {
        self.request_registration_with_uuid(
            agent_descriptor,
            auth_token,
            requested_capabilities,
            None,
        )
    }

    /// Like [`Self::request_registration`], also sending the agent's permanent UUIDv7.
    /// `None` registers as a legacy agent. The caller owns creating and keeping the UUID.
    pub fn request_registration_with_uuid(
        &mut self,
        agent_descriptor: AgentDescriptor,
        auth_token: AuthToken,
        requested_capabilities: Vec<AgentCapabilities>,
        agent_uuid: Option<uuid::Uuid>,
    ) -> Result<(), FeagiAgentError> {
        let transport_protocol = if let Some(requester) = &mut self.requester {
            requester
                .get_endpoint_target()
                .as_transport_protocol_implementation()
        } else {
            return Err(FeagiAgentError::ConnectionFailed(
                "Cannot register to endpoint when not connected!".to_string(),
            ));
        };

        let request = RegistrationRequest::new(
            agent_descriptor,
            auth_token,
            requested_capabilities,
            transport_protocol,
        )
        .with_optional_agent_uuid(agent_uuid)?;
        let request = if self.declare_io_index_assignment {
            request.with_protocol_feature(RegistrationRequest::IO_INDEX_ASSIGNMENT)
        } else {
            request
        };

        let request_message = FeagiMessage::AgentRegistration(
            AgentRegistrationMessage::ClientRequestRegistration(request),
        );

        self.send_message(request_message, 0)?;
        Ok(())
    }

    /// Request voluntary deregistration for the given session.
    ///
    /// The optional `reason` string is forwarded for observability and does not
    /// alter deregistration behavior on the server.
    pub fn request_deregistration(
        &mut self,
        reason: Option<String>, // TODO Please dont use strings, use ENUMS!
    ) -> Result<(), FeagiAgentError> {
        let request = DeregistrationRequest::new(reason);
        let message = FeagiMessage::AgentRegistration(
            AgentRegistrationMessage::ClientRequestDeregistration(request),
        );

        self.send_message(message, 0)?;
        Ok(())
    }

    /// Send a heartbeat over the command/control channel for the provided session.
    ///
    /// This is the deterministic, tick-driven heartbeat primitive used by
    /// higher-level client loops.
    pub fn send_heartbeat(&mut self) -> Result<(), FeagiAgentError> {
        let heartbeat_message = FeagiMessage::HeartBeat;
        self.send_message(heartbeat_message, 0)
    }

    /// Drop the command/control socket and forget the registered state.
    ///
    /// Used when a session is rebuilt: the next [`Self::request_connect`] opens a fresh socket
    /// on the same endpoint, so a socket left half-open by the lost session cannot block it.
    pub fn reset_connection(&mut self) {
        self.requester = None;
        self.registration_status = AgentRegistrationStatus::NotRegistered;
        self.last_io_assignments = None;
        self.last_io_assignment_digest = None;
        self.last_configuration_refusal = None;
    }

    /// Request transport disconnect for command/control requester.
    ///
    /// This is a best-effort disconnect primitive used by higher-level shutdown
    /// orchestration to ensure sockets are torn down deterministically.
    pub fn request_disconnect(&mut self) -> Result<(), FeagiAgentError> {
        let requester = self.requester.as_mut().ok_or_else(|| {
            FeagiAgentError::ConnectionFailed("No socket is active to disconnect!".to_string())
        })?;
        // Deregistration success already disconnects this socket inside
        // `poll_for_messages`. A later teardown must treat that as done.
        let state = requester.poll().clone();
        match state {
            FeagiEndpointState::Inactive => Ok(()),
            FeagiEndpointState::Errored(_) => {
                requester.confirm_error_and_close()?;
                Ok(())
            }
            FeagiEndpointState::ActiveWaiting | FeagiEndpointState::ActiveHasData => {
                requester.request_disconnect()?;
                Ok(())
            }
            FeagiEndpointState::Pending => requester.request_disconnect().map_err(Into::into),
        }
    }

    //endregion

    //region Base Functions

    pub fn poll_for_messages(
        &mut self,
    ) -> Result<(&FeagiEndpointState, Option<FeagiMessage>), FeagiAgentError> {
        let maybe_message = {
            let requester = self.requester.as_mut().ok_or_else(|| {
                FeagiAgentError::ConnectionFailed("No socket is active to poll!".to_string())
            })?;

            let state_snapshot = requester.poll().clone();
            match state_snapshot {
                FeagiEndpointState::Inactive
                | FeagiEndpointState::Pending
                | FeagiEndpointState::ActiveWaiting => Ok(None),
                FeagiEndpointState::ActiveHasData => {
                    let data = requester.consume_retrieved_response()?;
                    self.request_buffer
                        .try_write_data_by_copy_and_verify(data)?;
                    let feagi_message: FeagiMessage = (&self.request_buffer).try_into()?;

                    match &feagi_message {
                        FeagiMessage::HeartBeat => Ok(Some(FeagiMessage::HeartBeat)),
                        FeagiMessage::AgentRegistration(registration_message) => {
                            match registration_message {
                                AgentRegistrationMessage::ClientRequestRegistration(_) => {
                                    Err(FeagiAgentError::ConnectionFailed(
                                        "Client cannot register agents!".to_string(),
                                    ))
                                }
                                AgentRegistrationMessage::ServerRespondsRegistration(
                                    registration_response,
                                ) => match registration_response {
                                    RegistrationResponse::FailedInvalidRequest => {
                                        Err(FeagiAgentError::ConnectionFailed(
                                            "Invalid server responses!".to_string(),
                                        ))
                                    }
                                    RegistrationResponse::FailedInvalidAuth => {
                                        Err(FeagiAgentError::ConnectionFailed(
                                            "Invalid auth token!".to_string(),
                                        ))
                                    }
                                    RegistrationResponse::AlreadyRegistered => {
                                        Err(FeagiAgentError::ConnectionFailed(
                                            "Client already registered!".to_string(),
                                        ))
                                    }
                                    RegistrationResponse::Success(session_id, endpoints) => {
                                        self.registration_status =
                                            AgentRegistrationStatus::Registered(
                                                *session_id,
                                                endpoints.clone(),
                                            );
                                        Ok(Some(feagi_message))
                                    }
                                },
                                AgentRegistrationMessage::ClientRequestDeregistration(_) => {
                                    Err(FeagiAgentError::ConnectionFailed(
                                        "Client cannot receive deregistration request from server!"
                                            .to_string(),
                                    ))
                                }
                                AgentRegistrationMessage::ServerRespondsDeregistration(
                                    deregistration_response,
                                ) => match deregistration_response {
                                    DeregistrationResponse::Success => {
                                        requester.request_disconnect()?;
                                        self.registration_status =
                                            AgentRegistrationStatus::NotRegistered;
                                        Ok(Some(feagi_message))
                                    }
                                    DeregistrationResponse::NotRegistered => {
                                        // FEAGI no longer knows this session (for example a
                                        // genome upload force-deregistered it): drop the local
                                        // registered state so the caller can register again.
                                        self.registration_status =
                                            AgentRegistrationStatus::NotRegistered;
                                        Ok(Some(feagi_message))
                                    }
                                },
                            }
                        }
                        FeagiMessage::AgentConfiguration(
                            AgentEmbodimentConfigurationMessage::ConfigurationAccepted {
                                assignments,
                                notices,
                                assignment_digest,
                            },
                        ) => {
                            self.last_io_assignments = Some((assignments.clone(), notices.clone()));
                            self.last_io_assignment_digest = Some(assignment_digest.clone());
                            self.last_configuration_refusal = None;
                            Ok(Some(feagi_message))
                        }
                        FeagiMessage::AgentConfiguration(
                            AgentEmbodimentConfigurationMessage::ConfigurationRefused {
                                error_code,
                                clashes,
                            },
                        ) => {
                            self.last_configuration_refusal = Some(ConfigurationRefusal {
                                error_code: error_code.clone(),
                                clashes: clashes.clone(),
                            });
                            self.last_io_assignments = None;
                            self.last_io_assignment_digest = None;
                            Ok(Some(feagi_message))
                        }
                        _ => Ok(Some(feagi_message)),
                    }
                }
                FeagiEndpointState::Errored(_) => {
                    requester.confirm_error_and_close()?;
                    Err(FeagiAgentError::ConnectionFailed(
                        "Error occurred".to_string(),
                    ))
                }
            }
        }?;

        let state = self
            .requester
            .as_mut()
            .ok_or_else(|| {
                FeagiAgentError::ConnectionFailed("No socket is active to poll!".to_string())
            })?
            .poll();

        Ok((state, maybe_message))
    }

    pub fn send_message(
        &mut self,
        message: FeagiMessage,
        increment_value: u16,
    ) -> Result<(), FeagiAgentError> {
        let agent_id = match &self.registration_status {
            AgentRegistrationStatus::Registered(agent_id, _) => *agent_id,
            AgentRegistrationStatus::NotRegistered => {
                // Registration must be possible before a session id exists.
                // FEAGI servers accept a blank agent id for registration requests.
                match &message {
                    FeagiMessage::AgentRegistration(
                        AgentRegistrationMessage::ClientRequestRegistration(_),
                    ) => AgentID::new_blank(),
                    _ => {
                        return Err(FeagiAgentError::UnableToSendData(
                            "Nonregistered agent cannot send message!".to_string(),
                        ));
                    }
                }
            }
        };

        if let Some(requester) = &mut self.requester {
            message.serialize_to_byte_container(
                &mut self.send_buffer,
                agent_id,
                increment_value,
            )?;
            requester.publish_request(self.send_buffer.get_byte_ref())?;
            Ok(())
        } else {
            // This state should be impossible. something went very wrong
            panic!("Active state but no socket!!")
        }
    }

    //endregion
}

#[derive(Debug, PartialEq, Clone)]
pub enum AgentRegistrationStatus {
    NotRegistered,
    Registered(
        AgentID,
        HashMap<AgentCapabilities, TransportProtocolEndpoint>,
    ),
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_io::protocol_implementations::zmq::ZmqUrl;
    use feagi_io::traits_and_enums::shared::{FeagiEndpointState, TransportProtocolEndpoint};
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct DummyRequesterProperties {
        endpoint: TransportProtocolEndpoint,
        last_request: Arc<Mutex<Vec<u8>>>,
    }

    struct DummyRequester {
        endpoint: TransportProtocolEndpoint,
        state: FeagiEndpointState,
        last_request: Arc<Mutex<Vec<u8>>>,
    }

    impl feagi_io::traits_and_enums::client::FeagiClient for DummyRequester {
        fn poll(&mut self) -> &FeagiEndpointState {
            &self.state
        }

        fn request_connect(&mut self) -> Result<(), feagi_io::FeagiNetworkError> {
            self.state = FeagiEndpointState::ActiveWaiting;
            Ok(())
        }

        fn request_disconnect(&mut self) -> Result<(), feagi_io::FeagiNetworkError> {
            match self.state {
                FeagiEndpointState::ActiveWaiting | FeagiEndpointState::ActiveHasData => {
                    self.state = FeagiEndpointState::Inactive;
                    Ok(())
                }
                _ => Err(feagi_io::FeagiNetworkError::InvalidSocketProperties(
                    "Cannot disconnect: client is not in Active state".to_string(),
                )),
            }
        }

        fn confirm_error_and_close(&mut self) -> Result<(), feagi_io::FeagiNetworkError> {
            self.state = FeagiEndpointState::Inactive;
            Ok(())
        }

        fn get_endpoint_target(&self) -> TransportProtocolEndpoint {
            self.endpoint.clone()
        }
    }

    impl feagi_io::traits_and_enums::client::FeagiClientRequester for DummyRequester {
        fn publish_request(&mut self, request: &[u8]) -> Result<(), feagi_io::FeagiNetworkError> {
            *self.last_request.lock().expect("lock") = request.to_vec();
            Ok(())
        }

        fn consume_retrieved_response(&mut self) -> Result<&[u8], feagi_io::FeagiNetworkError> {
            Err(feagi_io::FeagiNetworkError::ReceiveFailed(
                "dummy requester has no responses".to_string(),
            ))
        }

        fn as_boxed_requester_properties(
            &self,
        ) -> Box<dyn feagi_io::traits_and_enums::client::FeagiClientRequesterProperties> {
            Box::new(DummyRequesterProperties {
                endpoint: self.endpoint.clone(),
                last_request: self.last_request.clone(),
            })
        }
    }

    impl feagi_io::traits_and_enums::client::FeagiClientRequesterProperties
        for DummyRequesterProperties
    {
        fn as_boxed_client_requester(
            &self,
        ) -> Box<dyn feagi_io::traits_and_enums::client::FeagiClientRequester> {
            Box::new(DummyRequester {
                endpoint: self.endpoint.clone(),
                state: FeagiEndpointState::Inactive,
                last_request: self.last_request.clone(),
            })
        }

        fn get_endpoint_target(&self) -> TransportProtocolEndpoint {
            self.endpoint.clone()
        }
    }

    #[test]
    fn registration_request_can_be_sent_before_registration() {
        let endpoint = TransportProtocolEndpoint::Zmq(
            ZmqUrl::new("tcp://example:1").expect("valid dummy endpoint"),
        );
        let last_request: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let props = Box::new(DummyRequesterProperties {
            endpoint,
            last_request: last_request.clone(),
        });

        let mut agent = CommandControlAgent::new(props);
        agent
            .request_connect()
            .expect("connect request should succeed");

        agent
            .request_registration(
                AgentDescriptor::new("m", "n", 1).expect("descriptor"),
                AuthToken::new([0u8; 32]),
                vec![AgentCapabilities::SendSensorData],
            )
            .expect("registration request should be sendable with blank id");

        assert!(
            !last_request.lock().expect("lock").is_empty(),
            "expected a serialized registration request to be published"
        );
    }

    #[test]
    fn disconnect_is_success_when_control_socket_is_already_inactive() {
        let endpoint = TransportProtocolEndpoint::Zmq(
            ZmqUrl::new("tcp://example:1").expect("valid dummy endpoint"),
        );
        let props = Box::new(DummyRequesterProperties {
            endpoint,
            last_request: Arc::new(Mutex::new(Vec::new())),
        });
        let mut agent = CommandControlAgent::new(props);
        agent
            .request_connect()
            .expect("connect request should succeed");
        agent
            .request_disconnect()
            .expect("active control socket should disconnect");
        agent
            .request_disconnect()
            .expect("second disconnect must not fail teardown");
    }
}
