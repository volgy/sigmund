//! Startup configuration. Resolve sources before opening any library directories.
use super::Libraries;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::{collections::BTreeMap, env, fs, path::PathBuf};

const HELP: &str = "\
Usage: sigmund-server [OPTIONS]

  --config FILE         Read TOML from FILE (SIGMUND_CONFIG)
  --bind HOST:PORT      Listen address (SIGMUND_BIND)
  --library NAME=PATH   Directory or s3://bucket/prefix/ (repeatable)
                        SIGMUND_LIBRARIES accepts one NAME=PATH per line
  --dump-config         Print commented TOML defaults and exit
  -h, --help            Show this help
  -V, --version         Show build information

CLI overrides environment, then TOML, then defaults. Libraries replace the whole list.
Default bind is 127.0.0.1:8080 locally and 0.0.0.0:8080 in the image.";

const TEMPLATE: &str = r#"# Start with sigmund-server --config server.toml or set SIGMUND_CONFIG.
# CLI options override environment variables, which override this file.
# Relative paths use the server's working directory.

# Listen address (--bind, SIGMUND_BIND). The image defaults to 0.0.0.0:8080.
# This server has no authentication or TLS. Publish only on a trusted network.
# bind = "127.0.0.1:8080"

# Read-only libraries visible to every client. The default list is empty.
# Repeated --library options or SIGMUND_LIBRARIES (one NAME=PATH per line)
# replace this entire table. Use paths inside the container when running Docker.
[libraries]
# Lab = "/recordings"
# "Field tests" = "/mnt/field"

# All S3 libraries share the server's AWS credentials and region. Keep keys
# out of this file. Use an IAM role or an existing profile, for example:
# AWS_PROFILE=lab AWS_REGION=us-east-1 sigmund-server --config server.toml
# In Docker, make credentials available inside the container (see README).
# Grant s3:ListBucket on the bucket and s3:GetObject on the recording objects.
# Archive = "s3://my-bucket/recordings/"
"#;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FileConfig {
    bind: Option<String>,
    libraries: BTreeMap<String, String>,
}

pub struct Config {
    pub bind: String,
    pub roots: Libraries,
}

fn variable(key: &str) -> Result<Option<String>> {
    match env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => bail!("{key} must be UTF-8"),
    }
}

pub fn load() -> Result<Option<Config>> {
    let mut args = env::args().skip(1);
    let mut config = None;
    let mut bind = None;
    let mut libraries = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("Missing value for {arg}"))
        };
        match arg.as_str() {
            "--config" => config = Some(PathBuf::from(value()?)),
            "--bind" => bind = Some(value()?),
            "--library" => libraries.push(value()?),
            "--dump-config" => {
                print!("{TEMPLATE}");
                return Ok(None);
            }
            "--version" | "-V" => {
                println!("sigmund-server {}", sigmund_core::BUILD);
                return Ok(None);
            }
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(None);
            }
            _ => bail!("Unknown option {arg}\n{HELP}"),
        }
    }

    let path = config.or_else(|| env::var_os("SIGMUND_CONFIG").map(PathBuf::from));
    let file: FileConfig = if let Some(path) = path {
        let text =
            fs::read_to_string(&path).with_context(|| format!("Cannot read {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("Invalid config in {}", path.display()))?
    } else {
        FileConfig::default()
    };

    // The image sets only a fallback, so a mounted file can still change the port.
    if bind.is_none() {
        bind = variable("SIGMUND_BIND")?.or(file.bind);
    }
    if bind.is_none() {
        bind = variable("SIGMUND_DEFAULT_BIND")?;
    }
    let bind = bind.unwrap_or_else(|| "127.0.0.1:8080".into());

    let mut roots = Libraries::default();
    if !libraries.is_empty() {
        for spec in libraries {
            roots.add(&spec)?;
        }
    } else if let Some(specs) = variable("SIGMUND_LIBRARIES")? {
        for spec in specs.lines().filter(|line| !line.trim().is_empty()) {
            roots.add(spec).context("Invalid SIGMUND_LIBRARIES")?;
        }
    } else {
        for (name, path) in file.libraries {
            roots.insert(&name, &path)?;
        }
    }
    Ok(Some(Config { bind, roots }))
}
