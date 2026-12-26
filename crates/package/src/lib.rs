//! 插件包与信任边界：Ed25519 签名、包格式校验、信任根与平台约束。

pub mod crypto;
pub mod pkg;
pub mod trust;

pub use crypto::TrustEnvelope;
pub use pkg::*;
pub use trust::{EMBEDDED_TRUST, embedded_trust, parse_bundle, verify_signed_metadata};
