//! `flummux mcp` in a build without the `mcp` feature.

use crate::harness::Harness;

#[tokio::test]
async fn mcp_says_this_build_has_no_mcp_support() {
    let h = Harness::new("no-mcp");
    let out = h.script(&["mcp"]).await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "flummux: this build has no MCP support; rebuild flummux with its default features (or --features mcp) to get it\n"
    );
    assert!(!h.socket_path().exists(), "no server was started");
}
