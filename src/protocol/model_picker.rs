use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Choice {
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug)]
pub struct Provider {
    pub slug: String,
    pub name: String,
    pub authenticated: Option<bool>,
    pub models: Vec<String>,
    pub unavailable: HashSet<String>,
}

#[derive(Debug)]
pub struct Catalogue {
    pub preferred: Choice,
    pub providers: Vec<Provider>,
    pub ungrouped: Vec<String>,
}

impl Catalogue {
    pub fn offers(&self, choice: &Choice) -> bool {
        self.providers.iter().any(|p| {
            p.slug == choice.provider
                && p.authenticated == Some(true)
                && p.models.contains(&choice.model)
                && !p.unavailable.contains(&choice.model)
        })
    }
}

pub fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && s.trim() == s
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn optional_text(v: &Value, keys: &[&str]) -> Option<String> {
    let Some(value) = keys.iter().find_map(|k| v.get(k)) else {
        return Some(String::new());
    };
    let s = value.as_str()?;
    (s.is_empty() || safe_id(s)).then(|| s.to_string())
}

fn add_ids(
    target: &mut Vec<String>,
    seen: &mut HashSet<String>,
    val: Option<&Value>,
) -> Option<()> {
    if let Some(val) = val.filter(|v| !v.is_null()) {
        let list = val.as_array()?;
        if list.len() > 4096 {
            return None;
        }
        for element in list {
            let item = element.as_str().filter(|s| safe_id(s))?;
            if seen.insert(item.to_owned()) {
                target.push(item.to_owned());
            }
        }
    }
    Some(())
}

pub fn catalogue(v: &Value) -> Option<Catalogue> {
    if !v.is_object()
        || v.get("ok").is_some_and(|ok| ok.as_bool() != Some(true))
        || v.get("error").is_some_and(|e| !e.is_null())
        || (v.get("providers").is_none() && v.get("models").is_none())
    {
        return None;
    }
    let preferred = Choice {
        model: optional_text(v, &["model", "current_model", "current"])?,
        provider: optional_text(v, &["provider", "current_provider"])?,
    };
    let mut providers = Vec::new();
    let mut total = 0;
    let mut grouped = HashSet::new();
    if let Some(value) = v.get("providers") {
        let rows = value.as_array()?;
        if rows.len() > 128 {
            return None;
        }
        let mut slugs = HashSet::new();
        for row in rows {
            let slug = row["slug"].as_str().filter(|s| safe_id(s))?.to_owned();
            if !slugs.insert(slug.clone()) {
                return None;
            }
            let name = match optional_text(row, &["name"])? {
                name if !name.is_empty() => name,
                _ => slug.clone(),
            };
            let authenticated = match row.get("authenticated") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_bool()?),
            };
            let mut models = Vec::new();
            let mut seen = HashSet::new();
            add_ids(&mut models, &mut seen, row.get("featured_models"))?;
            add_ids(&mut models, &mut seen, row.get("models"))?;
            total += models.len();
            if total > 12_000 {
                return None;
            }
            grouped.extend(seen);
            let mut ignored = Vec::new();
            let mut unavailable = HashSet::new();
            add_ids(
                &mut ignored,
                &mut unavailable,
                row.get("unavailable_models"),
            )?;
            providers.push(Provider {
                slug,
                name,
                authenticated,
                models,
                unavailable,
            });
        }
    }
    let mut ungrouped = Vec::new();
    if let Some(models) = v.get("models") {
        models.as_array()?;
        add_ids(&mut ungrouped, &mut grouped, Some(models))?;
    }
    Some(Catalogue {
        preferred,
        providers,
        ungrouped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_pairs_and_provider_availability_survive_catalogue_loading() {
        let parsed = catalogue(&json!({"model":"shared","provider":"one","models":["shared","unknown"],"providers":[
          {"slug":"one","name":"First","featured_models":["shared"],"models":["shared","hidden"],"authenticated":true,
             "unavailable_models":["hidden"]},
          {"slug":"two","models":["shared"],"authenticated":false},
          {"slug":"three","models":["local"]}
        ]})).unwrap();
        assert_eq!(
            parsed.preferred,
            Choice {
                provider: "one".into(),
                model: "shared".into()
            }
        );
        assert_eq!(parsed.providers[0].models, ["shared", "hidden"]);
        assert!(parsed.providers[0].unavailable.contains("hidden"));
        assert_eq!(parsed.providers[1].models, ["shared"]);
        assert_eq!(parsed.providers[1].authenticated, Some(false));
        assert_eq!(parsed.providers[2].authenticated, None);
        assert_eq!(parsed.ungrouped, ["unknown"]);
    }

    #[test]
    fn distinguishes_empty_from_failed_and_rejects_ambiguous_routes() {
        for v in [json!({"providers":[]}), json!({"models":[]})] {
            let result = catalogue(&v).unwrap();
            assert!(result.providers.is_empty() && result.ungrouped.is_empty());
        }
        for v in [
            json!(null),
            json!({"model":"current-without-catalogue"}),
            json!({"ok":false,"providers":[]}),
            json!({"providers":[{"slug":"same"},{"slug":"same"}]}),
            json!({"providers":[{"slug":"wrong\u{202e}"}]}),
            json!({"providers":[{"slug":"valid","models":[1]}]}),
            json!({"providers":[{"slug":"valid","authenticated":"false"}]}),
            json!({"models":null}),
        ] {
            assert!(catalogue(&v).is_none());
        }
    }
}
