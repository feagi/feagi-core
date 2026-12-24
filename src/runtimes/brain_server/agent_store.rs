//! The last registration of each agent, kept after it left, for programs that ask

use super::designer_brain_server::REST_MAX_BODY_LEN;
use feagi_basis::feagi_id::base_64::FeagiIDBase64;
use feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use feagi_genome::genome_worker::genome_server::change_hashes::PartHash;
use feagi_interop::node::feagi_node_id::{Base64EncodedFeagiNodeID, FeagiNodeID};
use feagi_agent_loop::registration::FeagiAgentIdentifier;

/// More than can be registered at once, so there is always one that left to give up
const MAX_STORED_AGENTS: usize = 256;

/// All registrations kept as programs sent them, together. One has at most the length of a REST body, so this holds 8
/// of the largest, and far more of the usual size, without 256 of the largest (512 MB)
const MAX_STORED_TEXT_BYTES: usize = 8 * REST_MAX_BODY_LEN;

/// The text programs name an agent by: its name, or its node if it has none
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentKey(String);

impl AgentKey {
    pub(super) fn new(name: Option<&FeagiAgentIdentifier>, node_id: FeagiNodeID) -> Self {
        match name {
            None => Self(Base64EncodedFeagiNodeID::from(node_id).as_str().to_owned()),
            Some(name) => Self(name.as_str().to_owned()),
        }
    }

    /// An agent that registered over REST, by the ID it gave
    pub(super) fn of(id: String) -> Self {
        Self(id)
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

pub(super) struct StoredAgent {
    pub(super) key: AgentKey,
    pub(super) name: Option<String>,
    pub(super) units: Vec<CorticalUnitSpawnRequest>,
    /// The registration a program sent over REST. The oldest are let go when they take too much room
    pub(super) as_sent: Option<String>,
}

struct Kept {
    agent: StoredAgent,
    /// Of what is kept of the agent, so that the health check only adds these up
    hash: u64,
}

fn hash_of(agent: &StoredAgent) -> u64 {
    let mut hash = PartHash::default();
    hash.add(&(agent.key.as_str(), &agent.name, &agent.units, &agent.as_sent));
    hash.finish()
}

/// Oldest first
#[derive(Default)]
pub(super) struct AgentStore {
    agents: Vec<Kept>,
}

impl AgentStore {
    /// Takes the place of what was kept of this agent. If full, the oldest that isn't there any more is given up
    pub(super) fn keep(&mut self, mut agent: StoredAgent, is_there: impl Fn(&AgentKey) -> bool) {
        // Saved without a name, an agent keeps the one it registered with
        if agent.name.is_none() {
            agent.name = self.find(agent.key.as_str()).and_then(|kept| kept.name.clone());
        }
        self.agents.retain(|kept| kept.agent.key != agent.key);
        if self.agents.len() >= MAX_STORED_AGENTS {
            if let Some(oldest) = self.agents.iter().position(|kept| !is_there(&kept.agent.key)) {
                self.agents.remove(oldest);
            }
        }
        self.agents.push(Kept {
            hash: hash_of(&agent),
            agent,
        });
        self.let_go_of_old_texts(is_there);
    }

    /// Of agents that left before those of agents that are there, never that of the last one
    fn let_go_of_old_texts(&mut self, is_there: impl Fn(&AgentKey) -> bool) {
        let mut bytes: usize = self.agents.iter().filter_map(|kept| kept.agent.as_sent.as_ref()).map(String::len).sum();
        let older = self.agents.len() - 1;
        while bytes > MAX_STORED_TEXT_BYTES {
            let with_text = || self.agents[..older].iter().enumerate().filter(|(_, kept)| kept.agent.as_sent.is_some());
            let Some((place, _)) = with_text().find(|(_, kept)| !is_there(&kept.agent.key)).or_else(|| with_text().next()) else {
                break;
            };
            let kept = &mut self.agents[place];
            bytes -= kept.agent.as_sent.take().map_or(0, |text| text.len());
            kept.hash = hash_of(&kept.agent);
        }
    }

    pub(super) fn all(&self) -> impl Iterator<Item = &StoredAgent> {
        self.agents.iter().map(|kept| &kept.agent)
    }

    /// Each agent's key with the hash of what is kept of it
    pub(super) fn hashes(&self) -> impl Iterator<Item = (&AgentKey, u64)> {
        self.agents.iter().map(|kept| (&kept.agent.key, kept.hash))
    }

    pub(super) fn find(&self, key: &str) -> Option<&StoredAgent> {
        self.all().find(|agent| agent.key.as_str() == key)
    }
}

//region Tests
#[cfg(test)]
mod tests {
    use super::*;

    fn agent(key: usize) -> StoredAgent {
        StoredAgent {
            key: AgentKey(key.to_string()),
            name: Some(key.to_string()),
            units: Vec::new(),
            as_sent: None,
        }
    }

    #[test]
    fn a_save_without_a_name_keeps_the_name() {
        let mut store = AgentStore::default();
        store.keep(agent(1), |_| true);
        store.keep(StoredAgent { name: None, ..agent(1) }, |_| true);
        assert_eq!(store.find("1").and_then(|kept| kept.name.as_deref()), Some("1"));
    }

    #[test]
    fn texts_over_the_limit_let_go_of_the_oldest_ones_of_agents_that_left_first() {
        let mut store = AgentStore::default();
        let with_text = |key| StoredAgent {
            as_sent: Some("x".repeat(REST_MAX_BODY_LEN)),
            ..agent(key)
        };
        // The first one is still there
        for key in 0..9 {
            store.keep(with_text(key), |kept| kept.as_str() == "0");
        }
        let has_text = |store: &AgentStore, key: &str| store.find(key).expect("its units stay").as_sent.is_some();
        assert!(has_text(&store, "0") && !has_text(&store, "1") && has_text(&store, "2") && has_text(&store, "8"));
        // With all of them there, the oldest goes, but not the new one
        store.keep(with_text(9), |_| true);
        assert!(!has_text(&store, "0") && has_text(&store, "9"));
    }

    #[test]
    fn a_full_store_gives_up_the_oldest_agent_that_left() {
        let mut store = AgentStore::default();
        // The first one is still there
        for key in 0..=MAX_STORED_AGENTS {
            store.keep(agent(key), |kept| kept.as_str() == "0");
        }
        assert_eq!(store.agents.len(), MAX_STORED_AGENTS);
        assert!(store.find("0").is_some());
        assert!(store.find("1").is_none());
    }
}
//endregion
