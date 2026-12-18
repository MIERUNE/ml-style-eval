use ml_style_vm::GeometryType;
use ml_style_vm::{EvalContext, Expression, Feature, Properties, TagTable, Value, compile_filter, plan::FilterPlan};
use serde_json::{Value as Json, json};
use std::sync::Arc;

fn filters<const N: usize>(inputs: [Json; N]) -> [Arc<Expression>; N] {
    inputs.map(|input| Arc::new(compile_filter(&input, None).unwrap()))
}

fn features(values: Vec<Value>, n: usize) -> Vec<Feature> {
    let keys: Vec<_> = vec!["kind".into(), "kind".into(), "unused".into()];
    let mut indices = Vec::new();
    let mut ranges = Vec::new();
    for i in 0..n {
        let start = indices.len() as u32;
        let value = (i % values.len()) as u32;
        // Duplicate key names, unrelated properties, invalid indices and
        // an incomplete pair. The second valid tag for "kind" wins.
        indices.extend([0, 0, 2, 0, 1, value, 1, u32::MAX, u32::MAX, 0, 1]);
        ranges.push((start, indices.len() as u32));
    }
    let table = Arc::new(TagTable::new(keys, values, indices));
    ranges
        .into_iter()
        .enumerate()
        .map(|(i, (start, end))| {
            let mut input = Feature::new(Properties::tags(table.clone(), start..end));
            input.geometry_type = Some(if i % 3 == 0 { GeometryType::Point } else { GeometryType::LineString });
            input.id = Some(Value::Number(i as f64));
            input
        })
        .collect()
}

fn check(plan: &FilterPlan, expressions: &[Arc<Expression>], batch: &[Feature], z: f64) -> usize {
    let mut ctx = EvalContext::default();
    ctx.set_zoom(z);
    let mut out = vec![true; batch.len() * expressions.len()];
    let reused = plan.evaluate_many(&ctx, batch, &mut out);
    assert!(ctx.feature().is_none());
    for (row, feature) in out.chunks_exact(expressions.len()).zip(batch) {
        ctx.set_feature(feature);
        for (actual, expr) in row.iter().zip(expressions) {
            assert_eq!(*actual, matches!(expr.evaluate(&ctx), Value::Bool(true)));
        }
    }
    reused
}

#[test]
fn truthy_filters_share_a_dictionary_with_other_string_tests() {
    let filters = filters([
        json!(["==", ["get", "kind"], "road"]),
        json!(["to-boolean", ["get", "kind"]]),
        json!(["!", ["to-boolean", ["get", "kind"]]]),
    ]);
    let plan = FilterPlan::new(&filters);
    let values = vec![Value::from("road"), Value::from(""), Value::from("other"), Value::Number(0.), Value::Null];
    let batch = features(values, 200);
    assert!(check(&plan, &filters, &batch, 0.) > 0);
}

#[test]
fn rows_are_local_to_the_call_and_dictionary() {
    let filters = filters([
        json!(["==", ["get", "kind"], "a"]),
        json!(["==", ["geometry-type"], "Point"]),
        json!(["step", ["zoom"], ["has", "kind"], 10, ["==", ["get", "kind"], "b"]]),
    ]);
    let plan = FilterPlan::new(&filters);
    let mut batch = features(vec![Value::from("a"), Value::from("b")], 100);
    batch.push(Feature::default());
    batch.extend(features(vec![Value::from("b"), Value::from("a")], 100));
    for zoom in [9., 12., 9.] {
        assert_eq!(check(&plan, &filters, &batch, zoom), 192);
    }
    assert_eq!(check(&plan, &filters, &batch[..3], 9.), 0);
}

#[test]
fn distinct_inputs_and_non_property_dependencies_fall_back() {
    let batch = features((0..120).map(|i| Value::Number(i as f64)).collect(), 240);
    let by_tag = filters([json!(["==", ["get", "kind"], 3])]);
    let plan = FilterPlan::new(&by_tag);
    assert_eq!(check(&plan, &by_tag, &batch, 0.), 0);

    let by_id = filters([json!(["==", ["id"], 37])]);
    let batch = features(vec![Value::Number(0.)], 120);
    assert_eq!(check(&FilterPlan::new(&by_id), &by_id, &batch, 0.), 0);

    let dynamic = filters([json!(["has", ["to-string", ["get", "kind"]]])]);
    assert_eq!(check(&FilterPlan::new(&dynamic), &dynamic, &batch, 0.), 0);
}

