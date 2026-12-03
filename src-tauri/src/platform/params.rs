use super::error::{PlatformError, Result};
use crate::storage;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
    sync::LazyLock,
};
use tempfile::NamedTempFile;
use url::Url;

pub const OPERATIONS: [&str; 4] = ["Viewer", "UserByScreenName", "UserMedia", "UserTweets"];
const MAX_PARAMS: u64 = 256 * 1024;

// 脚本扫描会在一次发现流程里重复调用，正则只编译一次。
static FORWARD_QUERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:queryId|\"queryId\")\s*:\s*\"([A-Za-z0-9_-]+)\"\s*,\s*(?:operationName|\"operationName\")\s*:\s*\"(Viewer|UserByScreenName|UserMedia|UserTweets)\""#).expect("static regex")
});
static REVERSE_QUERY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:operationName|\"operationName\")\s*:\s*\"(Viewer|UserByScreenName|UserMedia|UserTweets)\"\s*,\s*(?:queryId|\"queryId\")\s*:\s*\"([A-Za-z0-9_-]+)\""#).expect("static regex")
});
static QUERY_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*,\s*(?:(?:\"operationType\"|operationType)\s*:\s*[\"'][^\"']*[\"']\s*,\s*)?(?:(?:\"metadata\"|metadata)\s*:\s*\{\s*)?"#).expect("static regex")
});
static SWITCHES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*(?:\"(featureSwitches|fieldToggles)\"|(featureSwitches|fieldToggles))\s*:\s*(\[[^\[\]]*\]|\{[^{}]*\})"#).expect("static regex")
});
static BEARER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^A-Za-z0-9])(AAAAA[A-Za-z0-9%]{40,})").expect("static regex")
});
static SCRIPT_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://abs\.twimg\.com/[^\s\"'<>]+\.js"#).expect("static regex")
});

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    pub version: u32,
    pub query_ids: BTreeMap<String, String>,
    pub public_bearer: String,
    pub features: BTreeMap<String, BTreeMap<String, bool>>,
    pub field_toggles: BTreeMap<String, BTreeMap<String, bool>>,
}

pub fn defaults() -> Params {
    serde_json::from_str(include_str!("defaults.json"))
        .expect("checked built-in platform parameters")
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn validate(params: &Params) -> Result<()> {
    if params.version != 1
        || !OPERATIONS
            .iter()
            .all(|op| params.query_ids.get(*op).is_some_and(|id| valid_id(id)))
        || (!params.public_bearer.is_empty()
            && (params.public_bearer.len() > 4096
                || !params
                    .public_bearer
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"%_-".contains(&b))))
    {
        return Err(PlatformError::interface());
    }
    Ok(())
}

// Maps merge recursively, so a single feature/query override keeps all defaults.
fn merge(base: &mut Value, patch: Value) {
    if let (Some(target), Value::Object(source)) = (base.as_object_mut(), &patch) {
        for (key, value) in source {
            if let Some(old) = target.get_mut(key) {
                merge(old, value.clone());
            } else {
                target.insert(key.clone(), value.clone());
            }
        }
    } else {
        *base = patch;
    }
}

pub fn load(root: &Path) -> (Params, Vec<String>) {
    let fallback = defaults();
    let path = root.join("platform.json");
    let attempt = || -> Result<Params> {
        storage::check_path(&path).map_err(|_| PlatformError::local())?;
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .map_err(|_| PlatformError::local())?
            .take(MAX_PARAMS + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| PlatformError::local())?;
        if bytes.len() as u64 > MAX_PARAMS {
            return Err(PlatformError::interface());
        }
        let patch: Value =
            serde_json::from_slice(&bytes).map_err(|_| PlatformError::interface())?;
        if !patch.is_object() {
            return Err(PlatformError::interface());
        }
        patched_params(&fallback, patch)
    };
    match attempt() {
        Ok(params) => (params, vec!["已读取 platform.json 覆盖参数".into()]),
        Err(_) => (
            fallback,
            vec![if path.exists() {
                "platform.json 损坏、无效或无法读取，使用内置参数；原文件未改动".into()
            } else {
                "platform.json 缺失，使用内置参数；未创建文件".into()
            }],
        ),
    }
}

fn patched_params(original: &Params, patch: Value) -> Result<Params> {
    let mut base = serde_json::to_value(original).map_err(|_| PlatformError::interface())?;
    merge(&mut base, patch);
    let params = serde_json::from_value(base).map_err(|_| PlatformError::interface())?;
    validate(&params)?;
    Ok(params)
}

pub fn save_override(root: &Path, patch_json: &str) -> Result<Params> {
    if patch_json.len() as u64 > MAX_PARAMS {
        return Err(PlatformError::interface());
    }
    let patch: Value = serde_json::from_str(patch_json).map_err(|_| PlatformError::interface())?;
    let fields = patch.as_object().ok_or_else(PlatformError::interface)?;
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "query_ids" | "features" | "field_toggles" | "public_bearer"
        )
    }) {
        return Err(PlatformError::interface());
    }
    let updated = patched_params(&load(root).0, patch)?;
    persist(root, &updated)?;
    Ok(updated)
}

