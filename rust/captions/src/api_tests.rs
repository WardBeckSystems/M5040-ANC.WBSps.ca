// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
use super::*;
use serde_json::json;

/// Checks that a schema file is `now`, or writes it under `WBS_SCHEMA_BLESS=1`.
fn check_schema(file: &str, now: String, test: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../schema").join(file);
    if std::env::var("WBS_SCHEMA_BLESS").is_ok_and(|value| value == "1") {
        std::fs::write(&path, &now).unwrap();
        return;
    }
    assert!(std::fs::read_to_string(&path).unwrap_or_default() == now, "{} is not current: WBS_SCHEMA_BLESS=1 cargo test -p wbs-captions {test}, then node tools/gen-types.mjs in the XTM", path.display());
}

#[test]
fn schema_is_current() {
    check_schema("captions.schema.json", serde_json::to_string_pretty(&schemars::schema_for!(types::Captions)).unwrap() + "\n", "schema_is_current");
}

#[test]
fn post_schema_is_current() {
    let generator = schemars::gen::SchemaSettings::draft07().with(|settings| settings.option_add_null_type = false).into_generator();
    check_schema("captions-post.schema.json", serde_json::to_string_pretty(&generator.into_root_schema_for::<body::CaptionsPost>()).unwrap() + "\n", "post_schema_is_current");
}

#[test]
fn typed_body_parses_back_and_a_bad_key_fails_whole() {
    let full = body::CaptionsPost { enable: Some(true), send: Some(false), source: Some("wbs-x".into()), size: Some("small".into()), language: Some("fr".into()), clear: Some(true) };
    for body in [full, body::CaptionsPost::default()] {
        let value = serde_json::to_value(&body).unwrap();
        assert_eq!(body::parse(value.as_object().unwrap()).as_ref(), Ok(&body), "{value}");
    }
    let parse_value = |value: Value| body::parse(value.as_object().unwrap());
    assert!(parse_value(json!({"enable": true, "lang": "xx"})).is_err());
    assert!(parse_value(json!({"size": "huge"})).is_err());
    assert_eq!(parse_value(json!({"send": 1})), Err("send must be true or false".into()));
}

#[test]
fn rows_are_caption_rows_in_time_and_go_after_five_minutes() {
    let mut captioner = CaptionerState::default();
    let rows = captioner.say(100.0, 110.0, "the quick brown fox jumps over the lazy dog and then it goes on for a third row");
    assert!(rows.len() == 3 && rows.iter().all(|row| row.text.chars().count() <= wbs_speech::rows::ROW));
    assert!(rows[0].at == 100.0 && rows.windows(2).all(|pair| pair[0].end == pair[1].at) && (rows[2].end - 110.0).abs() < 1e-6);
    captioner.purge(410.1);
    assert_eq!(captioner.rows.len(), 0);
}

#[test]
fn it_is_off_and_hears_the_main_bus_until_someone_says_otherwise() {
    let captioner = CaptionerState::default();
    assert!(!captioner.enable && !captioner.send && captioner.source == MAIN);
}
