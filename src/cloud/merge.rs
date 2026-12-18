use super::*;
use serde_json::json;
use std::collections::{BTreeSet, HashMap, VecDeque};

// Explicit allowlist. Providers and their API hosts/keys belong to each PC.
pub(super) fn preferences(config: &Config, data: &Organizer) -> Value {
    json!({
        "clock": config.clock,
        "interface": config.interface,
        "appearance": config.appearance,
        "language": config.language,
        "weather": {
            "location": [config.weather.city, config.weather.latitude, config.weather.longitude],
            "refresh_minutes": config.weather.refresh_minutes,
        },
        "focus": data.focus,
    })
}

pub(super) fn apply_preferences(
    config: &mut Config,
    data: &mut Organizer,
    value: &Value,
) -> Result<(), String> {
    config.clock = serde_json::from_value(value["clock"].clone()).map_err(|_| INVALID)?;
    config.interface = serde_json::from_value(value["interface"].clone()).map_err(|_| INVALID)?;
    config.appearance = serde_json::from_value(value["appearance"].clone()).map_err(|_| INVALID)?;
    config.language = serde_json::from_value(value["language"].clone()).map_err(|_| INVALID)?;
    let weather = &mut config.weather;
    (weather.city, weather.latitude, weather.longitude) =
        serde_json::from_value(value["weather"]["location"].clone()).map_err(|_| INVALID)?;
    weather.refresh_minutes =
        serde_json::from_value(value["weather"]["refresh_minutes"].clone()).map_err(|_| INVALID)?;
    data.focus = serde_json::from_value(value["focus"].clone()).map_err(|_| INVALID)?;
    config.validate().map_err(|_| INVALID)?;
    data.focus.validate().map_err(|_| INVALID)?;
    if &preferences(config, data) != value {
        return Err(INVALID.into());
    }
    Ok(())
}

// Only independently edited fields are combined. Arrays (location, module
// order) are indivisible. A concurrent change to the same field favors cloud.
fn merge_fields(local: &Value, base: &Value, remote: &mut Value, conflicts: &mut usize) {
    if local == base || local == remote {
        return;
    }
    if remote == base {
        *remote = local.clone();
        return;
    }
    if let (Some(fields), Some(old), Some(target)) =
        (local.as_object(), base.as_object(), remote.as_object_mut())
    {
        for (key, value) in fields {
            if let (Some(common), Some(slot)) = (old.get(key), target.get_mut(key)) {
                merge_fields(value, common, slot, conflicts);
            }
        }
    } else {
        *conflicts += 1;
    }
}

