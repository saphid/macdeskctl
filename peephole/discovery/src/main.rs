//! Serve the common MCP handshake from the installed release's snapshot.
//! Anything outside that subset goes to the original server.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::Command,
};

// At most 8 KiB of handshake/partial frame and 4 KiB of read-ahead.
// The rest stays on stdin. Never wait for a reader that cannot run until exec.
const PREFIX: usize = 8192;
fn handoff(mut python: Command, count: usize, data: &[u8]) -> io::Result<()> {
    let (reader, mut writer) = io::pipe()?;
    let fd = reader.as_raw_fd();
    // Only the private read end survives exec. Fail closed on a short transfer.
    unsafe {
        if libc::fcntl(fd, libc::F_SETFD, 0) < 0
            || libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    writer.write_all(data)?;
    drop(writer);
    Err(python.arg(fd.to_string()).arg(count.to_string()).exec())
}

fn verified_snapshot(root: &std::path::Path) -> Option<Value> {
    // CommonCrypto is part of libSystem on both supported architectures.
    unsafe extern "C" {
        fn CC_SHA256(data: *const u8, len: u32, digest: *mut u8) -> *mut u8;
    }
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("installed.json")).ok()?).ok()?;
    let data = fs::read(root.join("discovery.json")).ok()?;
    let mut digest = [0u8; 32];
    // The input is valid for len bytes and SHA-256 writes exactly 32 bytes.
    unsafe {
        CC_SHA256(
            data.as_ptr(),
            data.len().try_into().ok()?,
            digest.as_mut_ptr(),
        );
    }
    let hex: String = digest.iter().map(|v| format!("{v:02x}")).collect();
    if manifest["files"]["discovery.json"] != hex {
        return None;
    }
    serde_json::from_slice(&data).ok()
}

// Keep richer capability negotiation and extension validation in rmcp.
fn simple_initialize(params: &Value) -> bool {
    let client = &params["clientInfo"];
    params.as_object().is_some_and(|p| p.len() == 3)
        && matches!(
            params["protocolVersion"].as_str(),
            Some("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")
        )
        && client.as_object().is_some_and(|c| c.len() == 2)
        && client["name"].is_string()
        && client["version"].is_string()
        && params["capabilities"].as_object().is_some_and(|caps| {
            caps.iter().all(|(name, value)| match name.as_str() {
                "roots" => value
                    .as_object()
                    .is_some_and(|v| v.iter().all(|(k, b)| k == "listChanged" && b.is_boolean())),
                "experimental" | "sampling" | "elicitation" => value == &json!({}),
                _ => false,
            })
        })
}

fn simple_options(method: &str, params: Option<&Value>) -> bool {
    let Some(params) = params else {
        return true;
    };
    let Some(fields) = params.as_object() else {
        return false;
    };
    fields.iter().all(|(key, value)| match key.as_str() {
        "cursor" => method == "tools/list" && value.is_string(),
        "_meta" => value.as_object().is_some_and(|meta| {
            meta.iter()
                .all(|(k, v)| k == "progressToken" && (v.is_string() || v.is_i64()))
        }),
        _ => false,
    })
}

fn main() -> io::Result<()> {
    let root = std::path::PathBuf::from(env::var_os("HOME").unwrap()).join(".local/share/peephole");
    let mut python = Command::new("/usr/bin/python3");
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("expected one Book name");
        std::process::exit(2);
    }
    match args[0].as_str() {
        "doctor" => return Err(python.arg(root.join("doctor.py")).exec()),
        "-h" | "--help" => {
            println!("peephole-book doctor | forgebook | corebook | relaybook (MCP stdio)");
            return Ok(());
        }
        "forgebook" | "corebook" | "relaybook" => {}
        _ => {
            eprintln!("unknown Book");
            std::process::exit(2);
        }
    }
    python.arg(root.join("launch.py")).arg(&args[0]);
    let mut local = [0u8; 256];
    // Match hostname -s, including the launcher's refusal on unknown hosts.
    if unsafe { libc::gethostname(local.as_mut_ptr().cast(), local.len()) } != 0
        || !matches!(
            local.split(|c| *c == 0 || *c == b'.').next(),
            Some(b"forgebook" | b"corebook" | b"relaybook")
        )
    {
        return Err(python.exec());
    }
    let Some(mut snapshot) = verified_snapshot(&root) else {
        return Err(python.exec());
    };
    let Some(tools) = snapshot["tools/list"]["tools"].as_array_mut() else {
        return Err(python.exec());
    };
    // Match Bridge.process when the client selects among multiple Books.
    for tool in tools {
        let description = tool["description"].as_str().unwrap_or_default();
        tool["description"] = json!(format!("{} shared desktop. {}", args[0], description));
    }
    // Own stdin directly so there is only one read-ahead buffer to transfer.
    let mut input =
        BufReader::with_capacity(4096, unsafe { fs::File::from_raw_fd(libc::STDIN_FILENO) });
    let mut prefix = Vec::new();
    let mut phase = 0;
    loop {
        let offset = prefix.len();
        let limit = (PREFIX - offset) as u64;
        if input.by_ref().take(limit).read_until(b'\n', &mut prefix)? == 0 {
            return Ok(());
        }
        if prefix.len() == PREFIX {
            prefix.extend_from_slice(input.buffer());
            return handoff(python, phase, &prefix);
        }
        // Delegate malformed input to the bridge for its normal JSON-RPC errors.
        let request: Value = serde_json::from_slice(&prefix[offset..]).unwrap_or(Value::Null);
        let method = request["method"].as_str().unwrap_or_default();
        let id = &request["id"];
        let params = &request["params"];
        let valid_id = id.is_string() || id.is_i64();
        let simple = request.as_object().is_some_and(|r| {
            r.keys()
                .all(|k| matches!(k.as_str(), "jsonrpc" | "id" | "method" | "params"))
        });
        match (phase, method, request["jsonrpc"].as_str()) {
            (0, "initialize", Some("2.0")) if simple && valid_id && simple_initialize(params) => {
                snapshot[method]["protocolVersion"] = params["protocolVersion"].clone();
                phase = 1;
            }
            (1, "notifications/initialized", Some("2.0"))
                if simple
                    && request.get("id").is_none()
                    && (request.get("params").is_none()
                        || params.as_object().is_some_and(|p| p.is_empty())) =>
            {
                phase = 2;
                continue;
            }
            (2, "tools/list" | "ping", Some("2.0"))
                if simple && valid_id && simple_options(method, request.get("params")) =>
            {
                prefix.truncate(offset);
            }
            _ => {
                prefix.extend_from_slice(input.buffer());
                return handoff(python, phase, &prefix);
            }
        }
        writeln!(
            io::stdout(),
            "{}",
            json!({"jsonrpc":"2.0","id":id,"result":snapshot[method]})
        )?;
    }
}