#[test]
fn batch_size_does_not_limit_the_number_of_results() {
    let filters = filters([json!(["==", ["get", "kind"], 1100]), json!(["==", ["geometry-type"], "Point"])]);
    let mut batch = features((0..1200).map(|i| Value::Number(i as f64)).collect(), 2400);
    // A repetitive start followed by more unique rows than the index retains.
    let first = batch[64].clone();
    batch[..64].fill(first);
    assert!(check(&FilterPlan::new(&filters), &filters, &batch, 0.) > 0);
}

#[test]
fn missing_and_null_are_distinct_for_has() {
    let filters = filters([json!(["has", "kind"])]);
    let table = Arc::new(TagTable::new(vec!["kind".into()], vec![Value::Null], vec![0, 0]));
    let batch: Vec<_> = (0..80).map(|i| Feature::new(Properties::tags(table.clone(), 0..2 * (i % 2)))).collect();
    let plan = FilterPlan::new(&filters);
    assert_eq!(check(&plan, &filters, &batch, 0.), 78);
    assert_eq!(plan.evaluate_many(&EvalContext::default(), &[], &mut []), 0);
    assert_eq!(FilterPlan::new(&[]).evaluate_many(&EvalContext::default(), &batch, &mut []), 0);
}

#[test]
#[should_panic]
fn output_must_contain_whole_rows() {
    let filters = filters([json!(["has", "kind"])]);
    FilterPlan::new(&filters).evaluate_many(&EvalContext::default(), &[Feature::default()], &mut []);
}

#[test]
fn packed_tag_keys_preserve_missing_and_last_valid_at_the_word_boundary() {
    let filters = filters(std::array::from_fn::<_, 8, _>(|i| json!(["has", format!("k{i}")])));
    let plan = FilterPlan::new(&filters);
    // Eight fields of eight bits, then nine bits (general path), then an empty dictionary.
    for n in [255, 256, 0] {
        let table = Arc::new(TagTable::new(
            (0..8).map(|i| format!("k{i}").into()).collect(),
            vec![Value::Null; n],
            vec![0, 0, 7, 254, 7, 0, 7, u32::MAX, 7, 254, 0, 0, 7, 0, 7, 255],
        ));
        let batch: Vec<_> = (0..80)
            .map(|i| {
                let (start, end) = [(0, 0), (0, 2), (0, 8), (8, 10), (0, 4), (10, 14), (14, 16)][i % 7];
                Feature::new(Properties::tags(table.clone(), start..end))
            })
            .collect();
        assert_eq!(
            check(&plan, &filters, &batch, 0.),
            match n {
                0 => 79,
                256 => 74,
                _ => 75,
            }
        );
    }
}

#[test]
fn small_batches_with_geometry() {
    let filters = filters(std::array::from_fn::<_, 8, _>(|i| {
        json!(["all", ["==", ["geometry-type"], "Point"], ["==", ["get", "kind"], i]])
    }));
    let plan = FilterPlan::new(&filters);
    assert_eq!(plan.scan(&ml_style_vm::Environment::at_zoom(12.)).dispatch_key(), Some("kind"));
    let mut batch = features(vec![Value::Number(1.), Value::Number(2.)], 16);
    for (i, f) in batch.iter_mut().enumerate() {
        f.geometry_type =
            [None, Some(GeometryType::Point), Some(GeometryType::LineString), Some(GeometryType::Polygon)][i % 4];
    }
    assert_eq!(check(&plan, &filters, &batch, 0.), 12);
    // The same dictionary index selects a different group in the next run.
    let mut reversed = features(vec![Value::Number(2.), Value::Number(1.)], 16);
    for (f, original) in reversed.iter_mut().zip(&batch) {
        f.geometry_type = original.geometry_type;
    }
    let joined = [batch.as_slice(), reversed.as_slice()].concat();
    assert_eq!(check(&plan, &filters, &joined, 0.), 24);
    batch[10].geometry_type = Some(GeometryType::Unknown);
    assert_eq!(check(&plan, &filters, &batch, 0.), 6);
    assert_eq!(check(&plan, &filters, &batch[..7], 0.), 0);
}