fn portable(entry: &Entry) -> Entry {
    let mut item = entry.clone();
    item.id = 0;
    item
}
fn fingerprint(entry: &Entry) -> Result<String, String> {
    Ok(hash(serde_json::to_vec(entry).map_err(|_| INVALID)?))
}
fn merge_entries(
    data: &mut Organizer,
    base: &mut Baseline,
    remote: &mut Entries,
    conflicts: &mut usize,
) -> Result<(), String> {
    let known: HashMap<_, _> = base
        .entries
        .iter()
        .map(|(key, e)| (e.id, key.clone()))
        .collect();
    // An interrupted PUT can already contain this device's new keys. Reserve
    // them before matching identical items from another profile.
    let new_keys: HashMap<_, _> = data
        .entries
        .iter()
        .filter(|entry| !known.contains_key(&entry.id))
        .map(|entry| (entry.id, hash(format!("{}:{}", base.device, entry.id))))
        .collect();
    let reserved: BTreeSet<_> = new_keys.values().collect();
    let mut unpaired: HashMap<String, VecDeque<String>> = HashMap::new();
    // A copied profile can contain several identical reminders. Match at most
    // one incoming item per local item, preserving deliberate duplicates.
    for (key, entry) in remote.iter() {
        if !base.entries.contains_key(key) && !reserved.contains(key) {
            unpaired
                .entry(fingerprint(entry)?)
                .or_default()
                .push_back(key.clone());
        }
    }
    let mut local = Entries::new();
    let mut order = Vec::new();
    for entry in &data.entries {
        let item = portable(entry);
        let key = if let Some(key) = known.get(&entry.id) {
            key.clone()
        } else {
            let new_key = new_keys[&entry.id].clone();
            if remote.contains_key(&new_key) {
                new_key
            } else {
                unpaired
                    .get_mut(&fingerprint(&item)?)
                    .and_then(VecDeque::pop_front)
                    .unwrap_or(new_key)
            }
        };
        order.push((key.clone(), entry.id));
        if local.insert(key, item).is_some() {
            return Err(LOCAL_ERROR.into());
        }
    }
    let keys: BTreeSet<_> = local.keys().chain(base.entries.keys()).cloned().collect();
    for key in keys {
        let old = base.entries.get(&key).map(portable);
        let here = local.get(&key);
        let there = remote.get(&key);
        if here == there || here == old.as_ref() {
            continue;
        }
        match here {
            None if there == old.as_ref() => {
                remote.remove(&key);
            }
            None => {
                *conflicts += 1;
            } // Concurrent edit wins over deletion.
            Some(entry) if there.is_none() || there == old.as_ref() => {
                if there.is_none() && old.is_some() {
                    *conflicts += 1;
                }
                remote.insert(key, entry.clone());
            }
            Some(entry) => {
                *conflicts += 1;
                // Retry after an interrupted commit must produce the same copy.
                let conflict_id = hash(format!("{key}:{}", fingerprint(entry)?));
                let mut copy = entry.clone();
                copy.enabled = false;
                remote.entry(conflict_id).or_insert(copy);
            }
        }
    }
    if remote.len() > 5000 {
        return Err(TOO_LARGE.into());
    }
    let mut remaining = remote.clone();
    data.entries.clear();
    base.entries.clear();
    for (key, id) in order {
        if let Some(mut entry) = remaining.remove(&key) {
            entry.id = id;
            data.entries.push(entry.clone());
            base.entries.insert(key, entry);
        }
    }
    for (key, mut entry) in remaining {
        entry.id = data.next_id;
        data.next_id = data.next_id.checked_add(1).ok_or("日程编号已用尽")?;
        data.entries.push(entry.clone());
        base.entries.insert(key, entry);
    }
    Ok(())
}

pub(super) fn plan(
    config: &Config,
    data: &Organizer,
    base: &Baseline,
    doc: &Document,
) -> Result<(Document, Outcome), String> {
    let mut merged = doc.clone();
    let mut result = Outcome {
        before: config.clone(),
        original: data.clone(),
        after: config.clone(),
        data: data.clone(),
        base: base.clone(),
        baseline_changed: false,
        conflicts: 0,
        uploaded: false,
    };
    if config.cloud.preferences {
        let local = preferences(config, data);
        let target = merged.preferences.get_or_insert_with(|| local.clone());
        if let Some(common) = &base.preferences {
            merge_fields(&local, common, target, &mut result.conflicts);
        }
        apply_preferences(&mut result.after, &mut result.data, target)?;
        result.base.preferences = Some(target.clone());
    }
    if config.cloud.entries {
        if merged.entries.is_none() {
            // If the entire cloud file was removed, re-seed it, never propagate
            // a missing file as a request to delete all local data.
            let seed = base
                .entries
                .iter()
                .map(|(key, e)| (key.clone(), portable(e)))
                .collect();
            merged.entries = Some(seed);
        }
        merge_entries(
            &mut result.data,
            &mut result.base,
            merged.entries.as_mut().ok_or(INVALID)?,
            &mut result.conflicts,
        )?;
    }
    result.baseline_changed = &result.base != base;
    result.data.validate()?;
    if serde_json::to_vec_pretty(&result.data)
        .map_err(|_| INVALID)?
        .len()
        > 8 * 1024 * 1024
        || serde_json::to_vec_pretty(&result.after)
            .map_err(|_| INVALID)?
            .len()
            > 1024 * 1024
    {
        return Err(TOO_LARGE.into());
    }
    Ok((merged, result))
}
