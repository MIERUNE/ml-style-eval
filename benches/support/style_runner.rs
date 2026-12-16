//! Shared native and WASM entry points for benchmarks with optional tile input.
use crate::mvt::Input;

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn run_benchmarks(len: usize, tile_len: usize, source_len: usize, zoom: f64) {
    #[link(wasm_import_module = "bench")]
    unsafe extern "C" {
        safe fn read_style(ptr: *mut u8, len: usize);
    }
    let mut input = vec![0; len + tile_len + source_len];
    read_style(input.as_mut_ptr(), input.len());
    let (style, rest) = input.split_at(len);
    let (bytes, source) = rest.split_at(tile_len);
    let tile = (source_len > 0).then(|| Input::decode(bytes, String::from_utf8(source.to_vec()).unwrap(), zoom));
    crate::measure(style, tile.as_ref());
}

pub fn run() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        let mut args = std::env::args().skip(1).filter(|s| s != "--bench").peekable();
        let tile = if args.next_if(|s| s == "--mvt").is_some() {
            let zoom = args.next().expect("Expected zoom").parse().unwrap();
            let source = args.next().expect("Expected source id");
            let bytes = std::fs::read(args.next().expect("Expected MVT path")).unwrap();
            assert!(args.peek().is_some(), "Expected style JSON path");
            Some(Input::decode(&bytes, source, zoom))
        } else {
            None
        };
        for path in args {
            crate::timing::report(&path);
            crate::measure(&std::fs::read(path).unwrap(), tile.as_ref());
        }
    }
}
