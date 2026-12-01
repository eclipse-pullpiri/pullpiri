/*
* SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
use super::Artifact;
use super::Model;

/// Keep QoS requirements on Model rather than the runtime PodSpec.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct ModelSpec {
    // Preserve serialization compatibility when QoS is omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qos: Option<crate::qos_levels::ModelQos>,
    // Keep the existing spec layout while separating QoS from Pod settings.
    #[serde(flatten)]
    pub pod: crate::spec::k8s::pod::PodSpec,
}

impl Artifact for Model {
    fn get_name(&self) -> String {
        self.metadata.name.clone()
    }
}

impl Model {
    pub fn get_name(&self) -> String {
        self.metadata.name.clone()
    }

    // Pass only standard Pod settings to the runtime.
    pub fn get_podspec(&self) -> crate::spec::k8s::pod::PodSpec {
        self.spec.pod.clone()
    }

    // Expose optional Model requirements to QoS registration.
    pub fn get_qos(&self) -> Option<&crate::qos_levels::ModelQos> {
        self.spec.qos.as_ref()
    }

    /// Returns a mutable reference to the PodSpec so callers can set fields such as
    /// `volumes` without losing any other spec data (e.g. `probeConfig`).
    // Preserve QoS when callers change runtime settings.
    pub fn get_podspec_mut(&mut self) -> &mut crate::spec::k8s::pod::PodSpec {
        &mut self.spec.pod
    }
}

//Unit Test Cases
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json;

    #[test]
    // Verify that storage preserves QoS while runtime PodSpec excludes it.
    fn qos_is_validated_preserved_in_model_and_excluded_from_runtime_pod() {
        let yaml = "apiVersion: v1\nkind: Model\nmetadata: {name: emergency}\nspec:\n  qos: {level: Emergency, minBandwidthMbps: 20}\n  containers: [{name: app, image: alpine:3.21.3}]\n";
        let model: Model = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(model.get_qos().unwrap().min_bandwidth_mbps, 20);
        let serialized = serde_yaml::to_string(&model).unwrap();
        let restored: Model = serde_yaml::from_str(&serialized).unwrap();
        assert_eq!(restored, model);
        let pod = crate::spec::k8s::Pod::from(model);
        assert!(serde_json::to_value(pod).unwrap()["spec"].get("qos").is_none());
        assert!(serde_yaml::from_str::<Model>(&yaml.replace("20", "0")).is_ok());
        assert!(serde_yaml::from_str::<Model>(&yaml.replace("20", "-1")).is_err());
    }

    #[test]
    // Reject misspelled QoS fields without breaking legacy Models.
    fn missing_qos_remains_legacy_and_typos_are_rejected() {
        assert!(create_test_model("legacy").get_qos().is_none());
        let value = serde_json::to_value(create_test_model("legacy")).unwrap();
        assert!(value["spec"].get("qos").is_none());
        let mut bad = value;
        bad["spec"]["qos"] = serde_json::json!({"level":"Emergency","minBandwithMbps":20});
        assert!(serde_json::from_value::<Model>(bad).is_err());
    }

    #[test]
    fn legacy_model_preserves_runtime_spec_without_qos_marker() {
        let mut model = create_test_model("legacy-runtime");
        let before = serde_json::to_value(model.get_podspec()).unwrap();
        let pod = crate::spec::k8s::Pod::from(model.clone());
        let runtime = serde_json::to_value(pod).unwrap();
        assert_eq!(runtime["spec"], before);
        assert!(runtime["metadata"]["annotations"].get("io.pullpiri.qos").is_none());
        model.get_podspec_mut().volumes = Some(vec![]);
        assert!(model.get_qos().is_none());
        assert!(serde_json::to_value(model).unwrap()["spec"].get("qos").is_none());
    }

    // Test Model creation through JSON deserialization (public interface)
    fn create_test_model(name: &str) -> Model {
        let model_json = format!(
            r#"{{
                "apiVersion": "v1",
                "kind": "Model",
                "metadata": {{
                    "name": "{}"
                }},
                "spec": {{
                    "containers": [{{
                        "name": "test-container",
                        "image": "test-image"
                    }}]
                }}
            }}"#,
            name
        );

        serde_json::from_str(&model_json).unwrap()
    }

    #[test]
    fn test_get_name_via_artifact_trait() {
        let model_name = "test-model";
        let model = create_test_model(model_name);
        assert_eq!(model.get_name(), model_name);
    }

    #[test]
    fn test_get_name_via_direct_method() {
        let model_name = "test-model-direct";
        let model = create_test_model(model_name);
        assert_eq!(model.get_name(), model_name);
    }

    #[test]
    fn test_get_name_with_empty_string() {
        let model = create_test_model("");
        assert_eq!(model.get_name(), "");
    }

    #[test]
    fn test_get_name_with_special_characters() {
        let model_name = "model@123#test";
        let model = create_test_model(model_name);
        assert_eq!(model.get_name(), model_name);
    }

    #[test]
    fn test_get_podspec_returns_valid_spec() {
        let model = create_test_model("test-podspec");
        let _pod_spec = model.get_podspec(); // Prefix with underscore to silence warning
    }

    #[test]
    fn test_get_podspec_returns_clone() {
        let model = create_test_model("test-clone");
        let _pod_spec1 = model.get_podspec(); // Prefix with underscore
        let _pod_spec2 = model.get_podspec(); // Prefix with underscore
    }

    #[test]
    fn test_model_conversion_preserves_name() {
        let model_name = "conversion-test";
        let model = create_test_model(model_name);
        let pod_name = model.get_name();

        assert_eq!(pod_name, model_name);
    }

    #[test]
    fn test_get_podspec_mut_allows_modification() {
        // Verify that modifying the spec via get_podspec_mut() is reflected when
        // get_podspec() is called afterwards (unlike get_podspec() which returns a clone).
        let mut model = create_test_model("mut-test");

        // Initially volumes should be None
        assert!(model.get_podspec().volumes.is_none());

        // Modify volumes via mutable reference
        model.get_podspec_mut().volumes = Some(vec![]);

        // The modification must be visible through both get_podspec() and get_podspec_mut()
        assert!(model.get_podspec().volumes.is_some());
        assert_eq!(model.get_podspec().volumes.as_ref().unwrap().len(), 0);
    }

    #[test]
    fn test_get_podspec_mut_preserves_probe_config() {
        // Modifying volumes via get_podspec_mut() must NOT lose probeConfig.
        let model_json = r#"{
            "apiVersion": "v1",
            "kind": "Model",
            "metadata": { "name": "probe-model" },
            "spec": {
                "containers": [{ "name": "c", "image": "img" }],
                "probeConfig": {
                    "liveness": {
                        "http": { "path": "/health", "port": 8080 }
                    }
                }
            }
        }"#;
        let mut model: super::Model =
            serde_json::from_str(model_json).expect("Failed to parse model");

        // Confirm probeConfig is present before mutation
        assert!(model.get_podspec().probeConfig.is_some());

        // Mutate volumes only
        model.get_podspec_mut().volumes = Some(vec![]);

        // probeConfig must still be present after mutation
        assert!(model.get_podspec().probeConfig.is_some());
        let podspec = model.get_podspec();
        let liveness = podspec
            .probeConfig
            .as_ref()
            .unwrap()
            .liveness
            .as_ref()
            .unwrap()
            .http
            .as_ref()
            .unwrap();
        assert_eq!(liveness.path, "/health");
        assert_eq!(liveness.port, 8080);
    }
}
