use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

#[test]
fn discovery_is_offline_and_bad_calls_leave_session_usable() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_macdeskctl"))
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
        "macdeskctl"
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
    let output = Command::new(env!("CARGO_BIN_EXE_macdeskctl"))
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

#[test]
fn profile_upgrade_prefers_new_file_and_never_merges() {
    let root = std::env::temp_dir().join(format!("macdeskctl-profiles-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let hosts = || {
        Command::new(env!("CARGO_BIN_EXE_macdeskctl"))
            .env("HOME", &root)
            .arg("hosts")
            .output()
            .unwrap()
    };
    let write = |name: &str, data: &str| {
        let dir = root.join(".config").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hosts.json"), data).unwrap();
    };
    write(
        "bookscreen",
        r#"{"old":{"address":"localhost","credential":"keychain:test"}}"#,
    );
    assert_eq!(hosts().stdout, b"[\"old\"]\n");
    write("macdeskctl", "{}");
    assert_eq!(hosts().stdout, b"[]\n");
    write("macdeskctl", "invalid");
    assert!(!hosts().status.success());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn immediately_reopen_after_worker_error() {
    let root = std::env::temp_dir().join(format!("md-{}", std::process::id()));
    let dir = root.join(".config/macdeskctl");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("hosts.json"),
        r#"{"studio":{"address":"127.0.0.1","credential":"invalid"}}"#,
    )
    .unwrap();
    for _ in 0..5 {
        let result = Command::new(env!("CARGO_BIN_EXE_macdeskctl"))
            .env("HOME", &root)
            .env_remove("MACDESKCTL_HOST")
            .env_remove("BOOKSCREEN_HOST")
            .args(["studio", "status"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains("op://VAULT/ITEM"), "{error}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cold_text_wait_budget_includes_provider_startup() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let root = std::path::Path::new("/tmp").join(format!("mdwait-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let dir = root.join(".config/macdeskctl");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("hosts.json"),
        r#"{"slow":{"address":"localhost","credential":"op://test/fake"}}"#,
    )
    .unwrap();
    let helper = root.join(".local/bin/op-agent");
    std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
    std::fs::write(&helper, "#!/bin/sh\nexec sleep 5\n").unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let now = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_macdeskctl"))
        .env("HOME", &root)
        .env_remove("MACDESKCTL_HOST")
        .env_remove("BOOKSCREEN_HOST")
        .args(["slow", "wait-text", "absent", "--timeout-ms", "150"])
        .output()
        .unwrap();
    assert!(now.elapsed() < Duration::from_secs(3));
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("Text condition timed out"), "{message}");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ssh_rejects_unsafe_routes_before_provider_lookup() {
    for (address, ssh) in [("127.0.0.1", "-Fbad"), ("studio.local", "studio")] {
        let profile = serde_json::from_value(serde_json::json!({
            "address": address, "ssh": ssh, "credential": "invalid"
        }))
        .unwrap();
        let err = macdeskctl::Mac::from_profile(profile).await.err().unwrap();
        assert!(err.to_string().contains("SSH"), "{err}");
    }
}
