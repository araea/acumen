use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

pub fn generate_key() -> Result<(String, String), String> {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| "generate ed25519 keypair failed".to_string())?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| "parse ed25519 keypair failed".to_string())?;
    let raw = pkcs8.as_ref();
    let seed = if raw.len() >= 48 {
        &raw[16..48]
    } else {
        &raw[raw.len() - 32..]
    };
    Ok((hex::encode(seed), hex::encode(pair.public_key().as_ref())))
}

pub fn public_from_seed(seed_hex: &str) -> Result<String, String> {
    let seed = hex::decode(seed_hex.trim()).map_err(|e| format!("bad seed hex: {e}"))?;
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).map_err(|e| format!("bad seed: {e}"))?;
    Ok(hex::encode(pair.public_key().as_ref()))
}

pub fn sign_bytes(seed_hex: &str, payload: &[u8]) -> Result<String, String> {
    let seed = hex::decode(seed_hex.trim()).map_err(|e| format!("bad seed hex: {e}"))?;
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).map_err(|e| format!("bad seed: {e}"))?;
    Ok(hex::encode(pair.sign(payload).as_ref()))
}

pub fn verify_bytes(public_hex: &str, payload: &[u8], signature_hex: &str) -> Result<(), String> {
    let public = hex::decode(public_hex.trim()).map_err(|e| format!("bad public hex: {e}"))?;
    let signature =
        hex::decode(signature_hex.trim()).map_err(|e| format!("bad signature hex: {e}"))?;
    UnparsedPublicKey::new(&ED25519, public)
        .verify(payload, &signature)
        .map_err(|_| "signature verification failed".to_string())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    hex::encode(digest.as_ref())
}

pub fn key_id(public_hex: &str) -> String {
    sha256_hex(public_hex.trim().as_bytes())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TrustEnvelope {
    pub trust_version: u32,
    pub bootstrap_public: String,
    pub tuf: serde_json::Value,
    pub publishers: std::collections::BTreeMap<String, acumen_proto::PublisherKey>,
    pub signature: String,
}

impl TrustEnvelope {
    pub fn payload(&self) -> Vec<u8> {
        let value = serde_json::json!({
            "trust_version": self.trust_version,
            "bootstrap_public": self.bootstrap_public,
            "tuf": self.tuf,
            "publishers": self.publishers,
        });
        acumen_proto::canonical_json(&value).into_bytes()
    }

    pub fn sign_with(&mut self, root_seed_hex: &str) -> Result<(), String> {
        self.signature.clear();
        let sig = sign_bytes(root_seed_hex, &self.payload())?;
        self.signature = sig;
        Ok(())
    }

    pub fn verify(&self) -> Result<(), String> {
        if self.signature.is_empty() {
            return Err("trust root is unsigned".into());
        }
        verify_bytes(&self.bootstrap_public, &self.payload(), &self.signature)
    }
}
