// The PR runner collects independent samples across processes.
pub const SAMPLING: bool = option_env!("ML_STYLE_BENCH_SAMPLE").is_some();

pub fn record(name: &str, ns: f64) {
    println!("{}", serde_json::json!([name, ns]));
}
