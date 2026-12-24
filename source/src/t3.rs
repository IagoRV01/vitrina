//! T3 Code (one app over Claude Code, Codex, Antigravity…): the usage limits it already keeps
//! for every account it is signed in to, one file per provider in ~/.t3/caches.
//!
//! Only the limits, the plan and an account fingerprint are used. T3's logins and secrets are
//! never opened, and e-mail addresses are neither kept nor shown.
use crate::ai::{parse_time, read_json, AiApp, AiGroup, AiWin};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Readings older than this belong to a T3 that is no longer used.
const MAX_AGE: i64 = 7 * 86400;

fn home() -> PathBuf {
    std::env::var_os("T3CODE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::util::home().join(".t3"))
}

fn files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(home().join("caches"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
        .collect();
    v.sort();
    v
}

/// Changes whenever T3 writes new readings.
pub fn signature() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in files() {
        if let Ok(m) = std::fs::metadata(&p).and_then(|m| m.modified()) {
            p.hash(&mut h);
            m.hash(&mut h);
        }
    }
    h.finish()
}

/// Every account with limits, each one once: T3 can hold several entries of the same login.
pub fn accounts(now: i64) -> Vec<AiApp> {
    let settings = read_json(&home().join("userdata").join("settings.json")).unwrap_or(Value::Null);
    let mut out: Vec<(String, AiApp)> = Vec::new();
    for f in files() {
        let Some((key, a)) = read(&f, &settings) else { continue };
        if now - a.updated > MAX_AGE {
            continue;
        }
        match out.iter_mut().find(|(k, o)| *k == key && o.id == a.id) {
            Some((_, o)) if a.updated > o.updated => *o = AiApp { name: o.name.clone(), ..a },
            Some(_) => {}
            None => out.push((key, a)),
        }
    }
    out.into_iter().map(|(_, a)| a).collect()
}

fn read(f: &Path, settings: &Value) -> Option<(String, AiApp)> {
    parse(&read_json(f)?, settings)
}

fn parse(v: &Value, settings: &Value) -> Option<(String, AiApp)> {
    if v["enabled"].as_bool() != Some(true) || v["auth"]["status"].as_str() != Some("authenticated") {
        return None;
    }
    let driver = v["driver"].as_str()?;
    let instance = v["instanceId"].as_str().unwrap_or(driver);
    let id = if driver == "claudeAgent" { "claude" } else { driver };
    let ws = v["usageLimits"]["windows"].as_array().filter(|w| !w.is_empty())?;
    let win = |w: &Value| -> Option<AiWin> {
        let used = (w["usedPercent"].as_f64()? as f32 / 100.0).clamp(0.0, 1.0);
        Some(AiWin { used, resets: parse_time(&w["resetsAt"]), approx: false })
    };
    let first = |kind: &str| ws.iter().filter(|w| w["kind"].as_str() == Some(kind)).find_map(win);
    let mut a = AiApp { id: id.into(), five: first("session"), week: first("weekly"), found: true, ..Default::default() };
    if id == "antigravity" {
        // two separate quotas: Gemini models, and Claude + GPT ("3p", third party)
        for (prefix, label) in [("gemini", "Gemini"), ("3p", "Claude y GPT")] {
            let of = |kind: &str| {
                ws.iter()
                    .filter(|w| w["kind"].as_str() == Some(kind) && w["id"].as_str().map(|i| i.starts_with(prefix)).unwrap_or(false))
                    .find_map(win)
            };
            let (five, week) = (of("session"), of("weekly"));
            if five.is_some() || week.is_some() {
                a.groups.push(AiGroup { label: label.into(), five, week });
            }
        }
        // one-line layouts show the tightest one
        let tight = |f: fn(&AiGroup) -> Option<&AiWin>| a.groups.iter().filter_map(f).max_by(|x, y| x.used.total_cmp(&y.used)).cloned();
        let (five, week) = (tight(|g| g.five.as_ref()), tight(|g| g.week.as_ref()));
        a.five = five.or(a.five.take());
        a.week = week.or(a.week.take());
    }
    if a.five.is_none() && a.week.is_none() {
        return None;
    }
    a.updated = parse_time(&v["usageLimits"]["checkedAt"])?;
    let named = settings["providerInstances"][instance]["displayName"].as_str().or_else(|| v["displayName"].as_str());
    a.name = named.filter(|s| !s.contains('@')).unwrap_or(id).to_string();
    a.plan = plan(v["auth"]["label"].as_str().unwrap_or(""));
    let (ws, mail) = (v["auth"]["workspaceId"].as_str().unwrap_or(""), v["auth"]["email"].as_str().unwrap_or(""));
    a.account = crate::ai::fingerprint(if ws.is_empty() { mail } else { ws });
    let key = if ws.is_empty() && mail.is_empty() { instance.to_string() } else { format!("{ws}|{}", mail.to_lowercase()) };
    Some((key, a))
}

/// "Claude Pro Subscription" → "Pro"; labels that are not a plan ("Google account") → "".
fn plan(label: &str) -> String {
    match label.strip_suffix(" Subscription") {
        Some(l) if !l.contains('@') => l.trim_start_matches("Claude ").trim_start_matches("ChatGPT ").to_string(),
        _ => String::new(),
    }
}

/// Joins what Vitrina reads by itself with T3's accounts: one entry per account, with the newest
/// reading of the two.
pub fn combine(direct: &[AiApp], t3: Vec<AiApp>, now: i64) -> Vec<AiApp> {
    if t3.is_empty() {
        return direct.to_vec();
    }
    let mut t3: Vec<AiApp> = t3
        .into_iter()
        .map(|mut a| {
            if now - a.updated > 3600 {
                a.note = "Abre T3 Code para actualizar".into();
            }
            a
        })
        .collect();
    let mut extra = Vec::new();
    for d in direct.iter().filter(|d| d.found && d.updated > 0) {
        let same: Vec<usize> = (0..t3.len()).filter(|i| t3[*i].id == d.id).collect();
        let hit = if d.account.is_empty() {
            // a reading of an unknown account: only safe to match when there is just one
            (same.len() == 1).then(|| same[0])
        } else {
            same.iter().copied().find(|i| t3[*i].account == d.account)
        };
        match hit {
            Some(i) => {
                let t = &mut t3[i];
                // T3 tells Antigravity's two quotas apart: worth a slightly older reading
                let lead = if t.groups.is_empty() { 0 } else { 1800 };
                if d.updated > t.updated + lead {
                    let plan = if d.plan.is_empty() { t.plan.clone() } else { d.plan.clone() };
                    *t = AiApp { name: t.name.clone(), plan, ..d.clone() };
                }
            }
            None if same.is_empty() || !d.account.is_empty() => extra.push(d.clone()),
            None => {}
        }
    }
    t3.extend(extra);
    let rank = |id: &str| crate::ai::APPS.iter().position(|(a, _)| *a == id).unwrap_or(crate::ai::APPS.len());
    t3.sort_by_key(|a| rank(&a.id));
    // several accounts with the same name: number them (renaming them in T3 gives real names)
    let names: Vec<String> = t3.iter().map(|a| a.name.clone()).collect();
    for i in 0..t3.len() {
        if names.iter().filter(|n| **n == names[i]).count() > 1 {
            let n = names[..=i].iter().filter(|n| **n == names[i]).count();
            t3[i].name = format!("{} {n}", names[i]);
        }
    }
    t3
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claude(instance: &str, ws: &str, used: f64, at: &str) -> Value {
        json!({"enabled": true, "driver": "claudeAgent", "instanceId": instance, "displayName": "Claude",
            "auth": {"status": "authenticated", "label": "Claude Pro Subscription", "email": "a@b.c", "workspaceId": ws},
            "usageLimits": {"checkedAt": at, "windows": [
                {"id": "five_hour", "kind": "session", "usedPercent": used, "resetsAt": "2030-01-01T00:00:00Z"},
                {"id": "seven_day", "kind": "weekly", "usedPercent": 35}]}})
    }

    #[test]
    fn claude_account() {
        let (key, a) = parse(&claude("claudeAgent", "W1", 7.0, "2029-12-31T20:00:00Z"), &Value::Null).unwrap();
        assert_eq!(key, "W1|a@b.c");
        assert_eq!((a.id.as_str(), a.plan.as_str(), a.name.as_str()), ("claude", "Pro", "Claude"));
        assert!((a.five.unwrap().used - 0.07).abs() < 1e-5 && (a.week.unwrap().used - 0.35).abs() < 1e-5);
        assert_eq!(a.account, crate::ai::fingerprint("w1"));
    }

    #[test]
    fn antigravity_groups() {
        let v = json!({"enabled": true, "driver": "antigravity", "instanceId": "antigravity_2", "displayName": "Antigravity",
            "auth": {"status": "authenticated", "label": "Google account", "email": "x@y.z"},
            "usageLimits": {"checkedAt": "2029-12-31T20:00:00Z", "windows": [
                {"id": "gemini-5h", "kind": "session", "usedPercent": 0}, {"id": "gemini-weekly", "kind": "weekly", "usedPercent": 20},
                {"id": "3p-5h", "kind": "session", "usedPercent": 10}, {"id": "3p-weekly", "kind": "weekly", "usedPercent": 60}]}});
        let s = json!({"providerInstances": {"antigravity_2": {"displayName": "Trabajo"}}});
        let (_, a) = parse(&v, &s).unwrap();
        assert_eq!((a.name.as_str(), a.plan.as_str(), a.groups.len()), ("Trabajo", "", 2));
        assert!((a.week.unwrap().used - 0.6).abs() < 1e-5 && (a.five.unwrap().used - 0.1).abs() < 1e-5);
    }

    #[test]
    fn signed_out_or_without_limits() {
        let mut v = claude("c", "W", 1.0, "2029-12-31T20:00:00Z");
        v["usageLimits"]["windows"] = json!([]);
        assert!(parse(&v, &Value::Null).is_none());
        let mut v = claude("c", "W", 1.0, "2029-12-31T20:00:00Z");
        v["auth"]["status"] = json!("unknown");
        assert!(parse(&v, &Value::Null).is_none());
    }

    #[test]
    fn joins_by_account() {
        let app = |id: &str, acc: &str, used: f32, t: i64| AiApp {
            id: id.into(),
            name: id.into(),
            account: acc.into(),
            five: Some(AiWin { used, resets: None, approx: false }),
            updated: t,
            found: true,
            ..Default::default()
        };
        // same account: the newest reading wins, and it is listed once
        let v = combine(&[app("claude", "A", 0.5, 200)], vec![app("claude", "A", 0.1, 100)], 200);
        assert_eq!((v.len(), v[0].five.as_ref().unwrap().used), (1, 0.5));
        // another account: both are listed, numbered
        let v = combine(&[app("claude", "B", 0.5, 200)], vec![app("claude", "A", 0.1, 100)], 200);
        assert_eq!(v.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["claude 1", "claude 2"]);
        // unknown account against two of them: it cannot be placed, so it is left out
        let v = combine(&[app("antigravity", "", 0.5, 200)], vec![app("antigravity", "A", 0.1, 100), app("antigravity", "B", 0.2, 100)], 200);
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|a| a.five.as_ref().unwrap().used < 0.5));
        // no T3: nothing changes
        assert_eq!(combine(&[app("codex", "", 0.5, 200)], vec![], 200).len(), 1);
    }
}
