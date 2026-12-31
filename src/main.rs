mod broker;
mod mcp;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    version,
    about = "Control a Mac via Screen Sharing. Use a trusted network: desktop traffic is not encrypted by this client.",
    after_help = "Examples:\n  macdeskctl connect local\n  macdeskctl studio screenshot out.png\n  macdeskctl studio click 300 220\n  macdeskctl studio find Save\n  macdeskctl hosts\n  macdeskctl mcp\n  macdeskctl sessions\n\nUse target 'local' for a configured loopback profile. Set MACDESKCTL_HOST to omit HOST."
)]
struct Cli {
    /// Return the MCP-compatible content envelope. PNG stdout and stream remain binary.
    #[arg(long, global = true)]
    json: bool,
    #[arg(value_name = "HOST")]
    host: String,
    #[command(subcommand)]
    command: Action,
}

#[derive(clap::Args)]
struct Crop {
    /// Read only this part of the default screenshot. Results stay in screen space.
    #[arg(long,num_args=4,value_names=["X","Y","WIDTH","HEIGHT"])]
    region: Vec<u32>,
}
impl Crop {
    fn value(&self) -> Value {
        match self.region.as_slice() {
            [x, y, width, height] => json!({"x":x,"y":y,"width":width,"height":height}),
            _ => Value::Null,
        }
    }
}

#[derive(Subcommand)]
enum Action {
    /// Open a session. To use a direct address[:port], supply a username and pipe the password.
    Connect {
        #[arg(long, requires = "password_stdin")]
        user: Option<String>,
        #[arg(long, requires = "user")]
        password_stdin: bool,
    },
    /// Current desktop name, scaled size, resolution and login mode
    #[command(alias = "info")]
    Status,
    /// Write a PNG, optionally zooming into a screen-space rectangle
    #[command(alias = "shot")]
    Screenshot {
        output: PathBuf,
        #[arg(long,num_args=4,value_names=["X","Y","WIDTH","HEIGHT"])]
        region: Vec<u32>,
        #[arg(long)]
        max_edge: Option<u32>,
    },
    /// Emit consecutive PNG images on stdout
    Stream {
        #[arg(long,default_value_t=5,value_parser=clap::value_parser!(u64).range(1..=20))]
        fps: u64,
        #[arg(long)]
        frames: Option<u64>,
    },
    /// Click at default screenshot coordinates
    Click {
        x: u32,
        y: u32,
        #[arg(long, default_value = "left")]
        button: String,
        #[arg(long, default_value_t = 1)]
        count: u8,
    },
    /// Move the pointer without pressing a button
    Move { x: u32, y: u32 },
    /// Set all held buttons: left=1, middle=2, right=4, release=0
    Pointer { x: u32, y: u32, mask: u8 },
    /// Drag the left button between two points
    Drag {
        x: u32,
        y: u32,
        to_x: u32,
        to_y: u32,
    },
    /// Scroll vertically, positive down
    Scroll {
        x: u32,
        y: u32,
        #[arg(allow_negative_numbers = true)]
        dy: i32,
    },
    /// Type ordinary text, reading stdin if omitted
    Type { text: Option<String> },
    /// Press a key or chord, e.g. cmd+shift+g
    Key { combo: String },
    /// Hold one key until key-up
    KeyDown { key: String },
    /// Release one key
    KeyUp { key: String },
    /// Wait for a visual change
    Wait {
        #[arg(long, default_value_t = 5000)]
        timeout_ms: u64,
    },
    /// Recognize visible lines locally, returning text, confidence and click coordinates
    Text {
        #[command(flatten)]
        crop: Crop,
    },
    /// Return lines containing text and their centers
    Find {
        text: String,
        #[command(flatten)]
        crop: Crop,
    },
    /// Click only a unique, exact OCR line
    ClickText { text: String },
    /// Wait for a matching line to appear
    WaitText {
        text: String,
        #[command(flatten)]
        crop: Crop,
        #[arg(long, default_value_t = 5000)]
        timeout_ms: u64,
    },
    /// Wait for matching text to disappear
    WaitGone {
        text: String,
        #[command(flatten)]
        crop: Crop,
        #[arg(long, default_value_t = 5000)]
        timeout_ms: u64,
    },
    /// Invoke one API action, reading a JSON object from stdin
    Call { action: String },
    /// End this profile’s shared session
    Disconnect,
}

