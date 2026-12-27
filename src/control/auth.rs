#[cfg(target_os = "linux")]
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufReader, ErrorKind},
};
use std::{
    env,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "linux")]
use anyhow::anyhow;
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
use crate::{Context, save, state};

const KEY_PREFIX: &str = "bdkey1.";
const ENCODED_KEY_LEN: usize = 43;
const INVALID_KEY: &str = "invalid BASEDEF_DEPLOY_KEY";
#[cfg(target_os = "linux")]
const KEY_FILE: &str = "deploy-keys.json";

pub(crate) fn generate_key() -> (PublicKey, String) {
    let key = SecretKey::generate();
    let mut encoded = String::with_capacity(KEY_PREFIX.len() + ENCODED_KEY_LEN);
    encoded.push_str(KEY_PREFIX);
    URL_SAFE_NO_PAD.encode_string(key.to_bytes(), &mut encoded);
    (key.public(), encoded)
}

fn decode_key(encoded: &str) -> Result<SecretKey> {
    let data = encoded
        .strip_prefix(KEY_PREFIX)
        .filter(|data| data.len() == ENCODED_KEY_LEN)
        .context(INVALID_KEY)?;
    let mut bytes = [0; 32];
    ensure!(
        URL_SAFE_NO_PAD.decode_slice(data, &mut bytes).ok() == Some(bytes.len()),
        "{INVALID_KEY}"
    );
    Ok(SecretKey::from_bytes(&bytes))
}

pub(super) fn deploy_key() -> Result<SecretKey> {
    let encoded =
        env::var_os("BASEDEF_DEPLOY_KEY").context("set BASEDEF_DEPLOY_KEY to use iroh control")?;
    decode_key(encoded.to_str().context(INVALID_KEY)?)
}

#[cfg(target_os = "linux")]
pub(super) fn agent_key(ctx: &Context) -> Result<SecretKey> {
    state::private_key(&ctx.root, "control.key")
}

#[cfg(target_os = "linux")]
pub fn agent_id(ctx: &Context) -> Result<String> {
    Ok(agent_key(ctx)?.public().to_string())
}

pub(crate) fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

#[cfg(target_os = "linux")]
pub(crate) fn keys(ctx: &Context) -> Result<BTreeMap<String, PublicKey>> {
    match state::open_regular(&ctx.root.join(KEY_FILE), File::options().read(true)) {
        Ok((file, _)) => serde_json::from_reader(BufReader::new(file))
            .map_err(|_| anyhow!("invalid Deploy key state")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error).context("could not read Deploy key state"),
    }
}

// The local RPC holds the agent gate across the read/modify/write. Readers use
// the atomic snapshots, never a cache that can outlive a revocation.
#[cfg(target_os = "linux")]
pub(crate) fn add_key(ctx: &Context, name: &str, key: PublicKey) -> Result<()> {
    let mut current = keys(ctx)?;
    ensure!(
        !current.contains_key(name),
        "Deploy key {name:?} already exists"
    );
    ensure!(
        !current.values().any(|&existing| existing == key),
        "Deploy key already enrolled on this Host"
    );
    ensure!(
        key != agent_key(ctx)?.public() && key != crate::wire::join::wire_public_key(ctx)?,
        "a Host identity cannot be enrolled as a Deploy key"
    );
    current.insert(name.to_owned(), key);
    save(&ctx.root.join(KEY_FILE), &serde_json::to_vec(&current)?)
}

#[cfg(target_os = "linux")]
pub(crate) fn remove_key(ctx: &Context, name: &str) -> Result<()> {
    let mut current = keys(ctx)?;
    ensure!(
        current.remove(name).is_some(),
        "no Deploy key named {name:?}"
    );
    save(&ctx.root.join(KEY_FILE), &serde_json::to_vec(&current)?)
}

// The private key never leaves the client. Sign the session exporter rather
// than the request alone: even the receiving Host cannot replay the proof.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proof {
    key: PublicKey,
    signature: Signature,
}

impl Proof {
    pub(super) fn create(key: &SecretKey, channel: &[u8; 32]) -> Self {
        Self {
            key: key.public(),
            signature: key.sign(channel),
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn authorize(self, ctx: &Context, channel: &[u8; 32]) -> Result<AuthorizedKey> {
        self.key.verify(channel, &self.signature)?;
        let name = keys(ctx)?
            .into_iter()
            .find_map(|(name, key)| (key == self.key).then_some(name))
            .context("Deploy key is not enrolled")?;
        Ok(AuthorizedKey {
            name,
            key: self.key,
        })
    }
}

#[cfg(target_os = "linux")]
pub(super) struct AuthorizedKey {
    pub(super) name: String,
    key: PublicKey,
}

#[cfg(target_os = "linux")]
impl AuthorizedKey {
    pub(super) async fn until_revoked(&self, ctx: &Context) -> Result<()> {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            ensure!(
                keys(ctx)
                    .ok()
                    .and_then(|keys| keys.get(&self.name).copied())
                    == Some(self.key),
                "Deploy key is no longer authorized"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_deploy_key_can_sign_and_bad_input_is_redacted() -> Result<()> {
        let (public, encoded) = generate_key();
        let channel = [1; 32];
        public.verify(&channel, &decode_key(&encoded)?.sign(&channel))?;
        let invalid = format!("{KEY_PREFIX}{}!", "A".repeat(ENCODED_KEY_LEN - 1));
        assert_eq!(decode_key(&invalid).err().unwrap().to_string(), INVALID_KEY);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn existing_host_identity_is_private_and_never_silently_rotated() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ctx = crate::agent::test_context(dir.path())?;
        let first = agent_id(&ctx)?;
        assert_eq!(agent_id(&ctx)?, first);
        let path = ctx.root.join("control.key");
        std::fs::write(&path, b"truncated")?;
        assert!(agent_id(&ctx).is_err());
        assert_eq!(std::fs::read(path)?, b"truncated");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn enrollment_is_create_only_and_never_uses_host_identity_keys() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ctx = crate::agent::test_context(dir.path())?;
        let key = SecretKey::generate().public();
        for forbidden in [
            agent_key(&ctx)?.public(),
            crate::wire::join::wire_public_key(&ctx)?,
        ] {
            assert!(add_key(&ctx, "host-identity", forbidden).is_err());
        }
        add_key(&ctx, "ci", key)?;
        assert!(add_key(&ctx, "ci", SecretKey::generate().public()).is_err());
        assert!(add_key(&ctx, "alias", key).is_err());
        assert_eq!(keys(&ctx)?, BTreeMap::from([("ci".into(), key)]));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn held_authorization_is_revoked_even_if_the_name_is_reused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ctx = crate::agent::test_context(dir.path())?;
        let key = SecretKey::generate();
        add_key(&ctx, "ci", key.public())?;
        let channel = [1; 32];
        let authorization = Proof::create(&key, &channel).authorize(&ctx, &channel)?;
        let watch = authorization.until_revoked(&ctx);
        tokio::pin!(watch);
        assert!(futures_util::poll!(&mut watch).is_pending());

        remove_key(&ctx, "ci")?;
        add_key(&ctx, "ci", SecretKey::generate().public())?;
        let result = tokio::time::timeout(std::time::Duration::from_secs(3), watch).await?;
        assert_eq!(
            result.unwrap_err().to_string(),
            "Deploy key is no longer authorized"
        );
        Ok(())
    }
}
