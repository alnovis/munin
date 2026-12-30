use std::fs;
use std::path::Path;

use serde_json::Value;

// Keep the numeric type of clock-dependent fields in the snapshot.
fn normalize(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(normalize),
        Value::Object(object) => {
            for (name, field) in object {
                match name.as_str() {
                    "created_at" | "at" if field.is_i64() => *field = 0.into(),
                    "score" if field.is_f64() => *field = 1.0.into(),
                    _ => normalize(field),
                }
            }
        }
        _ => {}
    }
}

pub fn check(name: &str, mut value: Value) {
    normalize(&mut value);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/contracts")
        .join(name);
    let actual = serde_json::to_string_pretty(&value).unwrap() + "\n";
    if std::env::var("UPDATE_CONTRACTS").as_deref() == Ok("1") && std::env::var_os("CI").is_none() {
        fs::write(&path, &actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap();
    assert_eq!(
        expected, actual,
        "{name} changed. Review compatibility before running make contracts"
    );
}
