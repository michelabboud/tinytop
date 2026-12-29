//! Bounded observation deduplication. A new trust grant starts a fresh cursor.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use super::{MAX_CHECKS, MAX_PEERS, MeshStore, ObservationState, PeerBatch, PeerObservation};

const MAX_RETIRED_BOOTS: usize = 128;

#[derive(Default)]
pub(crate) struct ObservationCursor {
    peers: BTreeMap<String, PeerCursor>,
}

struct PeerCursor {
    grant_id: String,
    boot_id: String,
    retired_boots: BTreeSet<String>,
    checks: BTreeMap<String, CheckCursor>,
}

struct CheckCursor {
    revision: u64,
    sequence: u64,
    boot_id: String,
}

impl ObservationCursor {
    /// Returns eligible, previously unseen observations. Repeated/old/stale
    /// observations never increment incident counters. Unknown results remain
    /// unknown. A revoke or changed grant immediately invalidates a pending batch.
    pub(crate) fn accept(
        &mut self,
        store: &MeshStore,
        batch: &PeerBatch,
        freshness: Duration,
    ) -> Result<Vec<PeerObservation>, String> {
        if freshness.is_zero() || freshness > super::MAX_FRESHNESS {
            return Err("freshness_invalid".into());
        }
        let current = store.peers()?;
        self.peers
            .retain(|id, _| current.iter().any(|peer| &peer.id == id));
        let peer = current
            .iter()
            .find(|peer| peer.id == batch.peer_id)
            .ok_or("peer_not_paired")?;
        if peer.grant_id != batch.grant_id {
            return Err("peer_grant_changed".into());
        }
        if batch.observations.len() > MAX_CHECKS {
            return Err("response_observation_invalid".into());
        }
        let now = Instant::now();
        if batch.received_at > now {
            return Err("observation_receipt_invalid".into());
        }
        let elapsed = super::millis(now.duration_since(batch.received_at));
        let eligible: Vec<_> = batch
            .observations
            .iter()
            .filter(|result| {
                result.state != ObservationState::Stale
                    && result.age_ms.saturating_add(elapsed) < super::millis(freshness)
            })
            .collect();
        if eligible.is_empty() {
            return Ok(Vec::new());
        }
        let boot = eligible[0].boot_id.clone();
        let mut ids = BTreeSet::new();
        if eligible.iter().any(|result| {
            result.observer_id != peer.id
                || !super::valid_check_id(&result.boot_id)
                || result.boot_id != boot
                || !peer.outbound_checks.contains(&result.check_id)
                || !ids.insert(&result.check_id)
        }) {
            return Err("response_observation_invalid".into());
        }
        if !self.peers.contains_key(&peer.id) && self.peers.len() >= MAX_PEERS {
            return Err("observation_cursor_full".into());
        }
        let cursor = self
            .peers
            .entry(peer.id.clone())
            .or_insert_with(|| PeerCursor {
                grant_id: peer.grant_id.clone(),
                boot_id: boot.clone(),
                retired_boots: BTreeSet::new(),
                checks: BTreeMap::new(),
            });
        if cursor.grant_id != peer.grant_id {
            *cursor = PeerCursor {
                grant_id: peer.grant_id.clone(),
                boot_id: boot.clone(),
                retired_boots: BTreeSet::new(),
                checks: BTreeMap::new(),
            };
        }
        if cursor.retired_boots.contains(&boot) {
            return Ok(Vec::new());
        }
        // Ignore old revisions before allowing a claimed boot change to retire the current one.
        let eligible: Vec<_> = eligible
            .into_iter()
            .filter(|result| {
                cursor
                    .checks
                    .get(&result.check_id)
                    .is_none_or(|old| result.config_revision >= old.revision)
            })
            .collect();
        if eligible.is_empty() {
            return Ok(Vec::new());
        }
        if cursor.boot_id != boot {
            if cursor.retired_boots.len() >= MAX_RETIRED_BOOTS {
                return Err("observation_boot_history_full_repair_required".into());
            }
            cursor
                .retired_boots
                .insert(std::mem::replace(&mut cursor.boot_id, boot.clone()));
        }
        let mut accepted = Vec::new();
        for result in eligible {
            let unseen = cursor.checks.get(&result.check_id).is_none_or(|old| {
                result.config_revision > old.revision
                    || old.boot_id != result.boot_id
                    || result.sequence > old.sequence
            });
            if !unseen {
                continue;
            }
            if !cursor.checks.contains_key(&result.check_id) && cursor.checks.len() >= MAX_CHECKS {
                return Err("observation_cursor_full".into());
            }
            cursor.checks.insert(
                result.check_id.clone(),
                CheckCursor {
                    revision: result.config_revision,
                    sequence: result.sequence,
                    boot_id: result.boot_id.clone(),
                },
            );
            let mut result = result.clone();
            result.age_ms = result.age_ms.saturating_add(elapsed);
            accepted.push(result);
        }
        Ok(accepted)
    }
}
