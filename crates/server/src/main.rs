//! Read-only analysis service. Only catalogued basenames can be opened.
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use sigmund_core::{
    analysis::{Reply, Request},
    recording::Session,
    storage::Input,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;
use tower_http::services::ServeDir;

struct Library {
    root: PathBuf,
    sessions: Mutex<Vec<Arc<Session>>>,
    slots: Arc<Semaphore>,
}

impl Library {
    fn new(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        ensure!(root.is_dir(), "Expected a recordings directory");
        Ok(Self {
            root,
            sessions: Mutex::default(),
            slots: Arc::new(Semaphore::new(4)),
        })
    }

    fn catalog(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && let Ok(name) = entry.file_name().into_string()
                && (name.ends_with(".sigmf-meta") || name.ends_with(".sigmf-collection"))
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn open(&self, name: &str) -> Result<Arc<Session>> {
        ensure!(
            self.catalog()?.iter().any(|n| n == name),
            "Recording unavailable"
        );
        let session = Session::resolve(&self.root.join(name), None, |path| {
            ensure!(
                path.parent() == Some(&self.root) && path.symlink_metadata()?.is_file(),
                "Only regular files inside the recording directory are allowed"
            );
            Input::disk(path)
        })?;
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|s| s.name != name);
        if sessions.len() >= 8 {
            sessions.remove(0);
        }
        sessions.push(session.clone());
        Ok(session)
    }

    fn handle(&self, request: Request) -> Result<Reply> {
        match request {
            Request::BuildInfo => Ok(Reply::BuildInfo(sigmund_core::BUILD.into())),
            Request::Catalog => Ok(Reply::Catalog(self.catalog()?)),
            Request::Open(name) => Ok(Reply::Opened(self.open(&name)?.describe())),
            Request::Analyze { name, key, job } => {
                let cached = self
                    .sessions
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|s| s.name == name)
                    .cloned();
                let session = match cached {
                    Some(s) => s,
                    None => self.open(&name)?,
                };
                ensure!(
                    session.key == key,
                    "Recording changed. Reopen it to continue."
                );
                session.analyze(job)
            }
        }
    }
}

async fn analyze(State(library): State<Arc<Library>>, body: Bytes) -> Response {
    let Ok(request) = postcard::from_bytes(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(permit) = library.slots.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let response = library.handle(request).map_err(|e| e.to_string());
        postcard::to_allocvec(&response)
    })
    .await;
    match result {
        Ok(Ok(bytes)) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(feature = "embed-web")]
async fn embedded(uri: axum::http::Uri) -> Response {
    // Trunk.toml disables filename hashing. Only serve the viewer's known assets.
    let (mime, data): (&str, &'static [u8]) = match uri.path() {
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../../../dist/index.html"),
        ),
        "/worker.js" => ("text/javascript", include_bytes!("../../../dist/worker.js")),
        "/sigmund.js" => (
            "text/javascript",
            include_bytes!("../../../dist/sigmund.js"),
        ),
        "/sigmund_bg.wasm" => (
            "application/wasm",
            include_bytes!("../../../dist/sigmund_bg.wasm"),
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        data,
    )
        .into_response()
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut root = None;
    let mut bind = "127.0.0.1:8080".to_string();
    let mut web = None;
    let usage = "sigmund-server --recordings DIR [--bind 127.0.0.1:8080] [--web DIR] | --version";
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("sigmund-server {}", sigmund_core::BUILD);
                return Ok(());
            }
            "--recordings" => root = Some(PathBuf::from(args.next().context(usage)?)),
            "--bind" => bind = args.next().context(usage)?,
            "--web" => web = Some(PathBuf::from(args.next().context(usage)?)),
            "--help" | "-h" => {
                println!("{usage}");
                return Ok(());
            }
            _ => anyhow::bail!(usage),
        }
    }
    let library = Library::new(&root.context(usage)?)?;
    let mut app = Router::new()
        .route("/api/v1/analysis", post(analyze))
        .layer(DefaultBodyLimit::max(16384));
    #[cfg(not(feature = "embed-web"))]
    let web = web.or_else(|| {
        Path::new("dist/index.html")
            .is_file()
            .then(|| "dist".into())
    });
    #[cfg(feature = "embed-web")]
    if web.is_none() {
        app = app.fallback(axum::routing::get(embedded));
    }
    if let Some(web) = web {
        ensure!(web.join("index.html").is_file(), "Missing web index.html");
        ensure!(
            !library.root.starts_with(web.canonicalize()?),
            "Do not serve recordings as web assets"
        );
        app = app.fallback_service(ServeDir::new(web));
    }
    let listener = tokio::net::TcpListener::bind(bind).await?;
    println!(
        "Sigmund at http://{} • {} recordings • no authentication",
        listener.local_addr()?,
        library.catalog()?.len()
    );
    axum::serve(listener, app.with_state(Arc::new(library))).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigmund_core::{analysis::*, dsp::Settings};

    #[test]
    fn only_catalogued_recordings_can_be_analyzed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let library = Library::new(dir.path())?;
        let name = "tone.sigmf-meta";
        fs::write(
            dir.path().join(name),
            r#"{"global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1000000},"captures":[{"core:sample_start":0}],"annotations":[]}"#,
        )?;
        fs::write(dir.path().join("tone.sigmf-data"), [64, 0].repeat(8192))?;
        assert_eq!(library.catalog()?, [name]);
        assert!(library.open("../tone.sigmf-meta").is_err());
        assert!(library.open("tone.sigmf-data").is_err());
        let Reply::Opened(info) = library.handle(Request::Open(name.into()))? else {
            panic!()
        };
        let job = Job::Image(Tile {
            channel: 0,
            start: 2048,
            step: 16,
            cfg: Settings::default(),
            first_bin: 0,
            bins: 2048,
        });
        let request = |key| Request::Analyze {
            name: name.into(),
            key,
            job,
        };
        assert!(library.handle(request("stale".into())).is_err());
        let encoded = postcard::to_allocvec(&request(info.key))?;
        let reply = library.handle(postcard::from_bytes(&encoded)?)?;
        let Reply::Image(_, data) = reply else {
            panic!()
        };
        assert_eq!(data.len(), WIDTH * HEIGHT);
        assert_eq!(data[(HEIGHT / 2 - 1) * WIDTH], 231);
        #[cfg(unix)]
        {
            let alias = dir.path().join("linked.sigmf-data");
            std::os::unix::fs::symlink(dir.path().join("tone.sigmf-data"), alias)?;
            fs::copy(dir.path().join(name), dir.path().join("linked.sigmf-meta"))?;
            assert!(library.open("linked.sigmf-meta").is_err());
        }
        Ok(())
    }
}
