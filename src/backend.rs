//! One connection owns one recording. Dropping it disconnects pending replies.
use eframe::egui::Context;
use sigmund_core::{analysis::*, recording::Session};
use std::sync::{
    Arc,
    mpsc::{self, Receiver, Sender},
};

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{Transport, pick_file, selected_files};

#[cfg(not(target_arch = "wasm32"))]
pub struct Transport(Sender<Request>);

#[cfg(not(target_arch = "wasm32"))]
impl Transport {
    fn new(ctx: Context, url: String, replies: Sender<Response>) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(30))
                .build();
            let mut session = None;
            for request in rx {
                let result = if url.is_empty() {
                    local(&mut session, request)
                } else {
                    remote(&agent, &url, request)
                };
                if replies.send(result.map_err(|e| format!("{e:#}"))).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Ok(Self(tx))
    }

    fn send(&self, request: Request) -> Result<(), String> {
        self.0
            .send(request)
            .map_err(|_| "Analysis thread stopped".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn remote(agent: &ureq::Agent, url: &str, request: Request) -> anyhow::Result<Reply> {
    use std::io::Read;
    let body = postcard::to_allocvec(&request)?;
    let mut bytes = vec![];
    agent
        .post(&format!("{url}/api/v1/analysis"))
        .set("Content-Type", "application/octet-stream")
        .send_bytes(&body)?
        .into_reader()
        .take(32 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    postcard::from_bytes::<Response>(&bytes)?.map_err(anyhow::Error::msg)
}

fn local(session: &mut Option<Arc<Session>>, request: Request) -> anyhow::Result<Reply> {
    match request {
        Request::BuildInfo => Ok(Reply::BuildInfo(sigmund_core::BUILD.into())),
        Request::Open(path) => {
            let s = if path.is_empty() {
                Session::demo()
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    Session::open(std::path::Path::new(&path), None)?
                }
                #[cfg(target_arch = "wasm32")]
                {
                    web::open(&path)?
                }
            };
            let info = s.describe();
            *session = Some(s);
            Ok(Reply::Opened(info))
        }
        Request::Analyze { job, .. } => session
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Open a recording first"))?
            .analyze(job),
        Request::Catalog => anyhow::bail!("Enter a server address"),
    }
}

pub struct Backend {
    transport: Transport,
    replies: Receiver<Response>,
    pub busy: bool,
    pub url: String,
}

impl Backend {
    pub fn new(ctx: &Context, url: &str) -> Result<Self, String> {
        let url = url.trim().trim_end_matches('/').to_owned();
        let (tx, replies) = mpsc::channel();
        let transport = Transport::new(ctx.clone(), url.clone(), tx)?;
        Ok(Self {
            transport,
            replies,
            busy: false,
            url,
        })
    }

    pub fn request(&mut self, request: Request) -> Result<(), String> {
        self.transport.send(request)?;
        self.busy = true;
        Ok(())
    }

    pub fn poll(&mut self) -> Option<Response> {
        let result = self.replies.try_recv().ok()?;
        self.busy = false;
        Some(result)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use sigmund_core::dsp::{Probe, Settings};

    #[test]
    #[ignore = "requires a running Sigmund server and a local copy of the same recording"]
    fn desktop_matches_server() -> anyhow::Result<()> {
        let url = std::env::var("SIGMUND_SERVER")?;
        let path = std::env::var("SIGMUND_TEST_PATH")?;
        let agent = ureq::Agent::new();
        let Reply::BuildInfo(build) = remote(&agent, &url, Request::BuildInfo)? else {
            panic!("Missing server build information")
        };
        assert_eq!(build.lines().next(), Some(sigmund_core::VERSION));
        let mut session = None;
        let Reply::Opened(info) = local(&mut session, Request::Open(path))? else {
            panic!()
        };
        let Reply::Catalog(names) = remote(&agent, &url, Request::Catalog)? else {
            panic!()
        };
        assert!(names.contains(&info.name));
        let Reply::Opened(server) = remote(&agent, &url, Request::Open(info.name.clone()))? else {
            panic!()
        };
        assert_eq!(server.len, info.len);
        let cfg = Settings::default();
        let time = (info.len / 2) as i64;
        for job in [
            Job::Image(Tile {
                channel: 0,
                start: time as u64,
                step: 1,
                cfg,
                first_bin: 0,
                bins: cfg.n,
            }),
            Job::Psd(PsdRequest {
                channel: 0,
                cfg,
                start: 0,
                end: info.len,
                band: None,
            }),
            Job::Trace(Probe {
                channel: 0,
                time,
                cfg,
                span: 2048,
                band: None,
            }),
        ] {
            let request = Request::Analyze {
                name: info.name.clone(),
                key: server.key.clone(),
                job,
            };
            let a = local(&mut session, request.clone())?;
            let b = remote(&agent, &url, request)?;
            assert_eq!(postcard::to_allocvec(&a)?, postcard::to_allocvec(&b)?);
        }
        Ok(())
    }
}
