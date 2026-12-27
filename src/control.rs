//! One pinned, authenticated operator request per QUIC connection.
//! The enrolled Deploy key proves possession on this exact TLS session.

mod auth;

#[cfg(target_os = "linux")]
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
#[cfg(target_os = "linux")]
use iroh::endpoint::Incoming;
#[cfg(any(target_os = "linux", test))]
use iroh::endpoint::{QuicTransportConfig, SendStream};
use iroh::{Endpoint, PublicKey, endpoint::Connection};
#[cfg(target_os = "linux")]
use tokio::sync::{Semaphore, mpsc};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    time::timeout,
};

#[cfg(target_os = "linux")]
use crate::{Context, rpc};
use crate::{
    iroh_config::{self, PrivateIroh},
    rpc::Request,
};
#[cfg(target_os = "linux")]
use auth::AuthorizedKey;
#[cfg(target_os = "linux")]
pub use auth::agent_id;
use auth::{Proof, deploy_key};
#[cfg(target_os = "linux")]
pub(crate) use auth::{add_key, keys, remove_key};
pub(crate) use auth::{generate_key, now};

const ALPN: &[u8] = b"basedef/control/deploy-key/1";
const MAX_REQUEST: usize = 2 * 1024 * 1024;
const MAX_LINE: usize = 8 * 1024 * 1024;
const HANDSHAKE: Duration = Duration::from_secs(30);
#[cfg(any(target_os = "linux", test))]
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

fn channel(connection: &Connection) -> Result<[u8; 32]> {
    let mut binding = [0; 32];
    connection
        .export_keying_material(&mut binding, b"EXPORTER-basedef-operator", ALPN)
        .map_err(|_| anyhow!("could not bind credentials to the control connection"))?;
    Ok(binding)
}

#[cfg(any(target_os = "linux", test))]
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(1u32.into())
        .max_concurrent_uni_streams(0u32.into())
        .datagram_receive_buffer_size(None)
        .receive_window((256 * 1024u32).into())
        .send_window(1024 * 1024)
        .build()
}

#[cfg(target_os = "linux")]
pub async fn bind(ctx: &Context) -> Result<Endpoint> {
    Ok(iroh_config::host(ctx.iroh.as_deref())?
        .clear_ip_transports()
        .secret_key(auth::agent_key(ctx)?)
        .alpns(vec![ALPN.to_vec()])
        .transport_config(transport())
        .bind()
        .await?)
}

#[cfg(target_os = "linux")]
pub async fn serve(ctx: Context, endpoint: &Endpoint) -> Result<()> {
    let state = Arc::new(ctx);
    let slots = Arc::new(Semaphore::new(32));
    while let Some(incoming) = endpoint.accept().await {
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            incoming.refuse();
            continue;
        };
        let state = state.clone();
        tokio::spawn(async move {
            let _slot = slot;
            if handle(incoming, &state).await.is_err() {
                // Transport errors can contain untrusted peer-supplied text.
                eprintln!("control connection interrupted");
            }
        });
    }
    bail!("control endpoint closed")
}

#[cfg(target_os = "linux")]
async fn handle(incoming: Incoming, ctx: &Context) -> Result<()> {
    // Complete the handshake before accepting data; never execute in 0-RTT.
    let (connection, mut send, mut recv) = timeout(HANDSHAKE, async {
        let connection = incoming.await?;
        let (send, recv) = connection.accept_bi().await?;
        Ok::<_, anyhow::Error>((connection, send, recv))
    })
    .await??;
    let bytes = timeout(HANDSHAKE, recv.read_to_end(MAX_REQUEST)).await??;
    let request = (|| {
        let (proof, req): (Proof, Request) = serde_json::from_slice(&bytes)?;
        drop(bytes);
        let action = req
            .operator_action()
            .context("not an iroh control operation")?;
        let key = proof.authorize(ctx, &channel(&connection)?)?;
        Ok::<_, anyhow::Error>((key, action, req))
    })();
    match request {
        Ok((key, action, req)) => {
            eprintln!("control allowed deploy key {:?} {action}", key.name);
            execute(ctx, req, action, &key, &mut send).await?;
        }
        Err(_) => {
            eprintln!("control rejected {}", connection.remote_id());
            send_text(
                &mut send,
                ERROR,
                "control request denied; check credentials and permissions".into(),
            )
            .await?;
        }
    }
    send.finish()?;
    // A QUIC close discards pending delivery. The client closes after consuming
    // the terminal status, not merely acknowledging the packets.
    let _ = timeout(HANDSHAKE, connection.closed()).await;
    Ok(())
}

