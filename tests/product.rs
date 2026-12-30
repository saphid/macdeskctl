use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

#[test]
fn discovery_is_offline_and_bad_calls_leave_session_usable() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bookscreen"))
        .arg("mcp")
        .env_remove("HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut call = |id, method: &str, params: Value| {
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        )
        .unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], id);
        reply["result"].clone()
    };
    assert_eq!(
        call(1, "initialize", json!({"protocolVersion":"2025-06-18"}))["serverInfo"]["name"],
        "bookscreen"
    );
    let tools = call(2, "tools/list", json!({}));
    assert_eq!(tools["tools"].as_array().unwrap().len(), 20);
    assert_eq!(
        call(
            3,
            "tools/call",
            json!({"name":"click","arguments":{"x":0,"y":0}})
        )["isError"],
        true
    );
    assert_eq!(call(4, "ping", json!({})), json!({}));
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn raw_password_arguments_are_rejected() {
    let output = Command::new(env!("CARGO_BIN_EXE_bookscreen"))
        .args([
            "connect",
            "mini.local",
            "--user",
            "test",
            "--password",
            "example",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
}
