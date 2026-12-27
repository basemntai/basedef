use super::*;

#[test]
fn delegated_key_is_bound_to_purpose_base_wire_gateway_and_tls_identity() -> Result<()> {
    let signer = SecretKey::generate();
    let gateway = signer.public();
    let key = SecretKey::generate();
    let subject = key.public();
    let first = Credential {
        key,
        delegation: Delegation::sign(&signer, "prod", "team", subject, 1, 61)?,
    };
    let other = SecretKey::generate().public();
    let mut profile: Credential = serde_json::from_slice(&serde_json::to_vec(&first)?)?;
    profile.validate("prod", "team")?;
    assert!(profile.validate("other", "team").is_err());
    assert!(profile.validate("prod", "default").is_err());
    let cert = &mut profile.delegation;
    assert!(cert.verify("prod", gateway, other).is_err());
    assert!(cert.verify("prod", other, subject).is_err());
    cert.claims.base = "other".into();
    assert!(cert.verify("other", gateway, subject).is_err());
    cert.claims.base = "prod".into();
    cert.claims.wire = "default".into();
    assert!(cert.verify("prod", gateway, subject).is_err());
    cert.claims.wire = "team".into();
    cert.claims.expires += 1;
    assert!(cert.verify("prod", gateway, subject).is_err());
    cert.claims.expires -= 1;
    cert.signature = signer.sign(&serde_json::to_vec(&(
        b"basedef/deploy/v1".as_slice(),
        &cert.claims,
    ))?);
    assert!(profile.validate("prod", "team").is_err());
    assert!(Delegation::sign(&signer, "prod", "team", subject, 1, LEASE_SECONDS + 2).is_err());
    Ok(())
}

#[cfg(target_os = "linux")]
mod loopback {
    use std::{net::Ipv4Addr, sync::Arc};

    use iroh::{
        address_lookup::memory::MemoryLookup,
        endpoint::{NetReportConfig, presets},
    };
    use serde_json::json;
    use tokio::{net::TcpListener, task::JoinHandle};

    use super::*;
    use crate::{
        Context, agent,
        manifest::Manifest,
        wire::{Bridge, sidecars::Topology, wire_key},
    };

    struct Host {
        ctx: Context,
        replica: TcpListener,
        _root: tempfile::TempDir,
    }

    impl Host {
        async fn new(base: &str, name: &str, subnet: u8, service: &str) -> Result<Self> {
            let root = tempfile::tempdir()?;
            let mut ctx = agent::test_context(root.path())?;
            ctx.base = base.into();
            ctx.host = name.into();
            ctx.wire = Bridge::new(name, Ipv4Addr::new(127, 42, subnet, 2));
            let replica = TcpListener::bind("127.0.0.1:0").await?;
            ctx.live
                .write()
                .await
                .insert(service.into(), vec![replica.local_addr()?.to_string()]);
            Ok(Self {
                ctx,
                replica,
                _root: root,
            })
        }

        fn id(&self) -> Result<EndpointId> {
            Ok(wire_key(&self.ctx)?.public())
        }

        async fn start(&self, m: &Manifest, lookup: &MemoryLookup) -> Result<()> {
            self.ctx
                .switchboard
                .lock()
                .await
                .apply_loopback(&self.ctx, m, Ipv4Addr::LOCALHOST, lookup)
                .await?;
            crate::state::save(
                &self.ctx.root.join("manifest.json"),
                &serde_json::to_vec(m)?,
            )
        }

        fn credential(&self, wire: &str) -> Result<Credential> {
            let key = SecretKey::generate();
            let response = authorize(&self.ctx, &self.ctx.base, wire, self.id()?, key.public())?;
            let delegation = serde_json::from_str(&response)?;
            Ok(Credential { key, delegation })
        }
    }

    async fn endpoint(key: &SecretKey, lookup: &MemoryLookup) -> Result<Endpoint> {
        Ok(Endpoint::builder(presets::Minimal)
            .secret_key(key.clone())
            .portmapper_config(PortmapperConfig::Disabled)
            .net_report_config(NetReportConfig::minimal())
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")?
            .address_lookup(lookup.clone())
            .bind()
            .await?)
    }

