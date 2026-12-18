#!/bin/sh
# Only needed to cross-compile. On Windows: cargo build --release
RUSTC_BOOTSTRAP=1 cargo build -Zbuild-std=std,panic_abort --target x86_64-pc-windows-gnu --release
