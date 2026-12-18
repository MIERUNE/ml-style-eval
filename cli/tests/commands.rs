use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn run(args: &[&str], input: &Value, code: i32) -> Value {
    let mut process = Command::new(env!("CARGO_BIN_EXE_ml-style"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Invalid arguments can make the CLI exit before reading the style from stdin.
    if let Err(err) = process.stdin.take().unwrap().write_all(input.to_string().as_bytes()) {
        assert!(code == 2 && err.kind() == std::io::ErrorKind::BrokenPipe, "{err}");
    }
    let output = process.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{}", String::from_utf8_lossy(&output.stderr));
    if code == 2 {
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn explain_reports_static_plans_without_backend_details() {
    let input = json!({"version":8,"sources":{"s":{"type":"geojson","data":"x"}},"layers":[
        {"id":"a","type":"line","source":"s","filter":["==",["+",1,1],2],
         "paint":{"line-opacity":0.5,"line-width":{"stops":[[0,1],[10,3]]}}},
        {"id":"b","type":"line","source":"s","filter":["has","x"]},
        {"id":"c","type":"line","source":"s","filter":["==",["length",["string",["get","x"]]],3]}
    ]});
    let layers = run(&["explain", "-"], &input, 0);
    assert_eq!(layers[0]["paint"]["line-opacity"]["execution"], "constant");
    assert_eq!(layers[0]["paint"]["line-width"]["execution"], "interpreted");
    for (i, plan) in ["constant", "compiled", "interpreted"].into_iter().enumerate() {
        let filter = &layers[i]["filter"];
        assert_eq!(filter["execution"], plan);
        assert!(filter.get("backend").is_none());
        assert!(filter.get("instructions").is_none());
    }
}

#[test]
fn validation_reports_errors_and_warnings_separately() {
    assert_eq!(run(&["validate", "-"], &json!({}), 1)[0]["code"], "Version");
    let input = json!({"version":8,"sources":{"x":{"type":"geojson","data":"x"}},"layers":[]});
    assert_eq!(run(&["lint", "-"], &input, 0)[0]["code"], "UnusedSource");
    assert_eq!(run(&["validate", "-"], &input, 0), json!([]));
}

#[test]
fn analysis_and_optimization_commands_accept_stdin() {
    let input = json!({"version":8,"sources":{"m":{"type":"vector","url":"m.json"}},"layers":[
        {"id":"road","source":"m","source-layer":"ways","minzoom":10,"type":"line","paint":{"line-width":["get","w"],"line-opacity":["+",0.3,0.2]}}
    ]});
    assert_eq!(run(&["inspect", "-"], &input, 0)["layers"][0]["id"], "road");
    assert_eq!(
        run(&["explain", "-", "--layer", "road"], &input, 0)[0]["paint"]["line-width"]["properties"],
        json!(["w"])
    );
    assert_eq!(run(&["requirements", "-", "--zoom", "9"], &input, 0), json!([]));
    assert_eq!(run(&["requirements", "-", "--zoom", "10"], &input, 0)[0]["properties"], json!(["w"]));
    assert_eq!(run(&["optimize", "-"], &input, 0)["layers"][0]["paint"]["line-opacity"], json!(["literal", 0.5]));
    run(&["explain", "-", "--layer", "missing"], &input, 2);
    run(&["requirements", "-", "--zoom", "NaN"], &input, 2);
}

#[test]
fn optimize_does_not_overwrite_existing_files() {
    let path = std::env::temp_dir().join(format!("ml-style-{}-existing.json", std::process::id()));
    let mut file = std::fs::File::create_new(&path).unwrap();
    file.write_all(b"existing").unwrap();
    drop(file);
    run(&["optimize", "-", "-o", path.to_str().unwrap()], &json!({"layers":[]}), 2);
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn optimize_prunes_only_with_explicit_flag() {
    let input = json!({"layers":[{"type":"line","filter":["==","k","a"],
        "paint":{"line-width":["match",["get","k"],"b",2,4]}}]});
    assert_eq!(run(&["optimize", "-"], &input, 0), input);
    let result = run(&["optimize", "-", "--prune-by-filter"], &input, 0);
    assert_eq!(result["layers"][0]["paint"]["line-width"], json!(["literal", 4]));
}

#[test]
fn migration_writes_only_style_json_to_stdout() {
    let input = json!({"layers":[{"type":"line","filter":["==","class","road"]}]});
    let output = run(&["migrate", "-"], &input, 0);
    assert_eq!(output["layers"][0]["filter"], json!(["==", ["get", "class"], "road"]));
    assert_eq!(run(&["migrate", "-"], &output, 0), output);
}

#[test]
fn requirements_separate_tile_and_display_zoom() {
    let input = json!({"version":8,"sources":{"v":{"type":"vector","url":"v.json","promoteId":"fid"}},"layers":[
        {"id":"road","type":"line","source":"v","source-layer":"roads","minzoom":16,"filter":["<",["zoom"],15]}
    ]});
    assert_eq!(run(&["requirements", "-", "--zoom", "16"], &input, 0), json!([]));
    let out = run(&["requirements", "-", "--filter-zoom", "14", "--zoom", "16"], &input, 0);
    assert_eq!(out[0]["properties"], json!(["fid"]));
    assert_eq!(out[0]["layers"], json!(["road"]));
    assert_eq!(out[0]["zoom_ranges"], json!([[14., 14.0f64.next_up()]]));
    run(&["requirements", "-", "--filter-zoom", "NaN"], &input, 2);
}
