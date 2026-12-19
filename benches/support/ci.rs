// The PR runner collects independent samples across processes.
pub const SAMPLING: bool = option_env!("ML_STYLE_BENCH_SAMPLE").is_some();

pub fn record(name: &str, ns: f64) {
    let line = serde_json::json!([name, ns]).to_string();
    #[cfg(not(target_arch = "wasm32"))]
    println!("{line}");
    #[cfg(target_arch = "wasm32")]
    {
        #[link(wasm_import_module = "bench")]
        unsafe extern "C" {
            safe fn print_line(ptr: *const u8, len: usize);
        }
        print_line(line.as_ptr(), line.len());
    }
}
