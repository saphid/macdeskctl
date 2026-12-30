//! Serve the common MCP handshake from the installed release's snapshot.
//! Anything outside that subset goes to the original server.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::Command,
};

// Keep the client PID and original stdin. A transient writer supplies the handshake,
// pending frame and any read-ahead, even if together they exceed pipe capacity.
// Tool arguments never appear in argv, the environment or a named file.
fn handoff(mut python: Command, count: usize, data: &[u8]) -> io::Result<()> {
    let (reader, writer) = io::pipe()?;
    let fd = reader.as_raw_fd();
    // Single-threaded. The child uses only close, write and _exit after fork.
    unsafe {
        if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
            return Err(io::Error::last_os_error());
        }
        match libc::fork() {
            -1 => Err(io::Error::last_os_error()),
            0 => {
                libc::close(fd);
                let mut rest = data;
                while !rest.is_empty() {
                    let n = libc::write(writer.as_raw_fd(), rest.as_ptr().cast(), rest.len());
                    if n <= 0 {
                        libc::_exit(1);
                    }
                    rest = &rest[n as usize..];
                }
                libc::_exit(0);
            }
            pid => {
                drop(writer);
                Err(python
                    .arg(fd.to_string())
                    .arg(pid.to_string())
                    .arg(count.to_string())
                    .exec())
            }
        }
    }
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
    let mut snapshot: Value = serde_json::from_slice(&fs::read(root.join("discovery.json"))?)?;
    // Match Bridge.process when the client selects among multiple Books.
    for tool in snapshot["tools/list"]["tools"].as_array_mut().unwrap() {
        let description = tool["description"].as_str().unwrap_or_default();
        tool["description"] = json!(format!("{} shared desktop. {}", args[0], description));
    }
    // Own stdin directly so there is only one read-ahead buffer to transfer.
    let mut input = BufReader::new(unsafe { fs::File::from_raw_fd(libc::STDIN_FILENO) });
    let mut prefix = Vec::new();
    let mut phase = 0;
    loop {
        let offset = prefix.len();
        if input.read_until(b'\n', &mut prefix)? == 0 {
            return Ok(());
        }
        // Delegate malformed input to the bridge for its normal JSON-RPC errors.
        let request: Value = serde_json::from_slice(&prefix[offset..]).unwrap_or(Value::Null);
        let method = request["method"].as_str().unwrap_or_default();
        let id = &request["id"];
        let params = &request["params"];
        let valid_id = id.is_string() || id.is_i64();
        let version = params["protocolVersion"].as_str();
        match (phase, method, request["jsonrpc"].as_str()) {
            (0, "initialize", Some("2.0"))
                if valid_id
                    && matches!(
                        version,
                        Some("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")
                    )
                    && params["clientInfo"]["name"].is_string()
                    && params["clientInfo"]["version"].is_string()
                    && params["capabilities"].is_object() =>
            {
                snapshot[method]["protocolVersion"] = params["protocolVersion"].clone();
                phase = 1;
            }
            (1, "notifications/initialized", Some("2.0"))
                if request.get("id").is_none()
                    && (request.get("params").is_none() || params.is_object()) =>
            {
                phase = 2;
                continue;
            }
            (2, "tools/list" | "ping", Some("2.0"))
                if valid_id
                    && (request.get("params").is_none()
                        || params.as_object().is_some_and(|p| {
                            p.iter().all(|(key, value)| {
                                (key == "_meta" && value.is_object())
                                    || (method == "tools/list"
                                        && key == "cursor"
                                        && value.is_string())
                            })
                        })) =>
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
