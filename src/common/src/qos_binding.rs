/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Bind Model bandwidth requirements to an approved network scope.
use crate::qos_levels::ModelQos;
use serde::{Deserialize, Serialize};

// Reject identifiers that are unsafe as command arguments or storage keys.
pub fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

// Carry the approved namespace, interfaces, and bandwidth budget.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkQosPolicy {
    pub namespace: String,
    pub ingress_interface: String,
    pub egress_interface: String,
    pub budget_mbps: u32,
    pub max_minimum_mbps: u32,
}
impl NetworkQosPolicy {
    // Validate the network scope before invoking kernel commands.
    pub fn validate(&self) -> Result<(), String> {
        if !identifier(&self.namespace) || !identifier(&self.ingress_interface)
            || !identifier(&self.egress_interface) || !(1..=10000).contains(&self.budget_mbps)
            || self.max_minimum_mbps == 0 || self.max_minimum_mbps > self.budget_mbps {
            return Err("Invalid QoS network policy scope/budget".into());
        }
        Ok(())
    }
    // Require an approved minimum and a TCP destination classifier.
    pub fn approve(&self, qos: &ModelQos) -> Result<(), String> {
        self.validate()?;
        qos.validate()?;
        // Require an approved download size for runtime Deadline calculations.
        if qos.level == crate::qos_levels::QosLevel::Deadline && qos.download_target_bytes.is_none() {
            return Err("Runtime Deadline requires downloadTargetBytes".into());
        }
        if qos.min_bandwidth_mbps > self.max_minimum_mbps {
            return Err("Model minimum exceeds approved policy maximum".into());
        }
        if qos.destination_port.is_none() {
            return Err("Runtime QoS requires destinationPort to identify its TCP flow".into());
        }
        Ok(())
    }
}

// Bind the Model, node, and Policy into one registration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelRegistration {
    pub model_id: String,
    pub node: String,
    pub policy_name: String,
    pub qos: ModelQos,
    pub network: NetworkQosPolicy,
}
impl ModelRegistration {
    // Validate identity and approval before accepting a registration.
    pub fn validate(&self) -> Result<(), String> {
        if !identifier(&self.model_id) || !identifier(&self.node) || !identifier(&self.policy_name) {
            return Err("Invalid model/node/policy identity".into());
        }
        self.network.approve(&self.qos)
    }
}

// Test approval limits and mandatory classifier validation.
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_scope_and_runtime_classifier() {
        let p = NetworkQosPolicy {namespace:"test".into(),ingress_interface:"in0".into(),egress_interface:"out0".into(),budget_mbps:30,max_minimum_mbps:20};
        let mut q: ModelQos = serde_yaml::from_str("level: Emergency\nminBandwidthMbps: 20\ndestinationPort: 23101").unwrap();
        assert!(p.approve(&q).is_ok());
        q.min_bandwidth_mbps=21;
        assert!(p.approve(&q).is_err());
        q.min_bandwidth_mbps=20; q.destination_port=None;
        assert!(p.approve(&q).is_err());
    }
}
/// Read the authoritative stored Policy instead of trusting caller-supplied approval.
pub async fn load_network_policy(policy_name: &str, node: &str, qos: &ModelQos) -> crate::Result<NetworkQosPolicy> {
    if !identifier(policy_name) || !identifier(node) { return Err("Invalid policy/node identity".into()); }
    let raw = crate::kvstore::get(&format!("Policy/{policy_name}")).await?;
    let policy: crate::spec::artifact::Policy = serde_yaml::from_str(&raw)?;
    network_for_node(&policy, node, qos).map_err(Into::into)
}

// Require both node placement and network-scope approval.
fn network_for_node(policy: &crate::spec::artifact::Policy, node: &str, qos: &ModelQos) -> Result<NetworkQosPolicy, String> {
    if !policy.get_placement().availableNodes.iter().any(|n|n == node) {
        return Err("Node outside QoS network scope".into());
    }
    let network = policy.get_network_qos().ok_or("Policy has no networkQos")?;
    network.approve(qos)?;
    Ok(network.clone())
}

// Test node restrictions and missing network-QoS policy.
#[cfg(test)]
mod direct_policy_tests {
    use super::*;
    #[test]
    fn stored_policy_checks_node_limits_and_required_scope() {
        let raw = "apiVersion: v1\nkind: Policy\nmetadata: {name: test}\nspec:\n  placement: {availableNodes: [HPC]}\n  procedure: {type: network-qos, strategy: \"\", trigger: {resourceThreshold: null, deadlineMissThreshold: null}}\n  networkQos: {namespace: test, ingressInterface: in0, egressInterface: out0, budgetMbps: 30, maxMinimumMbps: 20}\n";
        let policy = serde_yaml::from_str(raw).unwrap();
        let qos = serde_yaml::from_str("level: Emergency\nminBandwidthMbps: 20\ndestinationPort: 23101").unwrap();
        assert!(network_for_node(&policy,"HPC",&qos).is_ok());
        let renamed: crate::spec::artifact::Policy = serde_yaml::from_str(&raw.replace("strategy: \"\"", "strategy: example-label")).unwrap();
        assert_eq!(network_for_node(&policy,"HPC",&qos), network_for_node(&renamed,"HPC",&qos));
        assert!(network_for_node(&policy,"other",&qos).is_err());
        let over = serde_yaml::from_str("level: Emergency\nminBandwidthMbps: 21\ndestinationPort: 23101").unwrap();
        assert!(network_for_node(&policy,"HPC",&over).is_err());
        let missing: crate::spec::artifact::Policy = serde_yaml::from_str(&raw.lines().filter(|l|!l.contains("networkQos:")).collect::<Vec<_>>().join("\n")).unwrap();
        assert!(network_for_node(&missing,"HPC",&qos).is_err());
    }
}
