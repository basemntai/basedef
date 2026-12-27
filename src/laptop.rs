//! Workstation Wire membership. The privileged worker gets a delegated session,
//! never a Manifest, operator key, or SSH/Docker access.

mod admin;
mod names;
mod session;
mod startup;

use crate::{
    control,
    iroh_config::PrivateIroh,
    manifest::{Manifest, label},
    report, terminal,
    wire::join::{self, Credential, Route},
};
use anyhow::{Context as _, Result, ensure};
use clap::Subcommand;
use console::style;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    io::{self, IsTerminal, Write},
    net::Ipv4Addr,
    path::PathBuf,
    sync::Arc,
};

pub(crate) use admin::{admin, daemon};

#[derive(Subcommand)]
pub(crate) enum Wire {
    /// Connect to private TCP Callsigns until Ctrl-C or lease expiry.
    Join {
        /// Wire membership to request. Use --host to choose the Switchboard.
        #[arg(long, default_value = "default")]
        wire: String,
        /// Reconnect through restarts during the lease; rerun to renew it.
        #[arg(long)]
        persist: bool,
        /// Approve machine-wide name mappings, listeners and optional startup.
        #[arg(long)]
        yes: bool,
    },
    /// List this computer's Wire sessions, including their exact TCP routes.
    Status {
        /// Show only this Base. No Manifest or remote connection required.
        #[arg(long)]
        base: Option<String>,
        /// Show only this Wire.
        #[arg(long)]
        wire: Option<String>,
    },
    /// Disconnect and remove local names, listeners and persistent startup.
    Leave {
        /// Select the Base explicitly instead of reading the current Manifest.
        #[arg(long)]
        base: Option<String>,
        #[arg(long, default_value = "default")]
        wire: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gateway {
    host: String,
    credential: Credential,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    base: String,
    wire: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    iroh: Option<Arc<PrivateIroh>>,
    gateways: Vec<Gateway>,
}

impl Profile {
    fn validate(&self) -> Result<()> {
        validate_names(&self.base, &self.wire)?;
        if let Some(private) = &self.iroh {
            private.validate()?;
        }
        ensure!(
            !self.gateways.is_empty(),
            "no pinned Switchboard for this Wire"
        );
        for gateway in &self.gateways {
            ensure!(label(&gateway.host), "invalid Wire gateway");
            gateway.credential.validate(&self.base, &self.wire)?;
        }
        Ok(())
    }

    fn expires(&self) -> u64 {
        self.gateways
            .iter()
            .map(|gateway| gateway.credential.expires())
            .max()
            .expect("validated Wire gateways")
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Request {
    Join {
        profile: Profile,
        persist: bool,
    },
    Leave {
        base: String,
        wire: String,
    },
    Status {
        base: Option<String>,
        wire: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
struct Address {
    name: String,
    port: u16,
    ip: Ipv4Addr,
}

#[derive(Serialize, Deserialize)]
struct View {
    base: String,
    wire: String,
    persistent: bool,
    state: String,
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires: Option<u64>,
    routes: Vec<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

impl View {
    fn new(base: &str, wire: &str, persistent: bool, state: &str) -> Self {
        Self {
            base: base.into(),
            wire: wire.into(),
            persistent,
            state: state.into(),
            host: None,
            expires: None,
            routes: Vec::new(),
            reason: None,
        }
    }

    fn display(&self) {
        if report::machine() {
            #[derive(Serialize)]
            struct Event<'a> {
                event: &'static str,
                #[serde(flatten)]
                view: &'a View,
            }
            report::emit(Event {
                event: "wire",
                view: self,
            });
            return;
        }
        let mode = if self.persistent {
            "persistent"
        } else {
            "temporary"
        };
        let color = terminal::enabled();
        let state = style(&self.state).force_styling(color);
        let state = match self.state.as_str() {
            "connected" => state.green().bold(),
            "offline" | "stale" | "expired" => state.yellow(),
            _ => state,
        };
        print!("{}/{}  {state}  {mode}", self.base, self.wire);
        if let Some(host) = &self.host {
            print!("  via {host}");
        }
        if let Some(expires) = self.expires
            && let Ok(left) = join::remaining(expires)
            && !left.is_zero()
        {
            let minutes = left.as_secs().div_ceil(60).max(1);
            print!("  (lease: {}h {}m left)", minutes / 60, minutes % 60);
        }
        if let Some(reason) = &self.reason {
            print!(": {reason}");
        }
        println!();
        for route in &self.routes {
            println!(
                "  {}:{}  →  {}:{}",
                style(&route.name).cyan().force_styling(color),
                route.port,
                route.ip,
                route.port
            );
        }
    }
}

fn validate_names(base: &str, wire: &str) -> Result<()> {
    ensure!(label(base) && base.len() <= 50, "invalid Base name");
    ensure!(label(wire), "invalid Wire name");
    Ok(())
}

fn session_id(base: &str, wire: &str) -> String {
    let hash = Sha256::new()
        .chain_update(base)
        .chain_update([0])
        .chain_update(wire)
        .finalize();
    hex::encode(&hash[..16])
}

fn session_dir(id: &str) -> PathBuf {
    admin::root().join(id)
}

impl Wire {
    pub(crate) fn local(&self) -> bool {
        matches!(
            self,
            Self::Status { .. } | Self::Leave { base: Some(_), .. }
        )
    }

    pub(crate) async fn run(&self, manifest: Option<&Manifest>, hosts: &[String]) -> Result<()> {
        let request = match self {
            Self::Join { wire, persist, yes } => {
                let m = manifest.context("wire join requires a Manifest")?;
                ensure!(
                    *persist || !report::machine() || report::streaming(),
                    "use --jsonl for a foreground Wire join, or --persist with --json"
                );
                ensure!(
                    wire == "default" || m.wires.contains_key(wire),
                    "unknown Wire {wire}"
                );
                let mut pinned = hosts
                    .iter()
                    .filter_map(|host| m.wire.peers.get(host).map(|key| (host, key)))
                    .peekable();
                ensure!(
                    pinned.peek().is_some(),
                    "no selected Host has a Wire pin; obtain the verified Base pins before joining"
                );
                if !yes {
                    ensure!(
                        !report::unattended()
                            && io::stdin().is_terminal()
                            && io::stderr().is_terminal()
                            && env::var_os("CI").is_none(),
                        "wire join requires --yes to install machine-wide Wire names and TCP listeners without a prompt"
                    );
                    eprint!(
                        "Join {}/{} with a 12-hour lease? All local users can reach its TCP Callsigns. This changes OS host mappings{} and needs administrator access. Type yes: ",
                        m.base,
                        wire,
                        if *persist {
                            " and installs or restarts its startup service"
                        } else {
                            " until Ctrl-C or lease expiry"
                        }
                    );
                    io::stderr().flush()?;
                    let mut response = String::new();
                    io::stdin().read_line(&mut response)?;
                    ensure!(response.trim() == "yes", "Wire join cancelled");
                }
                if !persist && terminal::enabled() {
                    terminal::progress(format_args!(
                        "Connecting to {}/{} — press Ctrl-C to leave",
                        m.base, wire
                    ));
                }
                // Authorize as the invoking operator. The worker must never
                // contact a Host using the operator's Docker, SSH or Deploy key.
                let mut gateways = Vec::new();
                let mut failures = Vec::new();
                for (name, pin) in pinned {
                    match Credential::issue(m, name, wire, pin).await {
                        Ok(credential) => gateways.push(Gateway {
                            host: name.clone(),
                            credential,
                        }),
                        Err(error) => failures.push(format!("{name}: {error:#}")),
                    }
                }
                ensure!(
                    !gateways.is_empty(),
                    "no selected pinned Host authorized Wire {wire}; check operator access:\n{}",
                    failures.join("\n")
                );
                for failure in failures {
                    eprintln!("Wire gateway unavailable for this lease: {failure}");
                }
                let profile = Profile {
                    base: m.base.clone(),
                    wire: wire.clone(),
                    iroh: m.iroh.clone(),
                    gateways,
                };
                ensure!(
                    control::now()? < profile.expires(),
                    "Wire authorization expired; rerun wire join"
                );
                Request::Join {
                    profile,
                    persist: *persist,
                }
            }
            Self::Leave { base, wire } => {
                let base = base
                    .as_deref()
                    .or_else(|| manifest.map(|m| m.base.as_str()))
                    .context("specify --base or use the project Manifest")?;
                validate_names(base, wire)?;
                Request::Leave {
                    base: base.into(),
                    wire: wire.clone(),
                }
            }
            Self::Status { base, wire } => {
                validate_names(
                    base.as_deref().unwrap_or("all"),
                    wire.as_deref().unwrap_or("default"),
                )?;
                Request::Status {
                    base: base.clone(),
                    wire: wire.clone(),
                }
            }
        };
        admin::execute(request).await
    }
}
