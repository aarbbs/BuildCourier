use crate::{model::*, transport, worker};
use anyhow::Result;
use std::{
    io::BufReader,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, RwLock},
    thread,
    time::Duration,
};
use tiny_http::{Header, Method, Response, Server};
pub fn serve(home: PathBuf, port: u16, remote: bool) -> Result<()> {
    anyhow::ensure!(port != 0, "Choose a nonzero port");
    let server = Server::http(("127.0.0.1", port)).map_err(|e| anyhow::anyhow!("{e}"))?;
    let host = format!("127.0.0.1:{port}");
    let snapshot = Arc::new(RwLock::new(None::<Vec<Run>>));
    if remote {
        let mut cmd = transport::peer(&home, false, "watch")?;
        let data = snapshot.clone();
        thread::spawn(move || {
            loop {
                if let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).spawn() {
                    let mut reader = BufReader::new(child.stdout.take().unwrap());
                    while let Ok(runs) = recv::<Option<Vec<Run>>>(&mut reader) {
                        if let Some(runs) = runs {
                            *data.write().unwrap() = Some(runs);
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                }
                *data.write().unwrap() = None;
                thread::sleep(Duration::from_secs(4));
            }
        });
    }
    println!("BuildCourier · http://{host}/ · Ctrl+C to stop");
    for req in server.incoming_requests() {
        let valid = req.headers().iter().any(|h| {
            h.field.equiv("Host")
                && (h.value.as_str() == host || h.value.as_str() == format!("localhost:{port}"))
        });
        if !valid || req.method() != &Method::Get {
            let _ = req.respond(Response::empty(403));
            continue;
        }
        let (mime, body) = match req.url() {
            "/" => ("text/html", include_str!("../web/index.html").to_owned()),
            "/api/runs" => {
                let runs = if remote {
                    snapshot.read().unwrap().clone()
                } else {
                    worker::recent(&home).ok()
                };
                ("application/json",serde_json::json!({"remote":remote,"online":runs.is_some(),"runs":runs.unwrap_or_default()}).to_string())
            }
            _ => {
                let _ = req.respond(Response::empty(404));
                continue;
            }
        };
        let mut resp = Response::from_string(body);
        for (key,value) in [("Content-Type",format!("{mime}; charset=utf-8")),("Cache-Control","no-store".into()),("X-Content-Type-Options","nosniff".into()),("Content-Security-Policy","default-src 'none'; connect-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; frame-ancestors 'none'; base-uri 'none'".into())]{
            resp.add_header(Header::from_bytes(key,value).unwrap());
        }
        let _ = req.respond(resp);
    }
    Ok(())
}
