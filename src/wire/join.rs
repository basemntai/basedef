//! The first stream proves the pinned gateway delegated access to the
//! authenticated QUIC endpoint. Subsequent streams carry only a session-local
//! route index, never an address, port, or name to resolve.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, ensure};
use iroh::{
    Endpoint, EndpointId, SecretKey, Signature,
    endpoint::{Connection, PortmapperConfig, QuicTransportConfig, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    control, host,
    iroh_config::{self, PrivateIroh},
    manifest::{Manifest, label},
    rpc::Request,
};

pub(super) const ALPN: &[u8] = b"basedef/wire-join/2";
pub(super) const SETUP: Duration = Duration::from_secs(30);
const LEASE_SECONDS: u64 = 12 * 60 * 60;
// The bridge admits at most 2045 names, each at most three DNS labels + .wire.
const MAX_REGISTRY: usize = 512 * 1024;

pub(super) fn transport() -> Result<QuicTransportConfig> {
    // Detect a killed Switchboard or sleeping laptop without timing out quiet
    // but healthy TCP pools. Both endpoints send keepalives.
    Ok(QuicTransportConfig::builder()
        .keep_alive_interval(Duration::from_secs(3))
        .max_idle_timeout(Some(Duration::from_secs(10).try_into()?))
        .max_concurrent_uni_streams(0u32.into())
        .datagram_receive_buffer_size(None)
        .build())
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Route {
    pub name: String,
    pub port: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    base: String,
    wire: String,
    gateway: EndpointId,
    subject: EndpointId,
    issued: u64,
    expires: u64,
}

impl Claims {
    fn message(&self) -> Result<Vec<u8>> {
        ensure!(
            label(&self.base)
                && self.base.len() <= 50
                && label(&self.wire)
                && self.gateway != self.subject
                && (1..=LEASE_SECONDS).contains(&self.expires.saturating_sub(self.issued)),
            "invalid Wire delegation"
        );
        Ok(serde_json::to_vec(&(ALPN, self))?)
    }
}

// The Switchboard verifies the signature with its own public key and matches
// the subject against the identity authenticated by the full TLS handshake.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Delegation {
    claims: Claims,
    signature: Signature,
}

impl Delegation {
    #[cfg(any(target_os = "linux", test))]
    fn sign(
        key: &SecretKey,
        base: &str,
        wire: &str,
        subject: EndpointId,
        issued: u64,
        expires: u64,
    ) -> Result<Self> {
        let claims = Claims {
            base: base.into(),
            wire: wire.into(),
            gateway: key.public(),
            subject,
            issued,
            expires,
        };
        let signature = key.sign(&claims.message()?);
        Ok(Self { claims, signature })
    }

    pub(super) fn verify(
        &self,
        base: &str,
        gateway: EndpointId,
        subject: EndpointId,
    ) -> Result<()> {
        ensure!(
            self.claims.base == base && self.claims.gateway == gateway,
            "wrong Wire gateway or Base"
        );
        ensure!(
            self.claims.subject == subject,
            "wrong Wire session identity"
        );
        gateway.verify(&self.claims.message()?, &self.signature)?;
        Ok(())
    }

    pub(super) fn wire(&self) -> &str {
        &self.claims.wire
    }

    pub(super) fn expires(&self) -> u64 {
        self.claims.expires
    }

    #[cfg(target_os = "linux")]
    pub(super) fn lease(&self) -> Result<Duration> {
        ensure!(
            control::now()? >= self.claims.issued,
            "Wire credential is not yet valid"
        );
        let left = remaining(self.expires())?;
        ensure!(!left.is_zero(), "Wire credential expired");
        Ok(left)
    }
}

pub(crate) fn remaining(expires: u64) -> Result<Duration> {
    Ok(Duration::from_secs(expires).saturating_sub(SystemTime::now().duration_since(UNIX_EPOCH)?))
}

#[cfg(target_os = "linux")]
pub(crate) fn wire_public_key(ctx: &crate::Context) -> Result<iroh::PublicKey> {
    Ok(super::wire_key(ctx)?.public())
}

/// Issue only after operator authorization on the agent. The Wire private
/// key stays on the Host; the requester supplies only its ephemeral public key.
#[cfg(target_os = "linux")]
pub(crate) fn authorize(
    ctx: &crate::Context,
    base: &str,
    wire: &str,
    gateway: EndpointId,
    subject: EndpointId,
) -> Result<String> {
    ensure!(ctx.base == base, "wrong Base for this Wire gateway");
    let m = ctx.manifest()?;
    ensure!(
        m.base == base && m.hosts.contains_key(&ctx.host),
        "installed Manifest does not match this Wire gateway"
    );
    ensure!(
        wire == "default" || m.wires.contains_key(wire),
        "Wire {wire} is not in the installed Manifest"
    );
    let key = super::wire_key(ctx)?;
    ensure!(
        key.public() == gateway,
        "Wire gateway pin does not match this Host"
    );
    let now = control::now()?;
    let delegation = Delegation::sign(&key, base, wire, subject, now, now + LEASE_SECONDS)?;
    Ok(serde_json::to_string(&delegation)?)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Credential {
    key: SecretKey,
    delegation: Delegation,
}

impl Credential {
    pub(crate) async fn issue(m: &Manifest, name: &str, wire: &str, pin: &str) -> Result<Self> {
        let gateway = pin.parse().context("invalid Host Wire pin")?;
        let key = SecretKey::generate();
        let response = host::request(
            m,
            name,
            &Request::WireJoin {
                base: m.base.clone(),
                wire: wire.into(),
                gateway,
                subject: key.public(),
            },
        )
        .await?;
        let delegation = serde_json::from_str(&response)
            .context("invalid Wire credential response; check the Host agent version")?;
        let credential = Self { key, delegation };
        credential.verify(&m.base, wire, gateway)?;
        ensure!(
            control::now()? < credential.expires(),
            "Wire credential expired"
        );
        Ok(credential)
    }

    fn verify(&self, base: &str, wire: &str, gateway: EndpointId) -> Result<()> {
        ensure!(self.delegation.wire() == wire, "wrong Wire delegation");
        self.delegation.verify(base, gateway, self.key.public())
    }

    pub(crate) fn validate(&self, base: &str, wire: &str) -> Result<()> {
        self.verify(base, wire, self.delegation.claims.gateway)
    }

    pub(crate) fn expires(&self) -> u64 {
        self.delegation.expires()
    }

    pub(crate) async fn connect(&self, private: Option<&PrivateIroh>) -> Result<Session> {
        ensure!(control::now()? < self.expires(), "Wire credential expired");
        // Outgoing only: resolve the enrolled gateway without publishing the
        // laptop, accepting connections, or requesting a router port mapping.
        let client = iroh_config::client(private)?
            .secret_key(self.key.clone())
            .portmapper_config(PortmapperConfig::Disabled)
            .transport_config(transport()?)
            .bind()
            .await?;
        self.join(client, private).await
    }

    async fn join(&self, client: Endpoint, private: Option<&PrivateIroh>) -> Result<Session> {
        let gateway = iroh_config::address(private, self.delegation.claims.gateway);
        let connection = timeout(SETUP, client.connect(gateway, ALPN))
            .await
            .context("Wire gateway connection timed out")??;
        let routes = timeout(SETUP, async {
            let (mut send, mut recv) = connection.open_bi().await?;
            send.write_chunk(serde_json::to_vec(&self.delegation)?.into())
                .await?;
            send.finish()?;
            let bytes = recv.read_to_end(MAX_REGISTRY).await?;
            let routes: Vec<Route> = serde_json::from_slice(&bytes)?;
            ensure!(
                (1..=2045).contains(&routes.len()) && routes.windows(2).all(|r| r[0] < r[1]),
                "invalid Wire route registry"
            );
            Ok::<_, anyhow::Error>(routes)
        })
        .await
        .context("Wire join timed out")?
        .context(
            "Wire join denied or unavailable; check the gateway version, lease and Callsigns",
        )?;
        Ok(Session {
            routes,
            connection,
            _endpoint: client,
        })
    }
}

pub(crate) struct Session {
    pub routes: Vec<Route>,
    connection: Connection,
    _endpoint: Endpoint,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.connection.close(0u32.into(), b"");
    }
}

impl Session {
    pub(crate) async fn closed(&self) {
        self.connection.closed().await;
    }

    pub(crate) async fn forward(&self, route: &Route, stream: TcpStream) -> Result<()> {
        let mut local = Transfer::new(stream);
        let index = self
            .routes
            .binary_search(route)
            .ok()
            .context("unregistered Wire route")?;
        let mut remote = timeout(SETUP, async {
            let (mut send, recv) = self.connection.open_bi().await?;
            send.write_u16(index.try_into()?).await?;
            let mut remote = Transfer::new(io::join(recv, send));
            ensure!(remote.inner.read_u8().await? == 0, "Wire route unavailable");
            Ok::<_, anyhow::Error>(remote)
        })
        .await??;
        // Do not read even one application byte before the final replica is
        // connected. A failure from here on is terminal, never a replay.
        io::copy_bidirectional(&mut local.inner, &mut remote.inner).await?;
        local.finish();
        remote.finish();
        Ok(())
    }
}

// copy_bidirectional propagates half-closes. On error or cancellation a plain
// drop would instead synthesize a successful FIN, even for a truncated reply.
pub(super) trait Reset {
    fn reset(&mut self);
}

impl Reset for TcpStream {
    fn reset(&mut self) {
        let _ = self.set_zero_linger();
    }
}

impl Reset for io::Join<RecvStream, SendStream> {
    fn reset(&mut self) {
        let _ = self.writer_mut().reset(1u32.into());
    }
}

pub(super) struct Transfer<T: Reset> {
    pub(super) inner: T,
    finished: bool,
}

impl<T: Reset> Transfer<T> {
    pub(super) fn new(inner: T) -> Self {
        Self {
            inner,
            finished: false,
        }
    }

    pub(super) fn finish(mut self) {
        self.finished = true;
    }
}

impl<T: Reset> Drop for Transfer<T> {
    fn drop(&mut self) {
        if !self.finished {
            self.inner.reset();
        }
    }
}

#[cfg(test)]
mod tests;