    async fn join(credential: &Credential, lookup: &MemoryLookup) -> Result<Arc<Session>> {
        let client = endpoint(&credential.key, lookup).await?;
        Ok(Arc::new(credential.join(client, None).await?))
    }

    async fn open(
        session: &Arc<Session>,
        route: Route,
    ) -> Result<(TcpStream, JoinHandle<Result<()>>)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let caller = TcpStream::connect(listener.local_addr()?).await?;
        let (stream, _) = listener.accept().await?;
        let session = session.clone();
        let task = tokio::spawn(async move { session.forward(&route, stream).await });
        Ok((caller, task))
    }

    async fn exchange(session: &Arc<Session>, route: Route, host: &Host) -> Result<()> {
        let (mut caller, task) = open(session, route).await?;
        let mut backend = host.replica.accept().await?.0;
        backend.write_all(b"220 ready\r\n").await?;
        let mut greeting = [0; 11];
        caller.read_exact(&mut greeting).await?;
        assert_eq!(&greeting, b"220 ready\r\n");
        caller.write_all(b"QUIT\r\n").await?;
        caller.shutdown().await?;
        let mut request = Vec::new();
        backend.read_to_end(&mut request).await?;
        assert_eq!(request, b"QUIT\r\n");
        backend.write_all(b"221 bye\r\n").await?;
        backend.shutdown().await?;
        let mut reply = Vec::new();
        caller.read_to_end(&mut reply).await?;
        assert_eq!(reply, b"221 bye\r\n");
        task.await??;
        Ok(())
    }

    #[tokio::test]
    async fn registry_limits_dials_and_reuses_nearest_exact_and_imported_routes() -> Result<()> {
        timeout(Duration::from_secs(8), async {
            let api = Host::new("prod", "api", 1, "storage").await?;
            let db = Host::new("prod", "db", 2, "storage").await?;
            let inference = Host::new("other", "inference", 3, "model").await?;
            let gateway = api.id()?;
            let port = api.replica.local_addr()?.port();
            let route = |name: &str| Route { name: name.into(), port };
            // A Wire lease covers explicit TCP Callsigns, including imports.
            let mut m: Manifest = serde_json::from_value(json!({
                "base":"prod", "hosts":{"api":{},"db":{}},
                "wire":{"peers":{"api":gateway.to_string(),"db":db.id()?.to_string()}},
                "wires":{"team":{"peers":{"inference":{
                    "base":"other", "key":inference.id()?.to_string(), "imports":{"storage":port}
                }}}},
                "services":{"api":{"hosts":["api"],"artifact":"api","callsign":"web","port":port,"wires":["team"]}},
                "accessories":{"storage":{"hosts":["api","db"],"artifact":"db","callsign":"cache","port":port,"wires":["default","team"]}}
            }))?;
            let other: Manifest = serde_json::from_value(json!({
                "base":"other", "hosts":{"inference":{}},
                "wires":{"team":{"peers":{"api":{
                    "base":"prod", "key":gateway.to_string(), "exports":["storage"]
                }}}},
                "services":{"model":{"hosts":["inference"],"artifact":"model","callsign":"storage","port":port,"wires":["team"]}}
            }))?;
            m.validate()?;
            other.validate()?;
            let lookup = MemoryLookup::new();
            api.start(&m, &lookup).await?;
            db.start(&m, &lookup).await?;
            inference.start(&other, &lookup).await?;
            let scoped = api.credential("team")?;
            let mut forged: Credential = serde_json::from_slice(&serde_json::to_vec(&scoped)?)?;
            let subject = forged.key.public();
            assert!(authorize(&api.ctx, "other", "team", gateway, subject).is_err());
            assert!(authorize(&api.ctx, "prod", "undeclared", gateway, subject).is_err());
            assert!(authorize(&api.ctx, "prod", "team", db.id()?, subject).is_err());
            forged.delegation.signature = forged.key.sign(&forged.delegation.claims.message()?);
            assert!(join(&forged, &lookup).await.is_err());
            let impostor = endpoint(&SecretKey::generate(), &lookup).await?;
            assert!(scoped.join(impostor, None).await.is_err());
            let session = join(&scoped, &lookup).await?;
            assert_eq!(session.routes, [
                route("cache.api.team.wire"), route("cache.db.team.wire"), route("cache.team.wire"),
                route("storage.inference.team.wire"), route("storage.team.wire"),
                route("web.api.team.wire"), route("web.team.wire"),
            ]);
            let peer = session._endpoint.connect(gateway, b"basedef/wire/2/prod").await?;
            let iroh::endpoint::ConnectionError::ApplicationClosed(reason) = peer.closed().await else {
                anyhow::bail!("developer was not rejected as a Wire peer")
            };
            assert_eq!(reason.reason.as_ref(), b"unauthorized");
            let (mut forged, mut reply) = session.connection.open_bi().await?;
            forged.write_u16(u16::MAX).await?;
            assert!(reply.read_u8().await.is_err());
            let wrong_port = Route { port: port - 1, ..route("cache.team.wire") };
            for denied in [route("cache.wire"), route("cache.api.wire"), route("127.0.0.1"), wrong_port] {
                let (mut caller, task) = open(&session, denied).await?;
                assert!(task.await?.is_err());
                assert!(caller.read_u8().await.is_err());
            }

            let (mut nearest, active) = open(&session, route("cache.team.wire")).await?;
            let mut local = api.replica.accept().await?.0;
            exchange(&session, route("cache.db.team.wire"), &db).await?;
            local.write_all(b"A").await?;
            assert_eq!(nearest.read_u8().await?, b'A');
            db.ctx.live.write().await.clear();
            let (_, failed) = open(&session, route("cache.db.team.wire")).await?;
            assert!(failed.await?.is_err(), "an exact route must not fall back");

            exchange(&session, route("storage.team.wire"), &inference).await?;
            exchange(&session, route("storage.inference.team.wire"), &inference).await?;

            m.accessories.get_mut("storage").unwrap().callsign = Some("new-cache".into());
            let topology = Topology {
                bridge: Ipv4Addr::LOCALHOST,
                inbound: Ipv4Addr::LOCALHOST,
                destinations: Default::default(),
            };
            api.ctx.switchboard.lock().await.apply(&api.ctx, &m, topology, wire_key(&api.ctx)?).await?;
            session.closed().await;
            assert!(active.await?.is_err());
            assert!(local.read(&mut [0]).await.is_err(), "Apply must reset an active backend");
            let refreshed = join(&scoped, &lookup).await?;
            assert!(!refreshed.routes.contains(&route("cache.team.wire")));
            exchange(&refreshed, route("new-cache.api.team.wire"), &api).await?;
            Ok(())
        }).await?
    }

    #[tokio::test]
    async fn lease_expiry_cuts_off_a_quiet_active_connection_and_rejects_rejoin() -> Result<()> {
        timeout(Duration::from_secs(8), async {
            let api = Host::new("prod", "api", 4, "store").await?;
            let port = api.replica.local_addr()?.port();
            let m: Manifest = serde_json::from_value(json!({
                "base":"prod", "hosts":{"api":{}},
                "services":{"store":{"artifact":"db", "hosts":["api"], "callsign":"db", "port":port}}
            }))?;
            let lookup = MemoryLookup::new();
            api.start(&m, &lookup).await?;
            let key = SecretKey::generate();
            let now = control::now()?;
            let delegation = Delegation::sign(
                &wire_key(&api.ctx)?,
                "prod",
                "default",
                key.public(),
                now,
                now + 3,
            )?;
            let profile = Credential { key, delegation };
            let session = join(&profile, &lookup).await?;
            let (mut caller, task) = open(&session, Route { name: "db.wire".into(), port }).await?;
            let mut backend = api.replica.accept().await?.0;
            backend.write_all(b"A").await?;
            assert_eq!(caller.read_u8().await?, b'A');
            session.closed().await;
            assert!(task.await?.is_err());
            assert!(caller.read(&mut [0]).await.is_err());
            assert!(backend.read(&mut [0]).await.is_err());
            assert!(join(&profile, &lookup).await.is_err());
            Ok(())
        }).await?
    }
}
