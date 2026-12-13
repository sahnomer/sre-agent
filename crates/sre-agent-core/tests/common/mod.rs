#![allow(dead_code)]

use std::path::PathBuf;

/// The scenario catalog vendored into this repo.
pub fn scenarios_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scenarios")
}

pub fn aws_5xx_fixture(variant: &str) -> PathBuf {
    scenarios_root()
        .join("aws/elevated-5xx-after-deploy/fixtures")
        .join(variant)
}
