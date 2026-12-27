//! Build, size-gate, and bundle helper for Insigh.

use std::path::Path;
use std::process::ExitCode;

const SIZE_BUDGET_BYTES: u64 = 3_145_728; // 3.0 MiB

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("size") => {
            let candidates = [
                "target/release/libinsigh.so",
                "target/release/insigh.dll",
                "target/x86_64-pc-windows-gnu/release/insigh.dll",
                "target/x86_64-pc-windows-msvc/release/insigh.dll",
            ];
            let mut found = false;
            let mut ok = true;
            for path in candidates {
                if let Ok(meta) = std::fs::metadata(path) {
                    found = true;
                    let bytes = meta.len();
                    let status = if bytes <= SIZE_BUDGET_BYTES { "OK" } else { ok = false; "OVER BUDGET" };
                    println!("{path}: {bytes} bytes ({:.1} KB) [{status}]", bytes as f64 / 1024.0);
                }
            }
            if !found {
                println!("No release plugin artifact found. Build with --release first.");
                return ExitCode::FAILURE;
            }
            if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("bundle") => {
            let out_dir = Path::new("target/bundles");
            let _ = std::fs::create_dir_all(out_dir);
            println!("Bundle helper ready at {}", out_dir.display());
            ExitCode::SUCCESS
        }
        _ => {
            println!("Usage: cargo xtask <size|bundle>");
            ExitCode::SUCCESS
        }
    }
}
