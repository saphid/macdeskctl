//! One bidirectional stream per connection. SSH never listens on a local port.
use crate::base::Res;
use anyhow::Context;
use std::process::Stdio;
use tokio::{
    io::{AsyncRead, AsyncWrite, join},
    process::{Child, Command},
};

pub(super) trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

pub(super) struct Wire {
    pub io: Box<dyn Stream>,
    // Own the child through negotiation and both halves of the session.
    _ssh: Option<Child>,
}

impl Wire {
    pub async fn open(host: &str, port: u16, ssh: Option<&str>) -> Res<Self> {
        let Some(alias) = ssh else {
            return Ok(Self {
                io: Box::new(super::dial(host, port).await?),
                _ssh: None,
            });
        };
        let destination = match host {
            "127.0.0.1" => format!("127.0.0.1:{port}"),
            "::1" => format!("[::1]:{port}"),
            _ => anyhow::bail!("SSH profiles must target the Mac's loopback address"),
        };
        let mut child = Command::new("/usr/bin/ssh")
            .args([
                "-T",
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                "-oConnectTimeout=10",
                "-oForwardAgent=no",
                "-oForwardX11=no",
                "-oControlMaster=no",
                "-S",
                "none",
                "-oPermitLocalCommand=no",
                "-oClearAllForwardings=yes",
                "-W",
                &destination,
                alias,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("cannot start OpenSSH")?;
        let reader = child.stdout.take().context("missing SSH output")?;
        let writer = child.stdin.take().context("missing SSH input")?;
        Ok(Self {
            io: Box::new(join(reader, writer)),
            _ssh: Some(child),
        })
    }
}

pub(super) fn valid_alias(alias: &str) -> bool {
    !alias.is_empty() && !alias.starts_with('-') && alias.len() <= 255 && alias.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

#[cfg(test)]
mod tests {
    #[test]
    fn ssh_takes_an_alias_only() {
        assert!(super::valid_alias("studio-mac.local"));
        for bad in ["", "-oProxyCommand=anything", "x y", "a@b", "a\nb", "x;cmd"] {
            assert!(!super::valid_alias(bad));
        }
    }
}
