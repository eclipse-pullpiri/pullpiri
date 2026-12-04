/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Attach Models to a `type: wan` Podman network through the restricted Podman gateway.
//! The gateway only allows container/network inspection and network create/connect/disconnect,
//! so this module can never create or delete workloads (NodeAgent keeps that role).
use common::spec::artifact::network::qos::binding::ModelRegistration;
use common::spec::artifact::network::WanNetwork;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::time::Duration;

const API: &str = "/v4.0.0/libpod";

fn socket() -> String {
    std::env::var("PULLPIRI_QOS_PODMAN_SOCKET")
        .unwrap_or_else(|_| "/run/pullpiri-qos/podman-gateway.sock".into())
}

/// Decodes an HTTP chunked body.
pub fn decode_chunked(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(end) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&rest[..end])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok());
        let Some(size) = size else { break };
        if size == 0 || rest.len() < end + 2 + size {
            break;
        }
        out.extend_from_slice(&rest[end + 2..end + 2 + size]);
        rest = &rest[(end + 4 + size).min(rest.len())..];
    }
    out
}

fn request(method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
    let mut stream =
        UnixStream::connect(socket()).map_err(|e| format!("Podman gateway unavailable: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    let payload = body.map(|b| b.to_string()).unwrap_or_default();
    write!(stream, "{method} {API}{path} HTTP/1.1\r\nHost: d\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Invalid Podman response")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("Invalid Podman status")?;
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = decode_chunked(&body);
    }
    // network connect/disconnect reply with plain text ("OK"); keep non-JSON bodies as a string.
    let value = if body.iter().all(|b| b.is_ascii_whitespace()) {
        Value::Null
    } else {
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).trim().into()))
    };
    Ok((status, value))
}

fn ok(status: u16, value: &Value, what: &str) -> Result<(), String> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!(
            "{what} failed ({status}): {}",
            value.get("message").and_then(Value::as_str).unwrap_or("")
        ))
    }
}

/// Creates the WAN Podman network if missing and returns its host bridge interface.
pub fn ensure_network(wan: &WanNetwork) -> Result<String, String> {
    let (mut status, mut value) = request("GET", &format!("/networks/{}/json", wan.name), None)?;
    if status == 404 {
        let body = json!({"name": wan.name, "driver": "bridge",
            "subnets": [{"subnet": wan.subnet, "gateway": wan.gateway}]});
        let (created, reply) = request("POST", "/networks/create", Some(&body))?;
        ok(created, &reply, "WAN network create")?;
        (status, value) = request("GET", &format!("/networks/{}/json", wan.name), None)?;
    }
    ok(status, &value, "WAN network inspect")?;
    let subnets = value["subnets"].as_array().cloned().unwrap_or_default();
    if !subnets.iter().any(|s| s["subnet"] == wan.subnet.as_str()) {
        return Err(format!(
            "Existing Podman network '{}' does not match the WAN subnet",
            wan.name
        ));
    }
    value["network_interface"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "WAN bridge interface unknown".into())
}
struct Container {
    id: String,
    pid: i64,
    wan_ip: Option<String>,
}

/// Finds the running container NodeAgent created for the Model (tracking label set by ActionController).
fn find_container(model_id: &str, wan: &WanNetwork) -> Result<Option<Container>, String> {
    let filter =
        format!("%7B%22label%22%3A%5B%22io.pullpiri.annotations.model%3D{model_id}%22%5D%7D");
    let (status, list) = request("GET", &format!("/containers/json?filters={filter}"), None)?;
    ok(status, &list, "Container lookup")?;
    let ids: Vec<String> = list
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|c| c["Id"].as_str().map(String::from))
        .collect();
    if ids.len() > 1 {
        return Err(format!(
            "Model '{model_id}' has {} running containers",
            ids.len()
        ));
    }
    let Some(id) = ids.into_iter().next() else {
        return Ok(None);
    };
    let (status, info) = request("GET", &format!("/containers/{id}/json"), None)?;
    ok(status, &info, "Container inspect")?;
    let pid = info["State"]["Pid"]
        .as_i64()
        .filter(|p| *p > 0)
        .ok_or("Model container is not running")?;
    let wan_ip = info["NetworkSettings"]["Networks"][&wan.name]["IPAddress"]
        .as_str()
        .filter(|ip| !ip.is_empty())
        .map(String::from);
    Ok(Some(Container { id, pid, wan_ip }))
}

fn netns(pid: i64, args: &[&str]) -> Result<String, String> {
    let output = Command::new("nsenter")
        .args(["-t", &pid.to_string(), "-n", "ip"])
        .args(args)
        .output()
        .map_err(|e| format!("nsenter failed: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into())
}

/// Internet traffic leaves through the WAN gateway; vehicle-network subnets keep their link routes on eth0.
fn route_default_via_wan(pid: i64, gateway: &str) -> Result<(), String> {
    let wanted = format!("default via {gateway} ");
    for _ in 0..4 {
        let routes = netns(pid, &["-4", "route", "show", "default"])?;
        let lines: Vec<&str> = routes.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.len() == 1 && lines[0].starts_with(&wanted) {
            return Ok(());
        }
        if lines.is_empty() {
            break;
        }
        netns(pid, &["-4", "route", "del", "default"])?;
    }
    netns(pid, &["-4", "route", "replace", "default", "via", gateway])?;
    Ok(())
}

pub struct Attachment {
    pub ip: String,
    pub bridge: String,
}

/// Ensures the Model is connected to its WAN network with WAN as the default route; idempotent.
/// `wait` polls briefly for a container that NodeAgent is still starting (registration path only).
pub fn attach(r: &ModelRegistration, wait: bool) -> Result<Attachment, String> {
    let bridge = ensure_network(&r.network)?;
    let mut found = None;
    for _ in 0..if wait { 40 } else { 1 } {
        found = find_container(&r.model_id, &r.network)?;
        if found.is_some() || !wait {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let mut container =
        found.ok_or_else(|| format!("Running container for Model '{}' not found", r.model_id))?;
    if container.wan_ip.is_none() {
        let (status, reply) = request(
            "POST",
            &format!("/networks/{}/connect", r.network.name),
            Some(&json!({"container": container.id})),
        )?;
        ok(status, &reply, "WAN connect")?;
        container = find_container(&r.model_id, &r.network)?
            .ok_or("Model container disappeared during WAN connect")?;
    }
    let ip = container
        .wan_ip
        .ok_or("Model has no WAN IP after connect")?;
    route_default_via_wan(container.pid, &r.network.gateway)?;
    Ok(Attachment { ip, bridge })
}

/// Disconnects the Model from WAN; a container that is already gone is not an error.
pub fn detach(r: &ModelRegistration) -> Result<(), String> {
    let Some(container) = find_container(&r.model_id, &r.network)? else {
        return Ok(());
    };
    if container.wan_ip.is_none() {
        return Ok(());
    }
    let (status, reply) = request(
        "POST",
        &format!("/networks/{}/disconnect", r.network.name),
        Some(&json!({"Container": container.id})),
    )?;
    ok(status, &reply, "WAN disconnect")
}

#[cfg(test)]
mod tests {
    #[test]
    fn chunked_bodies_are_decoded() {
        assert_eq!(
            super::decode_chunked(b"4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n"),
            b"{\"a\":1}"
        );
    }
}
