//! Drives the real binary over stdio: initialize, list tools, call `whois` on a port this
//! test holds, and `list_ports`. Guards against protocol drift in `rmcp` and against the
//! server hanging when the client closes stdin.

// Integration-test helpers are not under `cfg(test)`, so clippy's tests exemption misses
// them; tests may panic on unexpected states (CLAUDE.md).
#![allow(clippy::expect_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

fn rpc(id: u64, method: &str, params: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// Spawn the server, send every message, close stdin, and collect the JSON responses.
/// The server must exit on its own once stdin reaches EOF.
fn run_session(messages: &[String]) -> Vec<Value> {
    run_session_in(messages, &Sandbox::none())
}

/// A temporary home, config dir, and project folder, so a test never reads this
/// machine's real agent data. Everything under it is hand-written.
struct Sandbox {
    root: Option<PathBuf>,
}

impl Sandbox {
    fn none() -> Self {
        Self { root: None }
    }

    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("ym-mcp-stdio-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "config", "data", "home/work/app"] {
            std::fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        Self { root: Some(root) }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.as_ref().expect("sandbox").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    fn apply(&self, cmd: &mut Command) {
        let Some(root) = &self.root else { return };
        let home = root.join("home");
        for (key, value) in [
            ("HOME", home.clone()),
            ("USERPROFILE", home.clone()),
            ("CLAUDE_CONFIG_DIR", home.join(".claude")),
            ("CODEX_HOME", home.join(".codex")),
            ("GEMINI_CLI_HOME", home.clone()),
            ("XDG_CONFIG_HOME", home.join(".config")),
            ("XDG_DATA_HOME", home.join(".local/share")),
            ("XDG_CACHE_HOME", home.join(".cache")),
            ("PI_CODING_AGENT_DIR", home.join(".pi/agent")),
            ("PI_CODING_AGENT_SESSION_DIR", home.join(".pi/sessions")),
            ("QWEN_HOME", home.join(".qwen")),
            ("QWEN_RUNTIME_DIR", home.join(".qwen/run")),
            ("KIMI_CODE_HOME", home.join(".kimi-code")),
            ("APPDATA", home.join("AppData/Roaming")),
            ("LOCALAPPDATA", home.join("AppData/Local")),
            ("YARDMASTER_CONFIG_DIR", root.join("config")),
            ("YARDMASTER_DATA_DIR", root.join("data")),
        ] {
            cmd.env(key, value);
        }
        cmd.current_dir(root.join("home/work/app"));
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Some(root) = &self.root {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

fn run_session_in(messages: &[String], sandbox: &Sandbox) -> Vec<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yardmaster-mcp"));
    sandbox.apply(&mut command);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn yardmaster-mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");

    // Safety net: never let a broken server hang the test suite.
    let pid = child.id();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(30));
        let _ = Command::new(if cfg!(windows) { "taskkill" } else { "kill" })
            .args(if cfg!(windows) {
                vec!["/PID".to_string(), pid.to_string(), "/F".to_string()]
            } else {
                vec!["-9".to_string(), pid.to_string()]
            })
            .output();
    });

    for m in messages {
        writeln!(stdin, "{m}").expect("write");
    }
    stdin.flush().expect("flush");
    drop(stdin);

    let responses: Vec<Value> = BufReader::new(stdout)
        .lines()
        .map(|l| l.expect("read line"))
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(&l).expect("json line"))
        .collect();
    let status = child.wait().expect("wait");
    assert!(status.success(), "server exited with {status}");
    responses
}

fn by_id(responses: &[Value], id: u64) -> &Value {
    responses
        .iter()
        .find(|r| r["id"] == json!(id))
        .unwrap_or_else(|| panic!("no response with id {id}: {responses:?}"))
}

