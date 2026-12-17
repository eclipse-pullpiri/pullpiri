/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! gRPC service of the QoS Manager: validates callers and inputs, then drives the Manager state.
use crate::observation::ObservationBatch;
use crate::tc::apply;
use crate::{wan, Manager, ModelRegistration};
use common::qosnetwork::{
    qos_network_connection_server::QosNetworkConnection, ModelRegistration as RpcRegistration,
    ModelRemoval, QosState, StateRequest,
};
use common::spec::artifact::network::qos::binding::ModelRegistration as ModelRequirements;
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tonic::{Request, Response, Status};

pub(crate) struct Service(pub(crate) Arc<Mutex<Manager>>);
// Accept loopback callers only until authenticated remote transport is implemented.
// tonic::Status is large by design; this is the idiomatic handler error type.
#[allow(clippy::result_large_err)]
fn permit<T>(r: &Request<T>) -> Result<(), Status> {
    if !r.remote_addr().is_some_and(|a| a.ip().is_loopback()) {
        return Err(Status::permission_denied(
            "Node-local loopback QoS API only",
        ));
    }
    Ok(())
}
// Validate RPC inputs and manager configuration at the execution boundary.
#[tonic::async_trait]
impl QosNetworkConnection for Service {
    // Validate a complete batch and commit it only after successful application.
    async fn report_observations(
        &self,
        r: Request<common::qosnetwork::ObservationBatch>,
    ) -> Result<Response<QosState>, Status> {
        permit(&r)?;
        let batch: ObservationBatch = serde_json::from_str(&r.into_inner().json)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| Status::internal(e.to_string()))?
            .as_millis() as u64;
        batch.validate(now).map_err(Status::invalid_argument)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| Status::internal("QoS lock poisoned"))?;
        {
            let lane = s.lane(batch.direction);
            // Every reported Model must be registered and every Deadline Model must be reported;
            // other Models may be omitted (their demand stays at the declared target).
            let unknown = batch
                .applications
                .iter()
                .any(|a| !lane.registrations.contains_key(&a.model_id));
            let missing_deadline = lane.registrations.values().any(|r| {
                r.qos.level == common::spec::artifact::network::qos::types::QosLevel::Deadline
                    && !batch.applications.iter().any(|a| a.model_id == r.model_id)
            });
            if unknown || missing_deadline {
                return Err(Status::failed_precondition(
                    "Observation must cover every Deadline Model and only registered Models",
                ));
            }
            if let Some((old, _)) = &lane.observation {
                // Order by observation time so a restarted reporter (sequence back to 1) is accepted.
                if batch.observed_unix_ms < old.observed_unix_ms
                    || (batch.observed_unix_ms == old.observed_unix_ms
                        && batch.sequence <= old.sequence)
                {
                    return Err(Status::failed_precondition("Old observation sequence"));
                }
                if batch.applications.iter().any(|a| {
                    old.applications
                        .iter()
                        .any(|p| p.model_id == a.model_id && a.delivered_bytes < p.delivered_bytes)
                }) {
                    return Err(Status::invalid_argument("Progress counter moved backwards"));
                }
            }
            let mut feedback = lane.feedback.clone();
            for a in &batch.applications {
                let allocation = lane.snapshot["policy"]["allocations"]
                    .as_array()
                    .and_then(|items| items.iter().find(|p| p["model"] == a.model_id))
                    .and_then(|p| p["allocatedMbps"].as_f64())
                    .unwrap_or(0.0);
                feedback.entry(a.model_id.clone()).or_default().observe(
                    a.delivered_bytes,
                    batch.observed_unix_ms,
                    batch.paused,
                    allocation,
                );
            }
            let next = (batch, Instant::now());
            let plan = match apply(
                &lane.registrations,
                Some(&next),
                &lane.slots,
                &feedback,
                None,
            ) {
                Ok(plan) => plan,
                Err(e) => {
                    lane.snapshot["error"] = json!(e);
                    lane.snapshot["policy"]["verified"] = json!(false);
                    return Err(Status::failed_precondition(e));
                }
            };
            lane.observation = Some(next);
            lane.version += 1;
            lane.feedback = feedback;
            lane.snapshot["policy"] = plan;
            lane.snapshot["policy"]["planVersion"] = json!(lane.version);
            lane.snapshot["error"] = Value::Null;
        }
        Ok(Response::new(QosState {
            json: s.snapshot().to_string(),
        }))
    }
    // Attach the Model to its WAN network, then classify its WAN IP in the registration direction.
    async fn register_model(
        &self,
        r: Request<RpcRegistration>,
    ) -> Result<Response<QosState>, Status> {
        permit(&r)?;
        let requirements: ModelRequirements =
            serde_json::from_str(&r.into_inner().registration_json)
                .map_err(|e| Status::invalid_argument(format!("{e}")))?;
        requirements.validate().map_err(Status::invalid_argument)?;
        let node = std::env::var("PULLPIRI_QOS_NODE")
            .map_err(|_| Status::failed_precondition("Missing QoS node identity"))?;
        if requirements.node != node {
            return Err(Status::permission_denied(
                "Registration targets a different node",
            ));
        }
        let attachment = wan::attach(&requirements, true).map_err(Status::failed_precondition)?;
        let ip: Ipv4Addr = attachment
            .ip
            .parse()
            .map_err(|_| Status::internal("Invalid Model WAN IP"))?;
        let registration = ModelRegistration {
            requirements,
            ip,
            bridge: attachment.bridge,
        };
        let mut s = self
            .0
            .lock()
            .map_err(|_| Status::internal("QoS lock poisoned"))?;
        if let Err(e) = s
            .lane(registration.direction)
            .register(registration.clone())
        {
            s.lane(registration.direction).snapshot["error"] = json!(e);
            // Keep the WAN attachment while another direction of the same Model is registered.
            if !s
                .lanes
                .values()
                .any(|l| l.registrations.contains_key(&registration.model_id))
            {
                let _ = wan::detach(&registration.requirements);
            }
            return Err(Status::failed_precondition(e));
        }
        Ok(Response::new(QosState {
            json: s.snapshot().to_string(),
        }))
    }
    // Remove registration under the same lock used by measurements.
    async fn remove_model(&self, r: Request<ModelRemoval>) -> Result<Response<QosState>, Status> {
        permit(&r)?;
        let id = r.into_inner().model_id;
        let (old, failure, json) = {
            let mut s = self
                .0
                .lock()
                .map_err(|_| Status::internal("QoS lock poisoned"))?;
            let (mut old, mut failure) = (None, None);
            for lane in s.lanes.values_mut() {
                if let Some(r) = lane.registrations.get(&id).cloned() {
                    // Release every direction even if one fails; the first failure is reported afterwards.
                    match lane.remove(&id) {
                        Ok(()) => {
                            old.get_or_insert(r);
                        }
                        Err(e) => {
                            failure.get_or_insert(e);
                        }
                    }
                }
            }
            (old, failure, s.snapshot().to_string())
        };
        if let Some(e) = failure {
            return Err(Status::failed_precondition(e));
        }
        // WAN disconnect (Podman call) runs after the lock is released.
        if let Some(old) = old {
            wan::detach(&old.requirements).map_err(Status::failed_precondition)?;
        }
        Ok(Response::new(QosState { json }))
    }
    // Return the latest verified snapshot without changing the kernel.
    async fn get_state(&self, r: Request<StateRequest>) -> Result<Response<QosState>, Status> {
        permit(&r)?;
        let s = self
            .0
            .lock()
            .map_err(|_| Status::internal("QoS lock poisoned"))?;
        Ok(Response::new(QosState {
            json: s.snapshot().to_string(),
        }))
    }
}