fn stdin_text() -> Result<String> {
    let mut s = String::new();
    std::io::stdin().take(1024 * 1024).read_to_string(&mut s)?;
    ensure!(s.len() < 1024 * 1024, "Input too large");
    if s.ends_with('\n') {
        s.pop();
        if s.ends_with('\r') {
            s.pop();
        }
    }
    Ok(s)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("macdeskctl: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
async fn run() -> Result<()> {
    let mut argv: Vec<_> = std::env::args().collect();
    let first = argv.get(1).map(String::as_str).unwrap_or("");
    let default_host =
        std::env::var_os("MACDESKCTL_HOST").or_else(|| std::env::var_os("BOOKSCREEN_HOST"));
    match first {
        "__worker" => return broker::worker(argv.get(2).context("Missing host")?).await,
        "mcp" => return mcp::serve().await,
        "sessions" => {
            println!("{}", json!(broker::sessions()?));
            return Ok(());
        }
        "hosts" => {
            println!(
                "{}",
                json!(macdeskctl::config::profiles()?.keys().collect::<Vec<_>>())
            );
            return Ok(());
        }
        "connect" | "disconnect" if argv.len() > 2 => argv.swap(1, 2),
        "connect" | "disconnect" if default_host.is_none() => {
            anyhow::bail!("Specify the target Mac, e.g. macdeskctl connect local")
        }
        _ if !first.starts_with('-') => {
            if let Some(host) = default_host {
                argv.insert(1, host.into_string().ok().context("Invalid default host")?);
            }
        }
        _ => {}
    }
    let Cli {
        host,
        command,
        json: json_output,
    } = Cli::parse_from(argv);
    use Action::*;
    let mut login = None;
    let mut output = None;
    let (name, args) = match command {
        Connect { user, .. } => {
            if let Some(u) = user {
                login = Some((u, Zeroizing::new(stdin_text()?)));
            }
            ("connect", json!({}))
        }
        Disconnect => ("disconnect", json!({})),
        Status => ("screen_info", json!({})),
        Screenshot {
            output: path,
            region,
            max_edge,
        } => {
            output = Some(path);
            let area = if region.is_empty() {
                Value::Null
            } else {
                json!({"x":region[0],"y":region[1],"width":region[2],"height":region[3]})
            };
            ("screenshot", json!({"region":area,"max_edge":max_edge}))
        }
        Stream { fps, frames } => {
            let mut tick = tokio::time::interval(Duration::from_millis(1000 / fps));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for _ in 0..frames.unwrap_or(u64::MAX) {
                tick.tick().await;
                let reply = broker::request(&host, "screenshot", json!({}), None).await?;
                std::io::stdout().write_all(&macdeskctl::image(&reply)?)?;
                std::io::stdout().flush()?;
            }
            return Ok(());
        }
        Click {
            x,
            y,
            button,
            count,
        } => ("click", json!({"x":x,"y":y,"button":button,"count":count})),
        Move { x, y } => ("move", json!({"x":x,"y":y})),
        Pointer { x, y, mask } => ("pointer", json!({"x":x,"y":y,"mask":mask})),
        Drag { x, y, to_x, to_y } => (
            "drag",
            json!({"from":{"x":x,"y":y},"to":{"x":to_x,"y":to_y}}),
        ),
        Scroll { x, y, dy } => ("scroll", json!({"x":x,"y":y,"dy":dy})),
        Type { text } => (
            "type_text",
            json!({"text":match text{Some(t)=>t,None=>stdin_text()?}}),
        ),
        Key { combo } => ("key", json!({"combo":combo})),
        KeyDown { key } => ("key_down", json!({"key":key})),
        KeyUp { key } => ("key_up", json!({"key":key})),
        Wait { timeout_ms } => ("wait_for_change", json!({"timeout_ms":timeout_ms})),
        Text { crop } => ("text", json!({"region":crop.value()})),
        Find { text, crop } => ("find", json!({"text":text,"region":crop.value()})),
        ClickText { text } => ("click_text", json!({"text":text})),
        WaitText {
            text,
            timeout_ms,
            crop,
        } => (
            "wait_text",
            json!({"text":text,"timeout_ms":timeout_ms,"region":crop.value()}),
        ),
        WaitGone {
            text,
            timeout_ms,
            crop,
        } => (
            "wait_gone",
            json!({"text":text,"timeout_ms":timeout_ms,"region":crop.value()}),
        ),
        Call { action } => {
            let args: Value = serde_json::from_str(&stdin_text()?)?;
            ensure!(args.is_object(), "Pass a JSON object on stdin");
            let reply = broker::request(&host, &action, args, None).await?;
            println!("{reply}");
            return Ok(());
        }
    };
    let reply = broker::request(&host, name, args, login).await?;
    if let Some(path) = output {
        let bytes = macdeskctl::image(&reply)?;
        if path.as_os_str() == "-" {
            std::io::stdout().write_all(&bytes)?;
            return Ok(());
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("Cannot create {}", path.display()))?
            .write_all(&bytes)?;
    }
    if json_output {
        println!("{reply}");
        return Ok(());
    }
    for block in reply["content"].as_array().context("No response")? {
        if let Some(t) = block["text"].as_str() {
            println!("{t}");
        }
    }
    Ok(())
}
