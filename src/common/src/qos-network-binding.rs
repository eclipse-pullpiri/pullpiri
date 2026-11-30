/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Model bandwidth requirements, independent of stored Policy resources.
use crate::qos_levels::ModelQos;
use serde::{Deserialize, Serialize};

// Reject identifiers that are unsafe as command arguments or storage keys.
pub fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

// Model requirements only; network configuration belongs to QoSManager.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelRegistration {
    pub model_id: String,
    pub node: String,
    pub qos: ModelQos,
}
impl ModelRegistration {
    pub fn validate(&self) -> Result<(), String> {
        if !identifier(&self.model_id) || !identifier(&self.node) { return Err("Invalid model/node identity".into()); }
        self.qos.validate()?;
        if self.qos.level == crate::qos_levels::QosLevel::Deadline && self.qos.download_target_bytes.is_none() {
            return Err("Runtime Deadline requires downloadTargetBytes".into());
        }
        if self.qos.destination_port.is_none() { return Err("Runtime QoS requires destinationPort".into()); }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requirements_are_independent_of_policy_and_network_configuration() {
        let mut r: ModelRegistration = serde_json::from_str(r#"{"modelId":"app","node":"HPC","qos":{"level":"Emergency","destinationPort":23101,"targetBandwidthMbps":7}}"#).unwrap();
        assert!(r.validate().is_ok());
        let value=serde_json::to_value(&r).unwrap();
        assert!(value.get("policyName").is_none());
        assert!(value.get("network").is_none());
        r.node="bad/node".into(); assert!(r.validate().is_err());
        r.node="HPC".into(); r.qos.destination_port=None; assert!(r.validate().is_err());
        r.qos.destination_port=Some(23101); r.qos.level=crate::qos_levels::QosLevel::Deadline;
        assert!(r.validate().is_err());
        assert!(serde_json::from_str::<ModelRegistration>(r#"{"modelId":"app","node":"HPC","qos":{"level":"Emergency","destinationPort":23101},"network":{}}"#).is_err());
    }
}