// Responses are a tag, then (for text) a u32 big-endian byte length and UTF-8.
// A dropped connection is never mistaken for a successful Deploy.
const OUTPUT: u8 = 1;
const ERROR: u8 = 2;
const DONE: u8 = 3;

#[cfg(any(target_os = "linux", test))]
async fn send_text(send: &mut SendStream, kind: u8, text: String) -> Result<()> {
    ensure!(text.len() <= MAX_LINE, "control output line too large");
    let mut header = [kind, 0, 0, 0, 0];
    header[1..].copy_from_slice(&(text.len() as u32).to_be_bytes());
    timeout(WRITE_TIMEOUT, async {
        send.write_all(&header).await?;
        if !text.is_empty() {
            send.write_chunk(text.into()).await?;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[cfg(target_os = "linux")]
async fn pump(send: &mut SendStream, lines: &mut mpsc::Receiver<String>) -> Result<()> {
    while let Some(line) = lines.recv().await {
        send_text(send, OUTPUT, line).await?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn execute(
    ctx: &Context,
    req: Request,
    action: &str,
    key: &AuthorizedKey,
    send: &mut SendStream,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel(8);
    let work = rpc::run(ctx, req, tx);
    let result = if matches!(action, "read" | "exec") {
        let stopped = send.stopped();
        let run = async {
            // Deliver queued output before forwarding a command error.
            tokio::try_join!(async { Ok(work.await) }, pump(send, &mut rx))
        };
        tokio::select! {
            _ = stopped => bail!("control reader disconnected"),
            // Cancellation might interrupt a frame; close instead of appending a status.
            result = key.until_revoked(ctx) => return result,
            result = run => result?.0,
        }
    } else {
        // A disconnect doesn't cancel a rollout; drain output so it can finish.
        let (result, delivery) = tokio::join!(work, async {
            let delivered = pump(send, &mut rx).await;
            if delivered.is_err() {
                while rx.recv().await.is_some() {}
            }
            delivered
        });
        delivery?;
        result
    };
    match result {
        Ok(()) => timeout(WRITE_TIMEOUT, send.write_all(&[DONE])).await??,
        Err(error) => send_text(send, ERROR, error.to_string()).await?,
    }
    Ok(())
}

pub async fn call(
    endpoint: &str,
    private: Option<&PrivateIroh>,
    req: &Request,
    emit: impl FnMut(&str) + Send,
) -> Result<()> {
    ensure!(
        req.operator_action().is_some(),
        "this operation requires SSH or local Docker access"
    );
    let key = deploy_key()?;
    let host = endpoint
        .parse::<PublicKey>()
        .context("invalid Host control endpoint")?;
    let client = iroh_config::client(private)?
        .clear_ip_transports()
        .bind()
        .await?;
    let result = async {
        // connect authenticates the peer's TLS identity against the pinned id;
        // neither the address lookup service nor the relay is trusted with it.
        let connection = timeout(
            HANDSHAKE,
            client.connect(iroh_config::address(private, host), ALPN),
        )
        .await
        .context("control connection timed out")??;
        let proof = Proof::create(&key, &channel(&connection)?);
        let bytes = serde_json::to_vec(&(proof, req))?;
        ensure!(bytes.len() <= MAX_REQUEST, "control request too large");
        let mut recv = timeout(HANDSHAKE, async {
            let (mut send, recv) = connection.open_bi().await?;
            send.write_chunk(bytes.into()).await?;
            send.finish()?;
            Ok::<_, anyhow::Error>(recv)
        })
        .await??;
        let result = receive(&mut recv, emit).await;
        connection.close(0u32.into(), b"");
        result
    }
    .await;
    client.close().await;
    result
}

async fn receive(reader: &mut (impl AsyncRead + Unpin), mut emit: impl FnMut(&str)) -> Result<()> {
    let mut bytes = Vec::new();
    loop {
        let tag = reader
            .read_u8()
            .await
            .context("control stream ended before completion")?;
        match tag {
            DONE => return Ok(()),
            OUTPUT | ERROR => {
                let len = reader.read_u32().await? as usize;
                ensure!(len <= MAX_LINE, "control output line too large");
                bytes.resize(len, 0);
                reader.read_exact(&mut bytes).await?;
                let text = std::str::from_utf8(&bytes)?;
                if tag == ERROR {
                    bail!("{text}");
                }
                emit(text);
            }
            _ => bail!("unknown control response"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use iroh::SecretKey;
    use iroh::endpoint::presets;

    #[tokio::test]
    async fn missing_status_and_oversize_frames_fail_closed() {
        for bytes in [
            [OUTPUT, 0, 0, 0, 0],
            [OUTPUT, 0xff, 0xff, 0xff, 0xff],
            [ERROR, 0, 0, 0, 1],
        ] {
            assert!(receive(&mut bytes.as_slice(), |_| {}).await.is_err());
        }
    }

    struct Loopback {
        host: Endpoint,
        client: Endpoint,
    }

    impl Loopback {
        async fn bind() -> Result<Self> {
            let endpoint = || {
                Endpoint::builder(presets::Minimal)
                    .clear_ip_transports()
                    .bind_addr("127.0.0.1:0")
            };
            let host = endpoint()?
                .alpns(vec![ALPN.to_vec()])
                .transport_config(transport())
                .bind()
                .await?;
            let client = endpoint()?.bind().await?;
            Ok(Self { host, client })
        }

        async fn connect(&self) -> Result<Connection> {
            let address =
                iroh::EndpointAddr::new(self.host.id()).with_ip_addr(self.host.bound_sockets()[0]);
            Ok(self.client.connect(address, ALPN).await?)
        }

        #[cfg(target_os = "linux")]
        async fn request<P: serde::Serialize>(
            &self,
            ctx: &Context,
            req: Request,
            sign: impl FnOnce(&[u8; 32]) -> P,
        ) -> Result<Vec<String>> {
            // Production spawns the Host handler independently. Keep that
            // large future out of the loopback client's nested join frames.
            let server = Box::pin(async {
                let incoming = self.host.accept().await.context("listener closed")?;
                handle(incoming, ctx).await
            });
            let caller = async {
                let connection = self.connect().await?;
                let proof = sign(&channel(&connection)?);
                let (mut send, mut recv) = connection.open_bi().await?;
                send.write_chunk(serde_json::to_vec(&(proof, req))?.into())
                    .await?;
                send.finish()?;

                let mut lines = Vec::new();
                let result = receive(&mut recv, |line| lines.push(line.to_owned())).await;
                // Even on rejection, consume the terminal frame and FIN before closing.
                assert_eq!(recv.read(&mut [0]).await?, None);
                connection.close(0u32.into(), b"");
                Ok::<_, anyhow::Error>((lines, result))
            };
            let ((), (lines, result)) = timeout(Duration::from_secs(5), async {
                tokio::try_join!(server, caller)
            })
            .await??;
            if let Err(error) = &result {
                assert!(
                    lines.is_empty(),
                    "unexpected output before {error}: {lines:?}"
                );
            }
            result?;
            Ok(lines)
        }
    }

    #[cfg(target_os = "linux")]
    fn assert_denied(reply: Result<Vec<String>>) {
        assert_eq!(
            reply.unwrap_err().to_string(),
            "control request denied; check credentials and permissions"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn legacy_controller_proof_cannot_deploy() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let ctx = crate::agent::test_context(tmp.path())?;
        let key = SecretKey::generate();
        add_key(&ctx, "ci", key.public())?;
        let net = Loopback::bind().await?;
        let req = Request::Deploy {
            service: "api".into(),
            version: "v1".into(),
            local: false,
        };
        assert_denied(
            net.request(
                &ctx,
                req,
                |binding| serde_json::json!({"Controller": [key.public(), key.sign(binding)]}),
            )
            .await,
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn deploy_key_can_operate_but_cannot_manage_keys() -> Result<()> {
        use crate::rpc::LeaseAction;

        let tmp = tempfile::tempdir()?;
        let ctx = crate::agent::test_context(tmp.path())?;
        let key = SecretKey::generate();
        let replacement = SecretKey::generate().public();
        let net = Loopback::bind().await?;
        let sign = |binding: &[u8; 32]| Proof::create(&key, binding);
        let read = || Request::Lock(None);
        assert_denied(net.request(&ctx, read(), sign).await);
        add_key(&ctx, "automation", key.public())?;

        net.request(&ctx, Request::Lock(Some(true)), sign).await?;
        assert_eq!(net.request(&ctx, read(), sign).await?, ["locked (manual)"]);
        let deploy = Request::Deploy {
            service: "api".into(),
            version: "v1".into(),
            local: true,
        };
        assert_eq!(
            net.request(&ctx, deploy, sign)
                .await
                .unwrap_err()
                .to_string(),
            "Deploy lock is held"
        );
        let exec = Request::Exec {
            service: "api".into(),
            argv: vec![],
        };
        assert_eq!(
            net.request(&ctx, exec, sign).await.unwrap_err().to_string(),
            "command required"
        );
        let join = Request::WireJoin {
            base: "different-base".into(),
            wire: "default".into(),
            gateway: crate::wire::join::wire_public_key(&ctx)?,
            subject: replacement,
        };
        assert_eq!(
            net.request(&ctx, join, sign).await.unwrap_err().to_string(),
            "wrong Base for this Wire gateway"
        );

        let enroll = Request::AddDeployKey {
            name: "other".into(),
            key: replacement,
        };
        for req in [
            Request::DeployKeys,
            Request::RemoveDeployKey {
                name: "automation".into(),
                expected: None,
            },
            Request::Locked {
                owner: [1; 16],
                request: Box::new(enroll.clone()),
            },
            enroll,
        ] {
            assert_denied(net.request(&ctx, req, sign).await);
        }
        assert_eq!(
            keys(&ctx)?,
            std::collections::BTreeMap::from([("automation".into(), key.public())])
        );
        net.request(&ctx, Request::Lock(Some(false)), sign).await?;
        let audit = net.request(&ctx, Request::Audit, sign).await?;
        assert_eq!(audit.len(), 2);
        assert!(audit[0].ends_with(" edge lock acquired"));
        assert!(audit[1].ends_with(" edge lock released"));

        // Valid Locked operations still reach the Release validator.
        let manifest = serde_json::json!({
            "base": ctx.base, "hosts": {"edge": {}},
            "services": {"api": {"hosts": ["edge"], "artifact": "api"}}
        });
        std::fs::write(
            ctx.root.join("manifest.json"),
            serde_json::to_vec(&manifest)?,
        )?;
        let owner = [1; 16];
        let lease = |action| Request::DeployLock {
            action,
            owner,
            service: Some("api".into()),
        };
        net.request(&ctx, lease(LeaseAction::Acquire), sign).await?;
        let locked = Request::Locked {
            owner,
            request: Box::new(Request::Deploy {
                service: "api".into(),
                version: "invalid tag".into(),
                local: false,
            }),
        };
        let error = net.request(&ctx, locked, sign).await.unwrap_err();
        assert!(error.to_string().contains("valid Release tag"));
        net.request(&ctx, lease(LeaseAction::Release), sign).await?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn deploy_key_approval_is_per_host_revocable_and_bound_to_each_connection() -> Result<()>
    {
        let first = tempfile::tempdir()?;
        let first_ctx = crate::agent::test_context(first.path())?;
        let first_host = Loopback::bind().await?;
        let second = tempfile::tempdir()?;
        let second_ctx = crate::agent::test_context(second.path())?;
        let second_host = Loopback::bind().await?;
        let key = SecretKey::generate();
        let sign = |binding: &[u8; 32]| Proof::create(&key, binding);
        let read = || Request::Lock(None);
        add_key(&first_ctx, "ci", key.public())?;

        let mut previous = [0; 32];
        assert_eq!(
            first_host
                .request(&first_ctx, read(), |binding| {
                    previous = *binding;
                    sign(binding)
                })
                .await?,
            ["unlocked"]
        );
        assert_denied(second_host.request(&second_ctx, read(), sign).await);
        add_key(&second_ctx, "ci", key.public())?;
        assert_denied(
            first_host
                .request(&first_ctx, read(), |_| sign(&previous))
                .await,
        );
        assert_denied(
            second_host
                .request(&second_ctx, read(), |_| sign(&previous))
                .await,
        );

        remove_key(&first_ctx, "ci")?;
        assert_denied(first_host.request(&first_ctx, read(), sign).await);
        assert_eq!(
            second_host.request(&second_ctx, read(), sign).await?,
            ["unlocked"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn quic_output_arrives_before_terminal_error() -> Result<()> {
        let net = Loopback::bind().await?;
        let seen = tokio::sync::Notify::new();
        let server = async {
            let connection = net.host.accept().await.context("listener closed")?.await?;
            let (mut send, mut recv) = connection.accept_bi().await?;
            recv.read_to_end(MAX_REQUEST).await?;
            send_text(&mut send, OUTPUT, "first\nsecond".into()).await?;
            seen.notified().await;
            send_text(&mut send, ERROR, "exited 1".into()).await?;
            send.finish()?;
            connection.closed().await;
            Ok::<_, anyhow::Error>(())
        };
        let caller = async {
            let connection = net.connect().await?;
            let (mut send, mut recv) = connection.open_bi().await?;
            send.write_all(b"request").await?;
            send.finish()?;
            let error = receive(&mut recv, |text| {
                assert_eq!(text, "first\nsecond");
                seen.notify_one();
            })
            .await
            .unwrap_err();
            connection.close(0u32.into(), b"");
            assert_eq!(error.to_string(), "exited 1");
            Ok::<_, anyhow::Error>(())
        };
        timeout(Duration::from_secs(5), async {
            tokio::try_join!(caller, server)
        })
        .await??;
        Ok(())
    }
}
