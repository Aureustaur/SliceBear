//! Standalone binary entry point for `slicebear-import`.

use anyhow::Result;
use clap::Parser;
use slicebear_import::cli::{run_cli, ImportCli};

fn main() -> Result<()> {
    run_cli(ImportCli::parse())
}