#[test]
fn image_availability_can_change_between_rows() {
    let [filter] =
        filters([json!(["==", ["to-string", ["coalesce", ["image", "first"], ["image", "fallback"]]], "first"])]);
    let plan = FilterPlan::new(&[filter]);
    let features = features(vec![Value::Number(1.)], 64);
    let available = std::cell::Cell::new(false);
    let lookup = |name: &str| {
        if name == "first" {
            available.set(!available.get());
            available.get()
        } else {
            name == "fallback"
        }
    };
    let ctx = EvalContext::at_zoom(0.).with_image_lookup(&lookup);
    let mut rows = [false; 64];
    plan.evaluate_many(&ctx, &features, &mut rows);
    assert_eq!(rows, std::array::from_fn(|i| i % 2 == 0));
}

#[test]
fn replacing_features_never_reuses_the_previous_state() {
    let first = Feature::default();
    let second = Feature::default();
    let state = ml_style_vm::Object::from_iter([("x".into(), Value::Number(12.))]);
    let filters = filters([json!(["==", ["feature-state", "x"], 12])]);
    let plan = FilterPlan::new(&filters);
    let mut ctx = EvalContext::at_zoom(8.).with_feature(&first).with_feature_state(&state);
    let mut scan = plan.scan(ctx.environment());
    let mut out = [false];
    scan.evaluate_with_state(&first, &state, &mut out);
    assert!(out[0]);
    plan.evaluate_many(&ctx, std::slice::from_ref(&second), &mut out);
    assert!(!out[0]);
    assert!(std::ptr::eq(ctx.feature_state().unwrap(), &state));
    ctx.set_feature(&second);
    assert!(ctx.feature_state().is_none());
    scan.evaluate(&second, &mut out);
    assert!(!out[0]);
    ctx.set_feature_with_state(&first, &state);
    scan.evaluate_with_state(&first, &state, &mut out);
    assert!(out[0]);
    let mut ctx = ctx.with_feature(&second);
    assert!(ctx.feature_state().is_none());
    assert_eq!(ctx.globals().zoom, 8.);
    ctx.set_feature_state(&state);
    ctx.set_feature(None);
    assert!(ctx.feature().is_none() && ctx.feature_state().is_none());
}

#[test]
fn image_lookups_before_a_rejection_are_observable_by_later_filters() {
    let test = json!(["==", ["to-string", ["coalesce", ["image", "first"], ["image", "fallback"]]], "first"]);
    let expressions = filters([json!(["all", test, false]), test]);
    let plan = FilterPlan::new(&expressions);
    let calls = std::cell::Cell::new(0);
    let lookup = |name: &str| {
        if name != "first" {
            return true;
        }
        calls.set(calls.get() + 1);
        calls.get() == 1
    };
    let f = Feature::default();
    let ctx = EvalContext::new(&f).with_image_lookup(&lookup);
    let mut row = [false; 2];
    plan.evaluate(&ctx, &mut row);
    assert_eq!(row, [false, false]);
    assert_eq!(calls.get(), 2);
}

#[test]
fn chunked_scan_rebinds_dictionaries_and_never_copies_across_calls() {
    let filters = filters([
        json!(["==", ["get", "kind"], "a"]),
        json!(["step", ["zoom"], false, 10, ["==", ["get", "kind"], "b"]]),
    ]);
    let plan = FilterPlan::new(&filters);
    let a = features(vec![Value::from("a"), Value::from("b")], 96);
    let b = features(vec![Value::from("b"), Value::from("a")], 96);
    for zoom in [10., 9., 11.] {
        let mut ctx = EvalContext::at_zoom(zoom);
        let mut scan = plan.scan(ctx.environment());
        for chunk in [&a, &b, &a].into_iter().flat_map(|batch| batch.chunks(40)) {
            let mut rows = vec![false; chunk.len() * plan.filter_count()];
            let copied = scan.evaluate_many(chunk, &mut rows);
            assert!(copied <= chunk.len() - 2);
            for (feature, row) in chunk.iter().zip(rows.chunks_exact(plan.filter_count())) {
                ctx.set_feature(feature);
                for (expr, &actual) in filters.iter().zip(row) {
                    assert_eq!(actual, expr.evaluate(&ctx).is_truthy());
                }
            }
        }
    }
}

