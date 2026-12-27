//! Provision iroh access through Docker. Only the public half reaches a Host.

use super::{deploy_key_set, identity, local};
use crate::{
    control,
    manifest::{Manifest, label},
    report,
    rpc::Request,
};
use anyhow::{Context as _, Result, ensure};
use clap::Subcommand;
use std::collections::BTreeMap;

#[derive(Subcommand)]
pub(crate) enum DeployKey {
    /// Authorize a new key on selected Hosts. Stdout is the private key; store it securely.
    Create { name: String },
    /// Show names and public keys registered on each selected Host.
    List,
    /// Reject new connections from this key on selected Hosts.
    Revoke { name: String },
}

impl DeployKey {
    pub(crate) async fn run(self, m: &Manifest, hosts: &[String]) -> Result<()> {
        ensure!(
            !deploy_key_set(),
            "unset BASEDEF_DEPLOY_KEY to manage Deploy keys over SSH or local Docker"
        );
        if let Self::Create { name } | Self::Revoke { name } = &self {
            ensure!(label(name), "Deploy key name must be a lowercase DNS label");
        }
        for host in hosts {
            ensure!(
                m.hosts[host].endpoint.is_some() && m.wire.peers.contains_key(host),
                "{host}: Deploy keys require both verified Host pins"
            );
        }
        if let Self::Create { name } = self {
            return create(m, hosts, name).await;
        }

        // A failed connection must not prevent revocation on other Hosts.
        let mut result = Ok(());
        for host in hosts {
            if let Err(error) = self.run_on(m, host).await {
                result = result.and(Err(error.context(format!("Host {host}"))));
            }
        }
        result
    }

    async fn run_on(&self, m: &Manifest, host: &str) -> Result<()> {
        identity(m, host).await?;
        match self {
            Self::List => {
                let mut line = String::new();
                local(m, host, &Request::DeployKeys, |s| line.push_str(s)).await?;
                let keys: BTreeMap<String, iroh::PublicKey> =
                    serde_json::from_str(&line).context("invalid Host Deploy key list")?;
                if report::machine() {
                    report::emit(
                        serde_json::json!({"event":"deploy_keys","host":host,"keys":keys}),
                    );
                } else if keys.is_empty() {
                    println!("[{host}] No Deploy keys");
                } else {
                    for (name, key) in keys {
                        println!("[{host}] {name} {key}");
                    }
                }
            }
            Self::Revoke { name } => {
                let request = Request::RemoveDeployKey {
                    name: name.clone(),
                    expected: None,
                };
                local(m, host, &request, |_| {}).await?;
                if report::machine() {
                    report::emit(
                        serde_json::json!({"event":"deploy_key_revoked","host":host,"name":name}),
                    );
                } else {
                    println!("[{host}] Revoked Deploy key {name}");
                }
            }
            Self::Create { .. } => unreachable!(),
        }
        Ok(())
    }
}

async fn create(m: &Manifest, hosts: &[String], name: String) -> Result<()> {
    for host in hosts {
        identity(m, host).await?;
    }
    let (key, private) = control::generate_key();
    let add = Request::AddDeployKey {
        name: name.clone(),
        key,
    };
    for (index, host) in hosts.iter().enumerate() {
        if let Err(error) = local(m, host, &add, |_| {}).await {
            // Include the failing Host: its acknowledgement may have been lost.
            let undo = Request::RemoveDeployKey {
                name,
                expected: Some(key),
            };
            for target in &hosts[..=index] {
                if local(m, target, &undo, |_| {}).await.is_err() {
                    eprintln!(
                        "warning: {target}: could not confirm cleanup; inspect `basedef deploy-key list`"
                    );
                }
            }
            return Err(error.context(format!("{host}: could not create Deploy key")));
        }
    }
    if report::machine() {
        report::emit(
            serde_json::json!({"event":"deploy_key","name":name,"hosts":hosts,"key":private}),
        );
    } else {
        println!("{private}");
    }
    Ok(())
}
