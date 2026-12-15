use ml_style_eval::style::{Document, StyleCompiler, optimize};
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};
#[path = "ci.rs"]
mod ci;

fn measure(name: &str, style: &Value) {
    let mut times = Vec::new();
    for _ in 0..11 {
        let input = style.clone();
        let start = Instant::now();
        let document = Document::parse_lenient(input);
        let parsed = start.elapsed();
        black_box(&document);
        let start = Instant::now();
        let compiler = StyleCompiler::new(style);
        let layers = compiler.compile();
        let compiled = start.elapsed();
        black_box(&layers);
        let mut input = style.clone();
        let start = Instant::now();
        black_box(optimize(&mut input));
        let optimized = start.elapsed();
        black_box(&input);
        let input = style.clone();
        let start = Instant::now();
        let checked = Document::parse_with_diagnostics(input);
        times.push((parsed, compiled, optimized, start.elapsed()));
        black_box(&checked);
    }
    times.sort_unstable_by_key(|t| t.0);
    let parsed = times[5].0;
    times.sort_unstable_by_key(|t| t.1);
    let layers = style["layers"].as_array().map_or(0, Vec::len);
    let compiled = times[5].1;
    times.sort_unstable_by_key(|t| t.2);
    let optimized = times[5].2;
    times.sort_unstable_by_key(|t| t.3);
    let checked = times[5].3;
    if ci::SAMPLING {
        ci::record(&format!("{name}/{layers}/parse_with_diagnostics"), checked.as_secs_f64() * 1e9);
        ci::record(&format!("{name}/{layers}/optimize"), optimized.as_secs_f64() * 1e9);
        ci::record(&format!("{name}/{layers}/parse"), parsed.as_secs_f64() * 1e9);
        ci::record(&format!("{name}/{layers}/compile"), compiled.as_secs_f64() * 1e9);
    } else {
        println!(
            "{name} ({layers} layers): Document::parse_lenient {parsed:?}, parse_with_diagnostics {checked:?}, StyleCompiler::new + compile {compiled:?}, optimize {optimized:?}"
        );
    }
}

pub fn run(paths: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    for path in paths {
        measure(&path, &serde_json::from_slice(&std::fs::read(&path)?)?);
    }
    for count in [64, 256, 1024] {
        let layers: Vec<_> = (0..count)
            .map(|i| {
                json!({
                    "id": i.to_string(), "type": "line", "source": "roads", "source-layer": "network",
                    "filter": ["==", ["get", "class"], i]
                })
            })
            .collect();
        let mut style =
            json!({"version": 8, "sources":{"roads":{"type":"vector","url":"local://roads"}}, "layers": layers});
        measure("distinct filters", &style);
        for (i, layer) in style["layers"].as_array_mut().unwrap().iter_mut().enumerate() {
            layer["filter"][2] = json!(i % 16);
        }
        measure("16 shared filters", &style);
    }
    Ok(())
}
