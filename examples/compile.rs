//! Measure layer compilation. Pass optional style JSON paths.
//! cargo run --release --example compile -- style.json
#[path = "../benches/support/compile.rs"]
mod compile;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    compile::run(std::env::args().skip(1))
}
