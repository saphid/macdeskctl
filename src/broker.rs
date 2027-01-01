// A per-user, per-target Unix socket keeps one connection warm across CLI and MCP calls.
// No network listener. An idle worker exits on its own.
use anyhow::{Context, Result, bail, ensure};
use macdeskctl::{Mac, config};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    time::{sleep, timeout},
};
use zeroize::{Zeroize, Zeroizing};

fn socket(name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && name.len() <= 200
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c)),
        "Invalid target"
    );
    let dir = config::home()?.join(".cache/macdeskctl/run");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "Make {} private (0700)",
        dir.display()
    );
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    Ok(dir.join(format!("{:016x}.sock", hasher.finish())))
}

pub fn sessions() -> Result<Vec<String>> {
    let mut names = vec![];
    for entry in fs::read_dir(socket("local")?.parent().unwrap())? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "name")
            && path.with_extension("sock").exists()
            && let Ok(n) = fs::read_to_string(path)
        {
            names.push(n);
        }
    }
    names.sort();
    Ok(names)
}

fn split_host(s: &str) -> Result<(String, u16)> {
    if let Ok(addr) = s.parse::<std::net::SocketAddr>() {
        return Ok((addr.ip().to_string(), addr.port()));
    }
    if s.parse::<std::net::IpAddr>().is_ok() {
        return Ok((s.to_owned(), 5900));
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        ensure!(!h.is_empty() && !h.contains(':'), "Use [IPv6]:port");
        return Ok((h.to_owned(), p.parse()?));
    }
    Ok((s.to_owned(), 5900))
}

pub async fn request(
    host: &str,
    name: &str,
    args: Value,
    login: Option<(String, Zeroizing<String>)>,
) -> Result<Value> {
    // Only safe observations may retry a closing worker. Never replay input.
    let safe = login.is_none() && matches!(name, "screenshot" | "screen_info");
    let result = request_once(host, name, &args, login).await;
    if safe
        && result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<std::io::Error>())
            .is_some_and(|e| {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::ConnectionReset
                )
            })
    {
        sleep(Duration::from_millis(50)).await;
        return request_once(host, name, &args, None).await;
    }
    result
}

async fn wait_for_worker(
    path: &std::path::Path,
    mut exited: tokio::sync::oneshot::Receiver<()>,
) -> Result<UnixStream> {
    timeout(Duration::from_secs(3), async {
        let mut delay = Duration::from_millis(2);
        loop {
            if let Ok(stream) = UnixStream::connect(path).await {
                return Ok(stream);
            }
            tokio::select! {
                _ = &mut exited => bail!("Local worker exited before binding. Check socket path and permissions"),
                _ = sleep(delay) => delay = (delay * 2).min(Duration::from_millis(20)),
            }
        }
    }).await.context("Timed out starting local worker")?
}

async fn request_once(
    host: &str,
    name: &str,
    args: &Value,
    login: Option<(String, Zeroizing<String>)>,
) -> Result<Value> {
    let path = socket(host)?;
    // Keep simultaneous callers from queuing stale input behind a long operation.
    let call_lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path.with_extension("call"))?;
    call_lock
        .try_lock()
        .context("Mac busy. Wait and inspect again before sending input")?;
    let mut stream = match UnixStream::connect(&path).await {
        Ok(s) => {
            ensure!(
                login.is_none(),
                "Session exists. Disconnect before changing credentials"
            );
            s
        }
        Err(_) if name == "disconnect" => {
            return Ok(json!({"content":[{"type":"text","text":"Already disconnected"}]}));
        }
        Err(_) => {
            if let Some((user, pass)) = &login {
                config::credentials(user.clone(), pass.to_string())?;
                split_host(host)?;
            }
            if login.is_none() {
                ensure!(
                    config::profiles()?.contains_key(host),
                    "Unknown Mac. Configure ~/.config/macdeskctl/hosts.json or use connect HOST --user USER --password-stdin"
                );
            }
            // Linux keeps the running image available even after an atomic upgrade.
            #[cfg(target_os = "linux")]
            let exe = PathBuf::from("/proc/self/exe");
            #[cfg(not(target_os = "linux"))]
            let exe = std::env::current_exe()?;
            let mut child = Command::new(exe)
                .arg("__worker")
                .arg(host)
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let mut pipe = child.stdin.take().unwrap();
            if let Some((user, pass)) = login {
                writeln!(pipe, "{user}")?;
                pipe.write_all(pass.as_bytes())?;
            }
            drop(pipe);
            // A short-lived CLI exits immediately. A persistent MCP parent must reap workers.
            let (notify, exited) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = notify.send(());
            });
            wait_for_worker(&path, exited).await?
        }
    };
    let packet = json!({"host":host,"name":name,"args":args});
    stream.write_all(&serde_json::to_vec(&packet)?).await?;
    stream.write_all(b"\n").await?;
    let mut line = String::new();
    timeout(
        Duration::from_secs(100),
        BufReader::new(stream).read_line(&mut line),
    )
    .await
    .context("Session timed out. Inspect before retrying")??;
    if line.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Connection lost. Inspect before retrying input",
        )
        .into());
    }
    let value: Value = serde_json::from_str(&line)?;
    if let Some(msg) = value["error"].as_str() {
        bail!("{msg}")
    }
    Ok(value)
}

