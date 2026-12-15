#[cfg(not(target_arch = "wasm32"))]
pub fn now() -> f64 {
    use std::{sync::OnceLock, time::Instant};
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "bench")]
unsafe extern "C" {
    pub safe fn now() -> f64;
    safe fn print_line(ptr: *const u8, len: usize);
}

pub fn report(line: &str) {
    #[cfg(target_arch = "wasm32")]
    print_line(line.as_ptr(), line.len());
    #[cfg(not(target_arch = "wasm32"))]
    println!("{line}");
}
