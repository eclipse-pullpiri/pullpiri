/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Model bandwidth requirements, independent of stored Policy resources.
use crate::spec::artifact::network::qos::types::{Direction, ModelQos};
use crate::spec::artifact::network::WanNetwork;
use serde::{Deserialize, Serialize};

// Reject identifiers that are unsafe as command arguments or storage keys.
pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

// Model requirements only; network configuration belongs to QoSManager.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelRegistration {
    pub model_id: String,
    pub node: String,
    pub qos: ModelQos,
    /// WAN direction this registration controls (one registration per declared direction).
    #[serde(default)]
    pub direction: Direction,
    /// WAN Network the Model is attached to; traffic is classified by the Model's WAN IP.
    pub network: WanNetwork,
}
impl ModelRegistration {
    pub fn validate(&self) -> Result<(), String> {
        if !identifier(&self.model_id) || !identifier(&self.node) {
            return Err("Invalid model/node identity".into());
        }
        self.qos.validate()?;
        if self.qos.level == crate::spec::artifact::network::qos::types::QosLevel::Deadline
            && self.qos.target_bytes.is_none()
        {
            return Err(
                "Runtime Deadline requires a target size (downloadTargetBytes / uploadTargetBytes)"
                    .into(),
            );
        }
        self.network.validate()?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const WAN: &str = r#""network":{"name":"pullpiri-wan-wwan0","wanIf":"wwan0"}"#;
    #[test]
    fn registration_carries_validated_wan_network() {
        let mut r: ModelRegistration = serde_json::from_str(&format!(r#"{{"modelId":"app","node":"HPC","qos":{{"level":"Emergency","targetBandwidthMbps":7}},{WAN}}}"#)).unwrap();
        assert!(r.validate().is_ok());
        r.node = "bad/node".into();
        assert!(r.validate().is_err());
        r.node = "HPC".into();
        r.qos.level = crate::spec::artifact::network::qos::types::QosLevel::Deadline;
        assert!(r.validate().is_err(), "Deadline needs downloadTargetBytes");
        r.qos.level = crate::spec::artifact::network::qos::types::QosLevel::Emergency;
        r.network.wan_if = "bad/if".into();
        assert!(r.validate().is_err());
        r.network.wan_if = "wwan0".into();
        assert!(
            serde_json::from_str::<ModelRegistration>(
                r#"{"modelId":"app","node":"HPC","qos":{"level":"Emergency"}}"#
            )
            .is_err(),
            "network is required"
        );
        r.direction = Direction::Uplink;
        assert!(r.validate().is_ok(), "capacity is observed, not declared");
    }
}
