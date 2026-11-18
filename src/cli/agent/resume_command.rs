//! Local native-plan query. Never opens a socket or reads client state.
use crate::agent_resume::{self, AgentSessionRef, AgentSessionRefKind};
use serde::Deserialize;
use std::io::{self, Read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    source: String,
    agent: String,
    kind: String,
    value: String,
}

fn reject(code: &str, message: &str) -> io::Result<i32> {
    eprintln!(
        "{}",
        serde_json::json!({"version": 1, "error": {"code": code, "message": message}})
    );
    Ok(2)
}

pub(super) fn run() -> io::Result<i32> {
    let mut input = Vec::new();
    if io::stdin().take(16385).read_to_end(&mut input).is_err() || input.len() > 16384 {
        return reject(
            "malformed_request",
            "Expected one JSON reference, at most 16384 bytes",
        );
    }
    let reference: Reference = match serde_json::from_slice(&input) {
        Ok(value) => value,
        Err(_) => {
            return reject(
                "malformed_request",
                "Expected source, agent, kind and value strings",
            )
        }
    };
    let kind = match reference.kind.as_str() {
        "id" => AgentSessionRefKind::Id,
        "path" => AgentSessionRefKind::Path,
        _ => return reject("unsupported_reference", "Unknown reference kind"),
    };
    let valid = match kind {
        AgentSessionRefKind::Id => AgentSessionRef::id(reference.value.clone()),
        AgentSessionRefKind::Path => AgentSessionRef::path(reference.value.clone()),
    };
    // Native plans may split composite IDs at a colon into separate operands.
    // Conservatively reject option-like components before planning, regardless
    // of client. This affects only the query, never automatic restoration.
    let option_like_id = kind == AgentSessionRefKind::Id
        && reference.value.split(":").any(|part| part.starts_with("-"));
    if valid.is_none() || option_like_id {
        return reject("invalid_reference", "Invalid reference value");
    }
    let Some(saved) = agent_resume::session_ref_from_snapshot(
        &reference.source,
        &reference.agent,
        kind,
        &reference.value,
    ) else {
        return reject(
            "unsupported_reference",
            "Unsupported source, agent or reference combination",
        );
    };
    let Some(plan) = agent_resume::plan(&saved.source, &saved.agent, &saved.session_ref) else {
        return reject(
            "unsupported_reference",
            "No native recovery plan for this reference",
        );
    };
    let Some(client) = crate::detect::parse_agent_label(&plan.agent) else {
        return reject(
            "unsupported_reference",
            "Native recovery client has no managed kind",
        );
    };
    println!(
        "{}",
        serde_json::json!({"version": 1, "kind": crate::detect::agent_label(client), "argv": plan.argv})
    );
    Ok(0)
}
