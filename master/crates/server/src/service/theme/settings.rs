use super::*;

use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};

type Fields = BTreeMap<String, String>;

#[derive(Deserialize)]
pub(super) struct SettingsBody {
    values: Map<String, Value>,
}

pub(super) async fn get_values(
    _admin: AdminUser,
    RoutePath(id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
) -> Result<Response, ApiError> {
    let values = internal(
        snapshot
            .database()
            .read(move |conn| {
                Ok(read(conn, &id)?.map(|(record, manifest)| {
                    theme::settings_with_defaults(
                        &manifest.settings_schema,
                        record.settings.as_ref(),
                    )
                }))
            })
            .await,
    )??;
    Ok(ok_data(json!({"values": values})))
}

pub(super) async fn put_values(
    _admin: AdminUser,
    RoutePath(id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
    ApiJson(body): ApiJson<SettingsBody>,
) -> Result<Response, ApiError> {
    update(snapshot, id, Some(body.values)).await
}

pub(super) async fn reset_values(
    _admin: AdminUser,
    RoutePath(id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
) -> Result<Response, ApiError> {
    update(snapshot, id, None).await
}

pub(super) fn read(
    conn: &Connection,
    id: &str,
) -> StorageResult<Result<(ThemeRecord, ThemeManifest), ApiError>> {
    let Some(record) = theme::read_theme(conn, id)? else {
        return Ok(Err(ApiError::new(ErrorCode::NotFound, "主题不存在")));
    };
    let manifest = parse_manifest(&record, &record.manifest).ok_or("主题清单损坏")?;
    Ok(Ok((record, manifest)))
}

async fn update(
    snapshot: SnapshotStore,
    id: String,
    input: Option<Map<String, Value>>,
) -> Result<Response, ApiError> {
    let (values, active) = internal(
        snapshot
            .database()
            .write(move |tx| {
                let (record, manifest) = match read(tx, &id)? {
                    Ok(theme) => theme,
                    Err(error) => return Ok(Err(error)),
                };
                let values = match &input {
                    Some(values) => match validated_values(&manifest, record.builtin, values) {
                        Ok(values) => values,
                        Err(fields) => {
                            return Ok(Err(ApiError::validation("请检查主题设置", fields)))
                        }
                    },
                    None => theme::settings_with_defaults(&manifest.settings_schema, None),
                };
                theme::write_theme_settings(tx, &id, input.as_ref().map(|_| &values))?;
                Ok(Ok((values, theme::active_theme_id(tx)? == id)))
            })
            .await,
    )??;
    if active {
        internal(snapshot.refresh_once().await)?;
    }
    Ok(ok_data(json!({"values": values})))
}

pub(super) fn validated_values(
    manifest: &ThemeManifest,
    builtin: bool,
    input: &Map<String, Value>,
) -> Result<Map<String, Value>, Fields> {
    let mut errors = Fields::new();
    check_values(&manifest.settings_schema, input, "", &mut errors);
    if !errors.is_empty() {
        return Err(errors);
    }
    let values = theme::settings_with_defaults(&manifest.settings_schema, Some(input));
    if builtin {
        check_builtin(&values, &mut errors);
    }
    if errors.is_empty() {
        Ok(values)
    } else {
        Err(errors)
    }
}

pub(super) fn valid_schema(schema: &[theme::SettingField], nested: bool) -> bool {
    let mut keys = HashSet::new();
    schema.iter().all(|field| {
        let options_valid = field
            .presentation
            .get("options")
            .and_then(Value::as_array)
            .is_some_and(|options| {
                let mut seen = HashSet::new();
                !options.is_empty()
                    && options
                        .iter()
                        .all(|v| v.as_str().is_some_and(|s| seen.insert(s)))
            });
        let structure_valid = match field.kind.as_str() {
            "enum" => options_valid && field.fields.is_empty(),
            "list" => !nested && !field.fields.is_empty() && valid_schema(&field.fields, true),
            _ => field.fields.is_empty() && !field.presentation.contains_key("options"),
        };
        let mut errors = Fields::new();
        check_value(field, &field.default, &field.key, &mut errors);
        structure_valid
            && (!field.presentation.contains_key("options") || field.kind == "enum")
            && !field.key.is_empty()
            && field
                .key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && keys.insert(&field.key)
            && field
                .presentation
                .get("label")
                .is_some_and(Value::is_string)
            && errors.is_empty()
    })
}

fn check_values(
    schema: &[theme::SettingField],
    values: &Map<String, Value>,
    prefix: &str,
    errors: &mut Fields,
) {
    for field in schema {
        if let Some(value) = values.get(&field.key) {
            check_value(field, value, &format!("{prefix}{}", field.key), errors);
        }
    }
}

fn check_value(field: &theme::SettingField, value: &Value, key: &str, errors: &mut Fields) {
    let valid = match field.kind.as_str() {
        "text" => value.is_string(),
        "number" => value.as_f64().is_some_and(f64::is_finite),
        "boolean" => value.is_boolean(),
        "enum" => {
            value.is_string()
                && field
                    .presentation
                    .get("options")
                    .and_then(Value::as_array)
                    .is_some_and(|options| options.contains(value))
        }
        "color" => value.as_str().is_some_and(|color| {
            let bytes = color.as_bytes();
            bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
        }),
        "list" => value.as_array().is_some_and(|items| {
            for (index, item) in items.iter().enumerate() {
                if let Some(object) = item.as_object() {
                    check_values(&field.fields, object, &format!("{key}.{index}."), errors);
                } else {
                    errors.insert(key.into(), "invalid".into());
                }
            }
            true
        }),
        _ => false,
    };
    if !valid {
        errors.insert(key.into(), "invalid".into());
    }
}

fn check_builtin(values: &Map<String, Value>, errors: &mut Fields) {
    let mut invalid = |key: String| {
        errors.insert(key, "invalid".into());
    };
    let blocks = values["cardBlocks"].as_array().unwrap();
    let distinct: HashSet<_> = blocks
        .iter()
        .map(|item| item["block"].as_str().unwrap())
        .collect();
    if blocks.len() != 3 || distinct.len() != 3 {
        invalid("cardBlocks".into());
    }
    if !(0.0..=32.0).contains(&values["cardRadius"].as_f64().unwrap()) {
        invalid("cardRadius".into());
    }

    let tiers = values["latencyTiers"].as_array().unwrap();
    let mut ids = HashSet::new();
    let mut fallback = 0;
    for (i, tier) in tiers.iter().enumerate() {
        let id = tier["id"].as_str().unwrap();
        let preset = tier["preset"].as_str().unwrap();
        let name = tier["name"].as_str().unwrap();
        let keywords = tier["keywords"].as_str().unwrap();
        let regions = tier["regions"].as_str().unwrap();
        let has_keywords = keywords
            .split([',', '，'])
            .any(|part| !part.trim().is_empty());
        if id.trim().is_empty() || !ids.insert(id) {
            invalid(format!("latencyTiers.{i}.id"));
        }
        if preset == "other" {
            fallback += 1;
            if i + 1 != tiers.len() || fallback > 1 {
                invalid(format!("latencyTiers.{i}.preset"));
            }
            if !keywords.trim().is_empty() {
                invalid(format!("latencyTiers.{i}.keywords"));
            }
            if !regions.trim().is_empty() {
                invalid(format!("latencyTiers.{i}.regions"));
            }
        } else if !has_keywords && regions.trim().is_empty() {
            invalid(format!("latencyTiers.{i}.keywords"));
        }
        if (preset == "custom" && name.trim().is_empty())
            || (preset != "custom" && !name.is_empty())
        {
            invalid(format!("latencyTiers.{i}.name"));
        }
        if !regions.trim().is_empty()
            && regions.split([',', '，']).any(|part| {
                let code = part.trim().as_bytes();
                code.len() != 2 || !code.iter().all(u8::is_ascii_lowercase)
            })
        {
            invalid(format!("latencyTiers.{i}.regions"));
        }
    }
    if fallback == 0 {
        invalid("latencyTiers".into());
    }

    let mut previous = HashMap::new();
    for (i, bound) in values["latencyBounds"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let tier = bound["tier"].as_str().unwrap();
        let value = bound["value"].as_f64().unwrap();
        if !ids.contains(tier) {
            invalid(format!("latencyBounds.{i}.tier"));
        }
        if value < 0.0
            || previous
                .insert(tier, value)
                .is_some_and(|last| value <= last)
        {
            invalid(format!("latencyBounds.{i}.value"));
        }
    }
    let mut previous = None;
    for (i, bound) in values["lossBounds"].as_array().unwrap().iter().enumerate() {
        let value = bound["value"].as_f64().unwrap();
        if !(0.0..=100.0).contains(&value) || previous.is_some_and(|last| value <= last) {
            invalid(format!("lossBounds.{i}.value"));
        }
        previous = Some(value);
    }
}
