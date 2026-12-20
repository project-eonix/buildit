//! Artifact storage (S3/MinIO + local fs fallback) and OCI Registry v2 cache client.

pub mod artifact;
pub mod oci;
pub mod s3;

pub use artifact::{ArtifactStore, LocalArtifactStore, S3Config, StoredObjectMeta};
pub use oci::{
    OciRegistryClient, ParsedImageRef, StorageError, oci_platform_for_arch, parse_image_ref,
};
pub use s3::S3ArtifactStore;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_image_ref_handles_ports_and_digests() {
        let r1 = parse_image_ref("localhost:5000/buildit-env/alpine-3.24/x86_64:abc123").unwrap();
        assert_eq!(r1.registry, "localhost:5000");
        assert_eq!(r1.repository, "buildit-env/alpine-3.24/x86_64");
        assert_eq!(r1.reference, "abc123");

        let r2 = parse_image_ref("quay.io/fedora/fedora@sha256:deadbeef").unwrap();
        assert_eq!(r2.registry, "quay.io");
        assert_eq!(r2.repository, "fedora/fedora");
        assert_eq!(r2.reference, "sha256:deadbeef");
    }

    #[tokio::test]
    async fn local_store_blocks_path_traversal() {
        let dir = std::env::temp_dir().join(format!("buildit-store-test-{}", std::process::id()));
        let store = LocalArtifactStore::new(&dir);
        assert!(store.put_bytes("../escape.txt", b"no").await.is_err());
        let meta = store.put_bytes("repo/alpine/x86_64/a.apk", b"hello").await.unwrap();
        assert_eq!(meta.size_bytes, 5);
        assert!(store.exists("repo/alpine/x86_64/a.apk").await.unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
