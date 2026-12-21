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
pub use web::{LocalFiles, Transport};

#[cfg(not(target_arch = "wasm32"))]
pub struct Transport {
    sender: Sender<(Request, sigmund_storage::CancellationToken)>,
    token: sigmund_storage::CancellationToken,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Transport {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Transport {
    fn new(
        ctx: Context,
        root: Option<sigmund_storage::Root>,
        replies: Sender<Response>,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut session = None;
            for (request, token) in rx {
                let result = sigmund_storage::cancellable(token, || match (&root, request) {
                    (Some(root), Request::List(loc, token)) => {
                        root.list(&loc.path, token).map(Reply::Page)
                    }
                    (Some(root), Request::OpenLibrary(loc)) => root.open(&loc.path).map(|s| {
                        let info = s.describe();
                        session = Some(s);
                        Reply::Opened(info)
                    }),
                    (Some(root), Request::OpenSet(set)) => {
                        root.open_set(&set.paths, set.require_utc).map(|s| {
                            let reply = Reply::OpenedSet(s.describe(), s.group_sizes.clone());
                            session = Some(s);
                            reply
                        })
                    }
                    (_, request) => local(&mut session, request),
                });
                if replies.send(result.map_err(|e| format!("{e:#}"))).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Ok(Self {
            sender: tx,
            token: Default::default(),
        })
    }

    fn cancel(&self) {
        self.token.cancel();
    }

    fn send(&mut self, request: Request) -> Result<(), String> {
        self.token = sigmund_storage::CancellationToken::new();
        self.sender
            .send((request, self.token.clone()))
            .map_err(|_| "Analysis thread stopped".into())
    }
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
                    Session::open(std::path::Path::new(&path))?
                }
                #[cfg(target_arch = "wasm32")]
                {
                    match web::open(&path) {
                        Ok(s) => s,
                        Err(e) => {
                            let missing = web::missing(&path);
                            if !missing.is_empty() {
                                return Ok(Reply::Missing(missing));
                            }
                            return Err(e);
                        }
                    }
                }
            };
            let info = s.describe();
            *session = Some(s);
            Ok(Reply::Opened(info))
        }
        Request::OpenSet(set) if set.library.is_empty() => {
            #[cfg(not(target_arch = "wasm32"))]
            let s = Session::resolve_set(
                &set.paths,
                set.require_utc,
                sigmund_core::storage::Input::disk,
            )?;
            #[cfg(target_arch = "wasm32")]
            let s = match web::open_set(&set) {
                Ok(s) => s,
                Err(e) => {
                    let missing: Vec<_> = set
                        .paths
                        .iter()
                        .flat_map(|path| web::missing(path))
                        .collect();
                    if !missing.is_empty() {
                        return Ok(Reply::Missing(missing));
                    }
                    return Err(e);
                }
            };
            let reply = Reply::OpenedSet(s.describe(), s.group_sizes.clone());
            *session = Some(s);
            Ok(reply)
        }
        Request::Analyze { job, .. } => session
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Open a recording first"))?
            .analyze(job),
        _ => anyhow::bail!("Choose a library first"),
    }
}

pub struct Backend {
    transport: Transport,
    replies: Receiver<Response>,
    pub busy: bool,
    cancelled: bool,
    pub label: String,
    pub server: bool,
}

impl Backend {
    pub fn new(
        ctx: &Context,
        server: bool,
        #[cfg(not(target_arch = "wasm32"))] root: Option<sigmund_storage::Root>,
    ) -> Result<Self, String> {
        let (tx, replies) = mpsc::channel();
        #[cfg(target_arch = "wasm32")]
        let transport = Transport::new(ctx.clone(), server, tx)?;
        #[cfg(not(target_arch = "wasm32"))]
        let transport = Transport::new(ctx.clone(), root, tx)?;
        Ok(Self {
            transport,
            replies,
            busy: false,
            cancelled: false,
            label: "Local".into(),
            server,
        })
    }

    pub fn request(&mut self, request: Request) -> Result<(), String> {
        self.transport.send(request)?;
        self.busy = true;
        Ok(())
    }

    pub fn cancel(&mut self) {
        if self.busy && !self.cancelled {
            self.cancelled = true;
            self.transport.cancel();
        }
    }

    pub fn poll(&mut self) -> Option<Response> {
        let result = self.replies.try_recv().ok()?;
        self.busy = false;
        (!std::mem::take(&mut self.cancelled)).then_some(result)
    }
}
