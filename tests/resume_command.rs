use std::io::Write;
use std::process::{Command, Stdio};

fn query(input: &[u8]) -> std::process::Output {
    static SEQUENCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let home = std::env::temp_dir().join(format!(
        "herdr-query-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));

    std::fs::create_dir_all(&home).unwrap();
    // No socket/pane, real history or installed client is available.
    std::fs::write(home.join("config-sentinel"), b"synthetic-config").unwrap();
    std::fs::write(home.join("history-sentinel"), b"synthetic-history").unwrap();
    let before = snapshot(&home);
    let mut child = Command::new(env!("CARGO_BIN_EXE_herdr"))
        .args(["agent", "resume-command"])
        .env_clear()
        .env("PATH", home.join("empty-bin"))
        .env("TMPDIR", &home)
        .env("CODEX_HOME", home.join("codex"))
        .env("CLAUDE_CONFIG_DIR", home.join("claude"))
        .env("PI_CODING_AGENT_DIR", home.join("pi"))
        .env("OMP_CONFIG_DIR", home.join("omp"))
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home.join("runtime"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(snapshot(&home), before, "query changed isolated state");
    out
}

#[test]
fn codex_exact_reference_without_server() {
    let out = query(br#"{"source":"herdr:codex","agent":"codex","kind":"id","value":"saved-id"}"#);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        result,
        serde_json::json!({"version":1,"kind":"codex","argv":["codex","resume","saved-id"]})
    );
}

#[test]
fn option_like_id_never_becomes_latest_recovery() {
    let out = query(br#"{"source":"herdr:codex","agent":"codex","kind":"id","value":"--last"}"#);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["code"], "invalid_reference");
}

fn snapshot(path: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            entries.push((p.clone(), Vec::new()));
            entries.extend(snapshot(&p));
        } else {
            entries.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
    entries.sort();
    entries
}

#[test]
fn native_commands_preserve_each_clients_reference_and_argument_boundaries() {
    // Literal expectations from upstream native recovery semantics, not the planner.
    for (source, agent, kind, value, argv) in [
        (
            "herdr:claude",
            "claude",
            "id",
            "saved-id",
            vec!["claude", "--resume", "saved-id"],
        ),
        (
            "herdr:pi",
            "pi",
            "path",
            "/synthetic project/session.jsonl",
            vec!["pi", "--session", "/synthetic project/session.jsonl"],
        ),
        (
            "herdr:omp",
            "omp",
            "path",
            "/synthetic project/session.jsonl",
            vec!["omp", "--resume=/synthetic project/session.jsonl"],
        ),
        (
            "herdr:antigravity_cli",
            "agy",
            "id",
            "saved-id",
            vec!["agy", "--conversation", "saved-id"],
        ),
        (
            "herdr:pi",
            "pi",
            "id",
            "prefix-id",
            vec!["pi", "--session", "prefix-id"],
        ),
        (
            "herdr:omp",
            "omp",
            "id",
            "prefix-id",
            vec!["omp", "--resume=prefix-id"],
        ),
    ] {
        let out = query(
            serde_json::json!({"source":source,"agent":agent,"kind":kind,"value":value})
                .to_string()
                .as_bytes(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty());
        let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            result,
            serde_json::json!({"version":1,"kind":agent,"argv":argv})
        );
    }
}

#[test]
fn invalid_or_unsupported_references_fail_without_echoing_input() {
    for (input, code) in [
        (b"not-json".as_slice(), "malformed_request"),
        (br#"{"source":"herdr:codex"}"#, "malformed_request"),
        (br#"{"source":"herdr:codex","agent":"codex","kind":"id","value":null}"#, "malformed_request"),
        (br#"{"source":"herdr:codex","agent":"codex","kind":"id","value":"secret-marker","extra":true}"#, "malformed_request"),
        (br#"{"source":"herdr:codex","agent":"codex","kind":"id","value":""}"#, "invalid_reference"),
        (br#"{"source":"herdr:pi","agent":"pi","kind":"path","value":"relative/secret-marker"}"#, "invalid_reference"),
        (br#"{"source":"herdr:codex","agent":"codex","kind":"id","value":"secret-marker\n"}"#, "invalid_reference"),
        (br#"{"source":"custom","agent":"codex","kind":"id","value":"secret-marker"}"#, "unsupported_reference"),
        (br#"{"source":"herdr:codex","agent":"claude","kind":"id","value":"secret-marker"}"#, "unsupported_reference"),
        (br#"{"source":"herdr:future","agent":"future","kind":"id","value":"secret-marker"}"#, "unsupported_reference"),
        (br#"{"source":"herdr:codex","agent":"codex","kind":"path","value":"/secret-marker"}"#, "unsupported_reference"),
        (br#"{"source":"herdr:codex","agent":"codex","kind":"url","value":"secret-marker"}"#, "unsupported_reference"),
        (br#"{"source":"herdr:agy","agent":"agy","kind":"id","value":"secret-marker"}"#, "unsupported_reference"),
        (br#"{"source":"herdr:antigravity_cli","agent":"antigravity","kind":"id","value":"secret-marker"}"#, "unsupported_reference"),
    ] {
        let out = query(input);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("secret-marker"));
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["version"], 1);
        assert_eq!(error["error"]["code"], code);
    }
    for (kind, value, code) in [
        ("id", "s".repeat(513), "invalid_reference"),
        (
            "path",
            format!("/{}", "s".repeat(4096)),
            "invalid_reference",
        ),
        ("id", "s".repeat(17000), "malformed_request"),
    ] {
        let out = query(
            serde_json::json!({"source":"herdr:pi","agent":"pi","kind":kind,"value":value})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["code"], code);
    }
}

#[test]
fn transformed_composite_ids_cannot_supply_options_as_operands() {
    for value in [
        "default:--help",
        "default:-h",
        "default:--continue",
        "default:--",
    ] {
        let out = query(
            serde_json::json!({"source":"herdr:letta","agent":"letta","kind":"id","value":value})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(out.status.code(), Some(2), "unsafe composite ID accepted");
        assert!(out.stdout.is_empty());
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["code"], "invalid_reference");
    }
    let out = query(
        br#"{"source":"herdr:letta","agent":"letta","kind":"id","value":"default:saved-agent"}"#,
    );
    assert!(out.status.success());
    let plan: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        plan,
        serde_json::json!({"version":1,"kind":"letta","argv":["letta","--conversation","default","--agent","saved-agent"]})
    );
}
