use anyhow::{Context, Result, bail, ensure};
use peephole::credentials::{Credentials, Secret};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf, process::Stdio, time::Duration};
use tokio::{process::Command, time::timeout};
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub address: String,
    #[serde(default)]
    pub port: Option<u16>,
    pub ssh: Option<String>,
    pub credential: String,
    pub user: Option<String>,
}
pub fn home() -> Result<PathBuf> {
    Ok(std::env::var_os("HOME").context("HOME not set")?.into())
}
pub fn profiles() -> Result<BTreeMap<String, Profile>> {
    let root = home()?.join(".config");
    for name in ["macdeskctl", "bookscreen"] {
        let path = root.join(name).join("hosts.json");
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("Cannot read {}", path.display())),
        };
        return serde_json::from_slice(&data)
            .with_context(|| format!("Invalid {}", path.display()));
    }
    Ok(BTreeMap::new())
}
pub fn credentials(user: String, pass: String) -> Result<Credentials> {
    for v in [&user, &pass] {
        ensure!(
            (1..=63).contains(&v.len()) && !v.contains(['\r', '\n', '\0']),
            "Invalid Mac login field"
        )
    }
    Ok(Credentials {
        username: Some(user),
        password: Some(Secret::new(pass)),
    })
}
async fn run(cmd: &mut Command) -> Result<Zeroizing<Vec<u8>>> {
    let o = timeout(
        Duration::from_secs(18),
        cmd.stdin(Stdio::null()).kill_on_drop(true).output(),
    )
    .await
    .context("Credential provider timeout")?
    .context("Cannot start credential provider")?;
    ensure!(
        o.status.success(),
        "Credential provider refused lookup. Check vault access or Keychain."
    );
    Ok(Zeroizing::new(o.stdout))
}
impl Profile {
    pub async fn resolve(self) -> Result<Credentials> {
        if let Some(path) = self.credential.strip_prefix("op://") {
            let (vault, item) = path.split_once('/').context("Expected op://VAULT/ITEM")?;
            ensure!(
                !item.is_empty()
                    && !vault.is_empty()
                    && !item.contains('/')
                    && !item.starts_with('-')
                    && !vault.starts_with('-'),
                "Invalid item reference"
            );
            let local = home()?.join(".local/bin/op-agent");
            let exe = if local.exists() {
                local
            } else if std::path::Path::new("/usr/local/bin/op-agent").exists() {
                "/usr/local/bin/op-agent".into()
            } else {
                "op-agent".into()
            };
            let data =
                run(Command::new(exe)
                    .args(["item", "get", item, "--vault", vault, "--format", "json"]))
                .await?;
            let json: Value = serde_json::from_slice(&data)
                .map_err(|_| anyhow::anyhow!("Invalid provider reply"))?;
            let field = |k: &str| -> Result<String> {
                Ok(json["fields"]
                    .as_array()
                    .context("Missing login")?
                    .iter()
                    .find(|v| v["id"] == k)
                    .and_then(|v| v["value"].as_str())
                    .context("Missing username or password")?
                    .to_owned())
            };
            credentials(field("username")?, field("password")?)
        } else if let Some(service) = self.credential.strip_prefix("keychain:") {
            ensure!(cfg!(target_os = "macos"), "Keychain requires a Mac");
            let user = self.user.context("Keychain profile needs user")?;
            let out = run(Command::new("/usr/bin/security").args([
                "find-generic-password",
                "-s",
                service,
                "-a",
                &user,
                "-w",
            ]))
            .await?;
            credentials(
                user,
                std::str::from_utf8(&out)?.trim_end_matches('\n').to_owned(),
            )
        } else {
            bail!("Use op://VAULT/ITEM or keychain:SERVICE")
        }
    }
}