async fn connect(
    host: &str,
    provided: &str,
    region: Option<peephole::screenshot::Region>,
) -> Result<Mac> {
    if provided.is_empty() {
        let p = config::profiles()?
            .remove(host)
            .context("Unknown Mac profile")?;
        if host == "local" {
            ensure!(p.ssh.is_none(), "local cannot use SSH");
            ensure!(
                p.address == "127.0.0.1" || p.address == "::1",
                "local must use loopback"
            );
        }
        return Mac::from_profile_region(p, region).await;
    }
    let (user, password) = provided.split_once('\n').context("Missing login")?;
    let (address, port) = split_host(if host == "local" { "127.0.0.1" } else { host })?;
    let creds = config::credentials(user.to_owned(), password.to_owned())?;
    Mac::connect(address, port, creds).await
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("name"));
    }
}

pub async fn worker(host: &str) -> Result<()> {
    let path = socket(host)?;
    let mut secret = Zeroizing::new(String::new());
    std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut secret)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    for attempt in 0..=25 {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if attempt < 25 => {
                sleep(Duration::from_millis(20)).await
            }
            Err(e) => return Err(e).context("Session already exists"),
        }
    }
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let cleanup = Cleanup(path.clone());
    let mut mac = None;
    loop {
        let Ok(conn) = timeout(
            Duration::from_secs(if mac.is_some() { 180 } else { 4 }),
            listener.accept(),
        )
        .await
        else {
            break;
        };
        let mut conn = BufReader::new(conn?.0);
        let mut line = String::new();
        if timeout(Duration::from_secs(3), conn.read_line(&mut line)).await?? == 0 {
            continue;
        }
        let packet: Value = serde_json::from_str(&line)?;
        ensure!(packet["host"] == host, "Target mismatch");
        let name = packet["name"].as_str().context("Missing action")?;
        let mut extra = [0; 1];
        // Include cold authentication in the caller's text wait. Other operations
        // retain their existing transport limits.
        let budget = if matches!(name, "wait_text" | "wait_gone") {
            macdeskctl::text_budget(&packet["args"])
        } else {
            Duration::from_secs(95)
        };
        let action = async {
            if name == "disconnect" {
                return Ok(json!({"content":[{"type":"text","text":"Disconnected"}]}));
            }
            if mac.is_none() {
                mac = Some(
                    connect(
                        host,
                        &secret,
                        macdeskctl::first_region(name, &packet["args"])?,
                    )
                    .await?,
                );
                secret.zeroize();
                fs::write(path.with_extension("name"), host)?;
            }
            mac.as_ref()
                .unwrap()
                .call(name, packet["args"].clone())
                .await
        };
        // EOF (including MCP cancellation) drops the entire connection. No stale input.
        let result = tokio::select! {
          biased;
          _=conn.read(&mut extra)=>break,
          r=timeout(budget,action)=>r.unwrap_or_else(|_|{
              if matches!(name,"wait_text"|"wait_gone"){Err(anyhow::anyhow!("Text condition timed out"))}
              else{Err(anyhow::anyhow!("Operation timed out. Inspect before retrying"))}
          }),
        };
        let stop = name == "disconnect"
            || mac.is_none()
            || result.is_err() && name == "screenshot"
            || result.is_err()
                && matches!(
                    name,
                    "pointer"
                        | "key_down"
                        | "key_up"
                        | "type_text"
                        | "click"
                        | "drag"
                        | "scroll"
                        | "key"
                );
        let reply = result.unwrap_or_else(|e| json!({"error":format!("{e:#}")}));
        let mut bytes = serde_json::to_vec(&reply)?;
        bytes.push(b'\n');
        if stop {
            drop(listener);
            drop(cleanup);
            drop(mac);
            drop(lock);
            conn.get_mut().write_all(&bytes).await?;
            break;
        }
        conn.get_mut().write_all(&bytes).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn early_exit_and_delayed_bind() {
        let dir = std::env::temp_dir().join(format!("md-sock-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("socket");
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(()).unwrap();
        let error = timeout(Duration::from_millis(500), wait_for_worker(&path, rx))
            .await
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("before binding"));
        let (_tx, rx) = tokio::sync::oneshot::channel();
        let bind = async {
            sleep(Duration::from_millis(40)).await;
            UnixListener::bind(&path).unwrap()
        };
        let (stream, listener) = tokio::join!(wait_for_worker(&path, rx), bind);
        drop(stream.unwrap());
        drop(listener);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ports_and_ipv6() {
        assert_eq!(
            split_host("mini.local").unwrap(),
            ("mini.local".into(), 5900)
        );
        assert_eq!(split_host("[::1]:5901").unwrap(), ("::1".into(), 5901));
        assert_eq!(split_host("::1").unwrap(), ("::1".into(), 5900));
        assert!(split_host("mini:65536").is_err());
        assert!(socket("../../wrong").is_err());
    }
}
