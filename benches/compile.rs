#[path = "support/compile.rs"]
mod compile;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Cargo also runs harness-free binaries during test --all-targets.
    if !std::env::args().any(|arg| arg == "--bench") {
        return Ok(());
    }
    compile::run(std::env::args().skip(1).filter(|arg| arg != "--bench"))
}