#[test]
fn handshake_list_tools_and_call() {
    let held = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = held.local_addr().expect("addr").port();

    let messages = [
        rpc(
            1,
            "initialize",
            &json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "yardmaster-test", "version": "0" }
            }),
        ),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        rpc(2, "tools/list", &json!({})),
        rpc(
            3,
            "tools/call",
            &json!({ "name": "whois", "arguments": { "port": port } }),
        ),
        rpc(
            4,
            "tools/call",
            &json!({ "name": "list_ports", "arguments": {} }),
        ),
        rpc(
            5,
            "tools/call",
            &json!({ "name": "get_free_port", "arguments": { "from": port, "to": port.saturating_add(50) } }),
        ),
    ];
    let responses = run_session(&messages);
    let by_id = |id: u64| by_id(&responses, id);

    let init = by_id(1);
    assert_eq!(init["result"]["serverInfo"]["name"], "yardmaster");
    assert!(init["result"]["instructions"]
        .as_str()
        .is_some_and(|s| s.contains("kill_port")));

    let tools: Vec<&str> = by_id(2)["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for expected in [
        "list_ports",
        "whois",
        "get_free_port",
        "kill_port",
        "wait_for_port",
        "my_footprint",
        "get_config",
        "audit_session",
        "check_secrets",
        "check_rules",
        "check_skills",
        "doctor",
        "get_limits",
        "disk_footprint",
        "search_history",
    ] {
        assert!(
            tools.contains(&expected),
            "missing tool {expected}: {tools:?}"
        );
    }
    let kill = by_id(2)["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|t| t["name"] == "kill_port")
        .expect("kill_port");
    assert_eq!(kill["annotations"]["destructiveHint"], json!(true));

    let whois = &by_id(3)["result"]["structuredContent"];
    assert_eq!(whois["listening"], json!(true));
    assert_eq!(whois["listener"]["pid"], json!(std::process::id()));
    assert_eq!(whois["listener"]["port"], json!(port));
    // Who the caller is depends on where the test runs (inside an agent session or not),
    // so only the shape is fixed.
    assert!(KINDS.contains(&whois["verdict"]["kind"].as_str().expect("verdict kind")));
    assert_eq!(whois["verdict"]["pid"], json!(std::process::id()));

    let list = &by_id(4)["result"]["structuredContent"];
    assert!(list["ports"].is_array());
    assert!(list["notes"].is_array());

    let free = &by_id(5)["result"]["structuredContent"];
    let got = free["port"].as_u64().expect("port");
    assert_ne!(got, u64::from(port), "must skip the port this test holds");
    assert!(
        free.get("preferred").is_none(),
        "no stable_for, no preferred"
    );
    assert!(free.get("running_here").is_none());
}

/// A port nobody holds, away from the ephemeral range the other test draws from.
fn unused_port() -> u16 {
    let start = 20_000 + u16::try_from(std::process::id() % 5_000).expect("fits");
    (start..start + 1_000)
        .find(|port| TcpListener::bind(("127.0.0.1", *port)).is_ok())
        .expect("an unused port")
}

#[test]
fn whois_gives_a_verdict_and_get_free_port_a_stable_port() {
    let held = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = held.local_addr().expect("addr").port();
    let idle_port = unused_port();
    let stable = json!({
        "from": port, "to": port.saturating_add(50), "stable_for": env!("CARGO_MANIFEST_DIR")
    });

    let messages = [
        rpc(
            1,
            "initialize",
            &json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "yardmaster-test", "version": "0" }
            }),
        ),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        rpc(
            2,
            "tools/call",
            &json!({ "name": "whois", "arguments": { "port": port } }),
        ),
        rpc(
            3,
            "tools/call",
            &json!({ "name": "whois", "arguments": { "port": idle_port } }),
        ),
        rpc(
            4,
            "tools/call",
            &json!({ "name": "get_free_port", "arguments": stable }),
        ),
        rpc(
            5,
            "tools/call",
            &json!({ "name": "get_free_port", "arguments": stable }),
        ),
    ];
    let responses = run_session(&messages);
    let result = |id: u64| &by_id(&responses, id)["result"]["structuredContent"];

    // Held by this test: a full verdict. Who the caller is depends on where the test runs
    // (inside an agent session or not), so kind and action are only checked to be known.
    let verdict = &result(2)["verdict"];
    assert!(KINDS.contains(&verdict["kind"].as_str().expect("kind")));
    assert!(ACTIONS.contains(&verdict["action"].as_str().expect("action")));
    assert_eq!(verdict["port"], json!(port));
    assert_eq!(verdict["pid"], json!(std::process::id()));
    assert!(verdict["message"]
        .as_str()
        .is_some_and(|m| m.contains(&port.to_string())));
    assert!(verdict["same_project"].is_boolean());

    // Nothing there: free, bind it, no alternative needed.
    let idle = result(3);
    assert_eq!(idle["listening"], json!(false));
    assert_eq!(idle["verdict"]["kind"], json!("free"));
    assert_eq!(idle["verdict"]["action"], json!("bind"));
    assert!(idle["verdict"]["alternative"].is_null());

    // `stable_for` is deterministic: two calls give the same port, inside the range.
    let (first, second) = (result(4), result(5));
    assert_eq!(first, second);
    let range = u64::from(port)..=u64::from(port.saturating_add(50));
    assert!(range.contains(&first["port"].as_u64().expect("stable port")));
    assert!(range.contains(&first["preferred"].as_u64().expect("preferred")));
    assert!(first["running_here"].is_boolean());
}

