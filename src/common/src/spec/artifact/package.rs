/*
* SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
use super::Artifact;
use super::Package;

impl Artifact for Package {
    fn get_name(&self) -> String {
        self.metadata.name.clone()
    }
}

impl Package {
    pub fn get_models(&self) -> &Vec<ModelInfo> {
        &self.spec.models
    }

    pub fn get_schedule(&self) -> &Option<String> {
        &self.spec.schedule
    }

    pub fn get_policy(&self) -> &Option<String> {
        &self.spec.policy
    }
}

#[derive(Debug, serde::Deserialize, PartialEq)]
pub struct PackageSpec {
    schedule: Option<String>,
    policy: Option<String>,
    pattern: Vec<Pattern>,
    models: Vec<ModelInfo>,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
struct Pattern {
    r#type: String,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
pub struct ModelInfo {
    name: String,
    node: String,
    resources: Resource,
    // Optional WAN (vehicle-external cellular/Internet link) QoS; omitted means BestEffort.
    // Distinct from `resources.network`, which names a container Network artifact.
    #[serde(default, rename = "wanQoS")]
    wan_qos: Option<crate::spec::artifact::network::qos::types::WanQos>,
}

impl ModelInfo {
    pub fn get_name(&self) -> String {
        self.name.clone()
    }

    pub fn get_node(&self) -> String {
        self.node.clone()
    }

    pub fn get_resources(&self) -> Resource {
        self.resources.clone()
    }

    pub fn get_wan_qos(&self) -> Option<&crate::spec::artifact::network::qos::types::WanQos> {
        self.wan_qos.as_ref()
    }
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq)]
pub struct Resource {
    volume: Option<String>,
    network: Option<String>,
}

impl Resource {
    pub fn get_volume(&self) -> Option<String> {
        self.volume.clone()
    }
    pub fn get_network(&self) -> Option<String> {
        self.network.clone()
    }
}

#[derive(Debug, serde::Deserialize, PartialEq)]
pub struct PackageStatus {
    status: Vec<ModelStatus>,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
pub struct ModelStatus {
    name: String,
    state: ModelStatusState,
}

#[derive(Debug, serde::Deserialize, PartialEq)]
enum ModelStatusState {
    None,
    Running,
    Error,
}

//Unit Test Cases
#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::MetaData;

    fn create_test_package() -> Package {
        Package {
            apiVersion: "v1".to_string(),
            kind: "Package".to_string(),
            metadata: MetaData {
                name: "test-package".to_string(),
                labels: None,
                annotations: None,
            },
            spec: PackageSpec {
                schedule: Some("schedule1".to_string()),
                policy: Some("test-policy".to_string()),
                pattern: vec![
                    Pattern {
                        r#type: "type1".to_string(),
                    },
                    Pattern {
                        r#type: "type2".to_string(),
                    },
                ],
                models: vec![
                    ModelInfo {
                        name: "model1".to_string(),
                        node: "node1".to_string(),
                        resources: Resource {
                            volume: Some("vol1".to_string()),
                            network: Some("net1".to_string()),
                        },
                        wan_qos: None,
                    },
                    ModelInfo {
                        name: "model2".to_string(),
                        node: "node2".to_string(),
                        resources: Resource {
                            volume: Some("vol2".to_string()),
                            network: None,
                        },
                        wan_qos: None,
                    },
                ],
            },
            status: Some(PackageStatus {
                status: vec![
                    ModelStatus {
                        name: "model1".to_string(),
                        state: ModelStatusState::Running,
                    },
                    ModelStatus {
                        name: "model2".to_string(),
                        state: ModelStatusState::None,
                    },
                ],
            }),
        }
    }

    #[test]
    fn test_artifact_trait_implementation() {
        let package = create_test_package();
        assert_eq!(package.get_name(), "test-package");
    }

    #[test]
    fn test_get_models() {
        let package = create_test_package();
        let models = package.get_models();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "model1");
        assert_eq!(models[1].name, "model2");
    }

    #[test]
    fn test_model_info_methods() {
        let model = ModelInfo {
            name: "test-model".to_string(),
            node: "test-node".to_string(),
            resources: Resource {
                volume: Some("test-vol".to_string()),
                network: Some("test-net".to_string()),
            },
            wan_qos: None,
        };

        assert_eq!(model.get_name(), "test-model");
        assert_eq!(model.get_node(), "test-node");

        let resources = model.get_resources();
        assert_eq!(resources.get_volume(), Some("test-vol".to_string()));
        assert_eq!(resources.get_network(), Some("test-net".to_string()));
    }

    #[test]
    fn test_resource_methods() {
        let resource_with_both = Resource {
            volume: Some("vol1".to_string()),
            network: Some("net1".to_string()),
        };

        let resource_with_volume_only = Resource {
            volume: Some("vol2".to_string()),
            network: None,
        };

        let resource_with_nothing = Resource {
            volume: None,
            network: None,
        };

        assert_eq!(resource_with_both.get_volume(), Some("vol1".to_string()));
        assert_eq!(resource_with_both.get_network(), Some("net1".to_string()));

        assert_eq!(
            resource_with_volume_only.get_volume(),
            Some("vol2".to_string())
        );
        assert_eq!(resource_with_volume_only.get_network(), None);

        assert_eq!(resource_with_nothing.get_volume(), None);
        assert_eq!(resource_with_nothing.get_network(), None);
    }

    #[test]
    fn test_package_without_status() {
        let package = Package {
            apiVersion: "v1".to_string(),
            kind: "Package".to_string(),
            metadata: MetaData {
                name: "no-status-package".to_string(),
                labels: None,
                annotations: None,
            },
            spec: PackageSpec {
                schedule: None,
                policy: None,
                pattern: vec![],
                models: vec![],
            },
            status: None,
        };

        assert_eq!(package.get_name(), "no-status-package");
        assert!(package.get_models().is_empty());
    }

    #[test]
    fn test_empty_package() {
        let package = Package {
            apiVersion: "v1".to_string(),
            kind: "Package".to_string(),
            metadata: MetaData {
                name: "empty-package".to_string(),
                labels: None,
                annotations: None,
            },
            spec: PackageSpec {
                schedule: None,
                policy: None,
                pattern: vec![],
                models: vec![],
            },
            status: None,
        };

        assert_eq!(package.get_name(), "empty-package");
        assert_eq!(package.get_models().len(), 0);
    }

    #[test]
    fn test_model_status_state_equality() {
        let running = ModelStatusState::Running;
        let none = ModelStatusState::None;
        let error = ModelStatusState::Error;

        // Test equality
        assert_eq!(running, ModelStatusState::Running);
        assert_eq!(none, ModelStatusState::None);
        assert_eq!(error, ModelStatusState::Error);
    }

    #[test]
    fn package_model_wan_qos_is_optional_and_validated() {
        let base = "name: app\nnode: HPC\nresources: {volume: null, network: net1}\n";
        let legacy: ModelInfo = serde_yaml::from_str(base).unwrap();
        assert!(legacy.get_wan_qos().is_none());
        assert_eq!(
            legacy.get_resources().get_network(),
            Some("net1".to_string())
        );
        let qos: ModelInfo = serde_yaml::from_str(&format!(
            "{base}wanQoS: {{level: Realtime, targetBandwidthMbps: 15}}\n"
        ))
        .unwrap();
        assert_eq!(
            qos.get_wan_qos()
                .unwrap()
                .downlink
                .as_ref()
                .unwrap()
                .target_bandwidth_mbps,
            Some(15)
        );
        assert!(
            serde_yaml::from_str::<ModelInfo>(&format!("{base}wanQoS: {{level: Typo}}\n")).is_err()
        );
        assert!(
            serde_yaml::from_str::<ModelInfo>(&format!(
                "{base}wanQoS: {{level: Realtime, destinationPort: 1}}\n"
            ))
            .is_err(),
            "port is no longer accepted"
        );
    }
}