#[test]
fn packed_dispatch_rebinds_for_reordered_keys_values_and_zoom_changes() {
    let filters = filters(["a", "b", "c", "d"].map(|kind| {
        json!(["all", ["==", ["get", "kind"], kind], ["has", "active"], ["step", ["zoom"], false, 10, true]])
    }));
    let plan = FilterPlan::new(&filters);
    assert_eq!(plan.scan(&ml_style_vm::Environment::at_zoom(12.)).dispatch_key(), Some("kind"));
    let mut scans = [11., 9., 10.].map(|z| (z, plan.scan(&ml_style_vm::Environment::at_zoom(z))));
    for reversed in [false, true, false] {
        let mut keys = vec!["kind".into(), "active".into()];
        let mut values = vec![Value::from("b"), Value::from("a"), Value::from("unmatched")];
        if reversed {
            keys.reverse();
            values.reverse();
        }
        let k = u32::from(reversed);
        let table = Arc::new(TagTable::new(keys, values, vec![k, 0, 1 - k, 1, k, 1, 1 - k, 1, k, 2, 1 - k, 1]));
        let weak = Arc::downgrade(&table);
        let batch: Vec<_> = (0..80)
            .map(|i| {
                let start = (i % 3) * 4;
                Feature::new(Properties::tags(table.clone(), start..start + 4))
            })
            .collect();
        drop(table);
        for &mut (zoom, ref mut scan) in &mut scans {
            for chunk in batch.chunks(40) {
                let mut rows = vec![true; chunk.len() * filters.len()];
                let mut ctx = EvalContext::at_zoom(zoom);
                assert_eq!(scan.evaluate_many(chunk, &mut rows), chunk.len() - 3);
                for (row, feature) in rows.chunks_exact(filters.len()).zip(chunk) {
                    ctx.set_feature(feature);
                    for (hit, filter) in row.iter().zip(&filters) {
                        assert_eq!(*hit, filter.evaluate(&ctx).is_truthy());
                    }
                }
            }
        }
        drop(batch);
        assert!(weak.upgrade().is_none());
    }
}

#[test]
fn script_support_is_checked_on_each_matching_path() {
    let [filter] = filters([json!(["all", ["has", "kind"], ["is-supported-script", ["string", ["get", "kind"]]]])]);
    assert!(filter.filter_inputs().is_none());
    let plan = FilterPlan::new(&[filter]);
    let mut batch = features(vec![Value::from("दिल्ली")], 64);
    batch.push(Feature::default());
    let calls = std::cell::Cell::new(0);
    let check = |text: &str| {
        assert_eq!(text, "दिल्ली");
        calls.set(calls.get() + 1);
        calls.get() % 2 == 1
    };
    let ctx = EvalContext::default().with_supported_script(&check);
    let mut rows = [false; 65];
    plan.evaluate_many(&ctx, &batch, &mut rows);
    assert_eq!(calls.get(), 64);
    assert_eq!(rows, std::array::from_fn(|i| i < 64 && i % 2 == 0));
    plan.evaluate_many(&EvalContext::default(), &batch, &mut rows);
    assert_eq!(rows, std::array::from_fn(|i| i < 64));
}

#[test]
fn interleaved_masks_keep_row_positions_and_image_order() {
    let mut expressions: Vec<_> = (0..70)
        .map(|i| {
            let key = if i % 2 == 0 { "unused" } else { "kind" };
            Arc::new(compile_filter(&json!(["!=", ["get", key], i]), None).unwrap())
        })
        .collect();
    for (i, name) in [(2, "z"), (45, "a")] {
        expressions
            .insert(i, Arc::new(compile_filter(&json!(["==", ["to-string", ["image", name]], name]), None).unwrap()));
    }
    let plan = FilterPlan::new(&expressions);
    let batch = features(vec![Value::Number(1.), Value::Number(33.), Value::Number(69.)], 80);
    check(&plan, &expressions, &batch, 14.);
    let calls = std::cell::RefCell::new(Vec::new());
    let lookup = |name: &str| {
        calls.borrow_mut().push(name.to_owned());
        true
    };
    let ctx = EvalContext::new(&batch[0]).with_image_lookup(&lookup);
    let mut row = vec![false; expressions.len()];
    plan.evaluate(&ctx, &mut row);
    assert_eq!(*calls.borrow(), ["z", "a"]);
    assert!(row[2] && row[45]);
    assert!(!row[1]);
}