const KINDS: [&str; 8] = [
    "free",
    "unbindable",
    "own_session",
    "other_live_session",
    "ended_session",
    "protected",
    "other_user",
    "human",
];
const ACTIONS: [&str; 4] = ["bind", "reuse", "stop_then_retry", "use_another_port"];

fn handshake() -> Vec<String> {
    vec![
        rpc(
            1,
            "initialize",
            &json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "yardmaster-test", "version": "0" }
            }),
        ),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
    ]
}

fn call(id: u64, name: &str, arguments: &Value) -> String {
    rpc(
        id,
        "tools/call",
        &json!({ "name": name, "arguments": arguments }),
    )
}

fn tool_names(responses: &[Value], id: u64) -> Vec<String> {
    by_id(responses, id)["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn disabled_tools_in_the_config_are_not_offered_or_callable() {
    let sandbox = Sandbox::new("disabled");
    sandbox.write(
        "config/config.json",
        r#"{ "mcp": { "disabled_tools": ["kill_port", "not_a_tool"] } }"#,
    );
    let mut messages = handshake();
    messages.push(rpc(2, "tools/list", &json!({})));
    messages.push(call(3, "kill_port", &json!({ "port": 59_999 })));
    messages.push(call(4, "whois", &json!({ "port": 59_999 })));
    let responses = run_session_in(&messages, &sandbox);

    let names = tool_names(&responses, 2);
    assert!(!names.iter().any(|n| n == "kill_port"), "{names:?}");
    assert!(names.iter().any(|n| n == "whois"));
    assert!(names.iter().any(|n| n == "doctor"));

    let killed = by_id(&responses, 3);
    assert!(
        killed.get("error").is_some() || killed["result"]["isError"] == json!(true),
        "kill_port must fail as unknown: {killed}"
    );
    assert!(by_id(&responses, 4)["result"]["structuredContent"]["verdict"].is_object());
}

#[test]
fn check_tools_read_an_isolated_home_and_never_return_values() {
    // A made-up key, only for this test's temporary project.
    const FAKE_VALUE: &str = "k3j9Zq81xVb7Lw2Mn5Pd0Tr4Yc6Hs";
    let sandbox = Sandbox::new("checks");
    sandbox.write(
        "home/work/app/.mcp.json",
        &format!(
            r#"{{ "mcpServers": {{ "demo": {{ "command": "node", "env": {{ "API_KEY": "{FAKE_VALUE}" }} }} }} }}"#
        ),
    );
    sandbox.write(
        "home/work/app/CLAUDE.md",
        "# Rules\nuse tabs\nrun the tests\n",
    );
    sandbox.write("home/work/app/AGENTS.md", "# Rules\nuse spaces\n");
    sandbox.write("home/.agents/skills/bad/SKILL.md", "no front matter here\n");

    let mut messages = handshake();
    messages.push(call(2, "doctor", &json!({})));
    messages.push(call(3, "check_rules", &json!({})));
    messages.push(call(4, "check_skills", &json!({})));
    messages.push(call(5, "check_secrets", &json!({})));
    messages.push(call(
        6,
        "check_secrets",
        &json!({ "scope": "session", "session_id": "no-such-session" }),
    ));
    messages.push(call(7, "get_limits", &json!({})));
    messages.push(call(8, "search_history", &json!({ "query": "anything" })));
    messages.push(call(9, "search_history", &json!({ "query": "x" })));
    messages.push(call(10, "check_secrets", &json!({ "scope": "everything" })));
    let responses = run_session_in(&messages, &sandbox);
    let result = |id: u64| &by_id(&responses, id)["result"]["structuredContent"];

    let doctor = result(2);
    assert!(["ok", "attention"].contains(&doctor["status"].as_str().expect("status")));
    assert!(doctor["findings"].is_array());
    assert!(
        doctor["counts"]["config_credentials"]
            .as_u64()
            .expect("count")
            >= 1
    );
    assert!(doctor["counts"]["rules_drifted"].as_u64().expect("count") >= 1);
    assert_eq!(doctor["status"], json!("attention"));

    let rules = result(3);
    assert!(rules["drifted"].as_u64().expect("drifted") >= 1);
    let drift = rules["drift"]
        .as_array()
        .expect("drift")
        .iter()
        .find(|d| d["state"] == "different")
        .expect("a differing pair");
    assert!(drift["fix"]["command"]
        .as_str()
        .is_some_and(|c| c.starts_with("yardmaster rules fix ") && c.ends_with(" --yes")));
    assert!(drift["fix"]["diff"].is_array());
    assert_eq!(
        std::fs::read_to_string(sandbox.path("home/work/app/CLAUDE.md")).expect("read"),
        "# Rules\nuse tabs\nrun the tests\n",
        "check_rules must not change files"
    );

    let skills = result(4);
    assert_eq!(skills["skills"], json!(1));
    assert!(skills["issues"].is_array());
    assert!(skills["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .any(|i| i["code"] == "invalid" && i["skill"] == "bad"));

    let secrets = result(5);
    assert_eq!(secrets["scope"], json!("config"));
    assert_eq!(secrets["found"], json!(true));
    let creds = secrets["credentials"].as_array().expect("credentials");
    assert!(!creds.is_empty(), "{secrets}");
    let first = &creds[0];
    for key in ["kind", "confidence", "fingerprint", "preview", "places"] {
        assert!(first.get(key).is_some(), "missing {key}: {first}");
    }
    assert!(first["places"][0]["line"].is_u64());

    let session = result(6);
    assert_eq!(session["scope"], json!("session"));
    assert_eq!(session["found"], json!(false));
    assert_eq!(session["credentials"], json!([]));

    let limits = result(7);
    assert!(limits["agents"].is_array());
    assert!(limits["missing"].is_array());

    let history = result(8);
    assert_eq!(history["total"], json!(0));
    assert_eq!(history["sessions"], json!([]));
    assert!(
        by_id(&responses, 9).get("error").is_some(),
        "query too short"
    );
    assert!(
        by_id(&responses, 10).get("error").is_some(),
        "unknown scope"
    );

    // No response anywhere carries the credential value.
    let everything = serde_json::to_string(&responses).expect("json");
    assert!(!everything.contains(FAKE_VALUE));
    let _ = Path::new("");
}

#[test]
fn invalid_ports_and_overlong_queries_are_rejected() {
    let sandbox = Sandbox::new("invalid");
    let mut messages = handshake();
    messages.push(call(2, "whois", &json!({ "port": 0 })));
    messages.push(call(3, "kill_port", &json!({ "port": 0 })));
    messages.push(call(4, "get_free_port", &json!({ "from": 0, "to": 100 })));
    messages.push(call(
        5,
        "search_history",
        &json!({ "query": "a".repeat(600) }),
    ));
    let responses = run_session_in(&messages, &sandbox);

    for id in [2, 3, 4, 5] {
        let resp = by_id(&responses, id);
        assert!(
            resp.get("error").is_some(),
            "expected invalid_params error for call {id}: {resp}"
        );
    }
}