pub fn commit_refresh(
    root: &Path,
    original: &Params,
    discovered: Result<Discovery>,
) -> Result<Params> {
    let discovered = discovered?; // Failed or incomplete discovery never touches disk.
    if !OPERATIONS.iter().all(|op| discovered.ids.contains_key(*op)) {
        return Err(PlatformError::interface());
    }
    let mut updated = original.clone();
    discovered.apply(&mut updated);
    if updated.public_bearer.is_empty() {
        return Err(PlatformError::interface());
    }
    validate(&updated)?;
    persist(root, &updated)?;
    Ok(updated)
}

fn persist(root: &Path, params: &Params) -> Result<()> {
    let path = root.join("platform.json");
    storage::check_path(&path).map_err(|_| PlatformError::local())?;
    let bytes = serde_json::to_vec_pretty(params).map_err(|_| PlatformError::local())?;
    if bytes.len() as u64 > MAX_PARAMS {
        return Err(PlatformError::interface());
    }
    let mut file = NamedTempFile::new_in(root).map_err(|_| PlatformError::local())?;
    file.write_all(&bytes).map_err(|_| PlatformError::local())?;
    file.as_file()
        .sync_all()
        .map_err(|_| PlatformError::local())?;
    file.persist(path).map_err(|_| PlatformError::local())?;
    Ok(())
}

type Switches = BTreeMap<String, BTreeMap<String, bool>>;
type SwitchNames = BTreeMap<String, BTreeSet<String>>;

#[derive(Default)]
pub struct Discovery {
    pub ids: BTreeMap<String, String>,
    pub bearer: Option<String>,
    pub features: BTreeMap<String, BTreeMap<String, bool>>,
    pub field_toggles: BTreeMap<String, BTreeMap<String, bool>>,
    feature_names: SwitchNames,
    field_toggle_names: SwitchNames,
}

impl Discovery {
    pub fn scan(&mut self, text: &str) {
        for (pattern, id, op) in [(&*FORWARD_QUERY, 1, 2), (&*REVERSE_QUERY, 2, 1)] {
            for m in pattern.captures_iter(text) {
                let registered = self.ids.entry(m[op].into()).or_insert_with(|| m[id].into());
                if registered.as_str() != &m[id] {
                    continue;
                }
                let tail = &text[m.get(0).unwrap().end()..];
                if let Some(prefix) = QUERY_SUFFIX.find(tail) {
                    self.scan_switches(&m[op], &tail[prefix.end()..]);
                }
            }
        }
        // Same heuristic as the preserved Python code, not proof of online validity.
        if self.bearer.is_none() {
            self.bearer = BEARER.captures(text).map(|m| m[1].to_owned());
        }
    }
    pub fn complete(&self) -> bool {
        OPERATIONS.iter().all(|op| self.ids.contains_key(*op)) && self.bearer.is_some()
    }

    fn scan_switches(&mut self, operation: &str, mut tail: &str) {
        while let Some(m) = SWITCHES.captures(tail) {
            let kind = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
            let (values, names) = if kind == "featureSwitches" {
                (&mut self.features, &mut self.feature_names)
            } else {
                (&mut self.field_toggles, &mut self.field_toggle_names)
            };
            let raw = &m[3];
            if let Some(entries) = raw.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                for (name, value) in entries.split(',').filter_map(|entry| entry.split_once(':')) {
                    let name = name.trim().trim_matches(['"', '\'']);
                    if valid_id(name)
                        && let Ok(value) = value.trim().parse::<bool>()
                    {
                        values
                            .entry(operation.into())
                            .or_default()
                            .entry(name.into())
                            .or_insert(value);
                    }
                }
            } else {
                let entries = &raw[1..raw.len() - 1];
                for entry in entries.split(',') {
                    let entry = entry.trim();
                    let name = entry
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .or_else(|| entry.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')));
                    if let Some(name) = name.filter(|name| valid_id(name)) {
                        names
                            .entry(operation.into())
                            .or_default()
                            .insert(name.into());
                    }
                }
            }
            let Some(rest) = tail[m.get(0).unwrap().end()..]
                .trim_start()
                .strip_prefix(',')
            else {
                break;
            };
            tail = rest;
        }
    }

    pub(crate) fn apply(self, params: &mut Params) {
        params.query_ids.extend(self.ids);
        if let Some(bearer) = self.bearer {
            params.public_bearer = bearer;
        }
        merge_switches(&mut params.features, self.features, self.feature_names);
        merge_switches(
            &mut params.field_toggles,
            self.field_toggles,
            self.field_toggle_names,
        );
    }
}

fn merge_switches(target: &mut Switches, values: Switches, names: SwitchNames) {
    // 脚本有时只列出名称。保留已有值，新键默认关闭。
    for (op, names) in names {
        let switches = target.entry(op).or_default();
        for name in names {
            switches.entry(name).or_insert(false);
        }
    }
    for (op, values) in values {
        target.entry(op).or_default().extend(values);
    }
}

pub fn script_urls(html: &str) -> Vec<Url> {
    let mut urls = Vec::new();
    for m in SCRIPT_URL.find_iter(html) {
        let Ok(url) = Url::parse(m.as_str()) else {
            continue;
        };
        if url.origin().ascii_serialization() == "https://abs.twimg.com"
            && (url.path().starts_with("/responsive-web/") || url.path().starts_with("/x-web/"))
            && !urls.contains(&url)
        {
            urls.push(url);
        }
    }
    urls.sort_by_key(|url| !url.path().contains("/main."));
    urls.truncate(24);
    urls
}
