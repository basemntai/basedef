//! A join session owns all its streams. Unlike ordinary workload streams,
//! none may outlive the applied directory or the user's authority to dial it.
use anyhow::{Context as _, Result, bail, ensure};
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use iroh::{EndpointId, endpoint::Connection};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    time::{sleep, timeout},
};

use super::{Directory, SETUP, connect};
use crate::{
    control,
    wire::join::{self, Delegation, Route, Transfer},
};

// Dropping the accept loop on Apply closes the old registry on the laptop
// immediately, even when the same Endpoint remains bound for the new plan.
struct Lease(Connection);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.close(1u32.into(), b"Wire session ended");
    }
}

pub(super) async fn serve(
    conn: Connection,
    gateway: EndpointId,
    directory: &Directory,
) -> Result<()> {
    let lease = Lease(conn);
    let connection = &lease.0;
    let (mut reply, delegation) = timeout(SETUP, async {
        let (send, mut recv) = connection.accept_bi().await?;
        let delegation: Delegation = serde_json::from_slice(&recv.read_to_end(2048).await?)?;
        delegation.verify(&directory.ctx.base, gateway, connection.remote_id())?;
        Ok::<_, anyhow::Error>((send, delegation))
    })
    .await??;

    let expiry = sleep(delegation.lease()?);
    let routes: Vec<_> = directory
        .calls
        .iter()
        .filter_map(|(route, call)| (call.scope.as_ref() == delegation.wire()).then_some(route))
        .collect();
    ensure!(!routes.is_empty(), "no TCP Callsigns on this Wire");
    let run = async {
        let bytes = serde_json::to_vec(&routes)?;
        timeout(SETUP, reply.write_chunk(bytes.into())).await??;
        reply.finish()?;
        forward(connection, directory, delegation.expires(), &routes).await
    };
    // Cancelling `run` drops all forwarding futures, including quiet streams.
    tokio::select! {
        biased;
        _ = expiry => bail!("Wire credential expired"),
        result = run => result,
    }
}

async fn forward(
    connection: &Connection,
    directory: &Directory,
    expires: u64,
    routes: &[&Route],
) -> Result<()> {
    let mut streams = FuturesUnordered::new();
    loop {
        tokio::select! {
            _ = streams.next(), if !streams.is_empty() => (),
            stream = connection.accept_bi() => {
                let (send, recv) = stream?;
                let mut stream = Transfer::new(io::join(recv, send));
                let Ok(permit) = directory.slots.try_acquire() else { continue; };
                streams.push(async move {
                    let _permit = permit;
                    let index = timeout(SETUP, stream.inner.read_u16()).await??;
                    let route = *routes.get(index as usize).context("unknown Wire route")?;
                    // Bind both the name (including placement) and port to this
                    // exact installed directory. No address comes from a peer.
                    let call = &directory.calls[route];
                    ensure!(control::now()? < expires, "Wire credential expired");
                    let backend = timeout(join::SETUP, connect(directory, &call.key, &call.target)).await??;
                    stream.inner.write_u8(0).await?;
                    backend.relay(&mut stream.inner).await?;
                    stream.finish();
                    Ok::<_, anyhow::Error>(())
                });
            }
        }
    }
}
