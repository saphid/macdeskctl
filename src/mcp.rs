use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn emit(id: Value, reply: Value) -> Result<()> {
    let mut response = json!({"jsonrpc":"2.0","id":id});
    let field = if reply.get("code").is_some() {
        "error"
    } else {
        "result"
    };
    response[field] = reply;
    let mut bytes = serde_json::to_vec(&response)?;
    bytes.push(b'\n');
    let mut out = tokio::io::stdout();
    out.write_all(&bytes).await?;
    out.flush().await?;
    Ok(())
}
fn error(text: String) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":text}]})
}
async fn call(mut params: Value) -> Result<Value> {
    let name = params["name"]
        .as_str()
        .context("Missing tool name")?
        .to_owned();
    let mut args = params["arguments"].take();
    if name == "hosts" {
        let configured: Vec<_> = macdeskctl::config::profiles()?.into_keys().collect();
        let info = json!({"profiles":configured,"sessions":crate::broker::sessions()?});
        return Ok(json!({"content":[{"type":"text","text":info.to_string()}]}));
    }
    let target = args
        .as_object_mut()
        .and_then(|m| m.remove("host"))
        .context("Explicit host required")?;
    let host = target.as_str().context("Invalid host")?;
    crate::broker::request(host, &name, args, None).await
}

pub async fn serve() -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let mut active: Option<(Value, tokio::task::JoinHandle<Result<Value>>)> = None;
    loop {
        let line = tokio::select! {
         result=async{(&mut active.as_mut().unwrap().1).await}, if active.is_some()=>{
          let (id,_)=active.take().unwrap();
          emit(id,result?.unwrap_or_else(|e|error(format!("{e:#}. Inspect before retrying input.")))).await?;
          continue;
         }
         line=input.next_line()=>line?
        };
        let Some(line) = line else {
            if let Some((_, job)) = active {
                job.abort();
                let _ = job.await;
            }
            break;
        };
        let mut msg: Value = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(_) => {
                emit(Value::Null, json!({"code":-32700,"message":"Parse error"})).await?;
                continue;
            }
        };
        let id = msg["id"].clone();
        let reply = match msg["method"].as_str().unwrap_or_default() {
            "notifications/cancelled" => {
                if active
                    .as_ref()
                    .is_some_and(|(key, _)| key == &msg["params"]["requestId"])
                {
                    let (_, job) = active.take().unwrap();
                    job.abort();
                    let _ = job.await;
                }
                continue;
            }
            _ if id.is_null() => continue,
            "initialize" => {
                let protocol = msg["params"]["protocolVersion"]
                    .as_str()
                    .filter(|v| {
                        ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"].contains(v)
                    })
                    .unwrap_or("2025-06-18");
                json!({
                    "protocolVersion":protocol,
                    "capabilities":{"tools":{}},
                    "serverInfo":{"name":"macdeskctl","version":env!("CARGO_PKG_VERSION")},
                    "instructions":"Control a Mac via Screen Sharing. Use hosts to list profiles. For a known region, start with a cropped screenshot or find. Use connect first to check an unfamiliar desktop. Use find for known labels, screenshot with max_edge 768 for layout, then a small region for detail. Text-only clients can use text. OCR can miss text. Use default full screenshot pixels or OCR centers for clicks. Check focus before typing and recheck after errors."
                })
            }
            "ping" => json!({}),
            "tools/list" => {
                let mut tools = macdeskctl::tools();
                tools.push(json!({"name":"hosts","description":"List configured Mac names and warm sessions without connecting.","inputSchema":{"type":"object","properties":{}}}));
                json!({"tools":tools})
            }
            "tools/call" if active.is_some() => {
                error("Busy. Wait for the current action, then inspect the screen.".into())
            }
            "tools/call" => {
                active = Some((id, tokio::spawn(call(msg["params"].take()))));
                continue;
            }
            _ => json!({"code":-32601,"message":"Unknown method"}),
        };
        emit(id, reply).await?;
    }
    Ok(())
}
