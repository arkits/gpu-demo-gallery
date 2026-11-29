//! Stone Giant (BitSquid and Fatshark, 2010): a port of the DirectX 11
//! tessellation benchmark that reads the original demo's bundles.
pub mod res;
pub mod shader;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
