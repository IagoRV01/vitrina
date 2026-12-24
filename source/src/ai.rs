//! Rate limits of the user's AI subscriptions, read-only:
//!
//! * Claude: the Claude Code login (~/.claude/.credentials.json) → api.anthropic.com/api/oauth/usage,
//!   or, on Windows, the samples the Claude desktop app keeps in plan-usage-history.json.
//! * Codex: the Codex login (~/.codex/auth.json) → chatgpt.com/backend-api/wham/usage, or the
//!   `rate_limits` Codex writes into its session logs.
//! * Antigravity: the local language server announced in ~/.gemini/antigravity/daemon/hub_*.json
//!   (RetrieveUserQuotaSummary, then GetUserStatus).
//! * T3 Code: every account it is signed in to (see `t3.rs`), joined with the three above.
//!
//! Tokens are only read and sent to the service that issued them; nothing is ever written back
//! to another app's files. The last good reading of each app is cached in the cache folder.
use crate::data::Msg;
use crate::plat::Tx;
use crate::util::log;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AiWin {
    /// fraction of the window used, 0..1
    pub used: f32,
    /// unix seconds of the next reset
    pub resets: Option<i64>,
    /// the reset time was estimated (no exact value from the source)
    #[serde(default)]
    pub approx: bool,
}

impl AiWin {
    /// Remaining fraction at `now`: a window whose reset has passed is full again.
    pub fn left(&self, now: i64) -> f32 {
        match self.resets {
            Some(t) if t <= now => 1.0,
            _ => (1.0 - self.used).clamp(0.0, 1.0),
        }
    }
    pub fn reset_in(&self, now: i64) -> Option<i64> {
        self.resets.filter(|t| *t > now).map(|t| t - now)
    }
}

/// A separate quota inside one subscription (Antigravity: Gemini / Claude and GPT).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AiGroup {
    pub label: String,
    pub five: Option<AiWin>,
    pub week: Option<AiWin>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AiApp {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub plan: String,
    pub five: Option<AiWin>,
    pub week: Option<AiWin>,
    /// unix seconds the numbers were measured
    pub updated: i64,
    /// the app (or its login) exists on this computer
    pub found: bool,
    /// short status line when something is off ("Abre Claude Code…")
    #[serde(default)]
    pub note: String,
    /// fingerprint of the account, to recognise it in another source (empty = unknown)
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub groups: Vec<AiGroup>,
}

pub const APPS: [(&str, &str); 3] = [("claude", "Claude"), ("codex", "Codex"), ("antigravity", "Antigravity")];

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout))
        .user_agent(concat!("vitrina/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn cache_path() -> PathBuf {
    crate::util::cache_dir().join("ia.json")
}

fn load_cache() -> Vec<AiApp> {
    std::fs::read_to_string(cache_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_cache(v: &[AiApp]) {
    let _ = std::fs::create_dir_all(crate::util::cache_dir());
    if let Ok(s) = serde_json::to_string_pretty(v) {
        let _ = std::fs::write(cache_path(), s);
    }
}

/// Short, one-way id of an account.
pub fn fingerprint(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    // FNV-1a: stable between runs, unlike the standard hasher's contract
    let h = s.to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    format!("{h:016x}")
}

pub fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// ISO-8601 or unix seconds/milliseconds → unix seconds.
pub fn parse_time(v: &Value) -> Option<i64> {
    if let Some(s) = v.as_str() {
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
            return Some(t.timestamp());
        }
        return s.parse::<f64>().ok().map(|n| if n > 1e12 { (n / 1000.0) as i64 } else { n as i64 });
    }
    v.as_f64().map(|n| if n > 1e12 { (n / 1000.0) as i64 } else { n as i64 })
}

/// Percent (0–100) or fraction → fraction.
fn pct(v: &Value) -> Option<f32> {
    v.as_f64().map(|x| (x as f32 / 100.0).clamp(0.0, 1.0))
}

pub fn ai_loop(tx: Tx, rx: mpsc::Receiver<()>) {
    {
        let t = tx.clone();
        std::thread::Builder::new().name("iconos".into()).spawn(move || load_icons(t)).ok();
    }
    let mut apps: Vec<AiApp> = load_cache();
    for (id, name) in APPS {
        if !apps.iter().any(|a| a.id == id) {
            apps.push(AiApp { id: id.into(), name: name.into(), ..Default::default() });
        }
    }
    apps.retain(|a| APPS.iter().any(|(id, _)| *id == a.id));
    apps.sort_by_key(|a| APPS.iter().position(|(id, _)| *id == a.id));
    let mut t3_sig = crate::t3::signature();
    let mut t3 = crate::t3::accounts(now());
    let _ = tx.send(Msg::Ai(crate::t3::combine(&apps, t3.clone(), now())));
    // every app is re-read every 5 minutes, right away at start-up, on a manual refresh, and
    // (at most once a minute) when its files change: the app was opened, used or signed in
    const EVERY: Duration = Duration::from_secs(300);
    const MIN_GAP: Duration = Duration::from_secs(60);
    let mut last: [Option<Instant>; 3] = [None; 3];
    let mut sigs: [u64; 3] = [0; 3];
    let mut force = true;
    loop {
        let mut changed = force;
        for (i, a) in apps.iter_mut().enumerate() {
            let sig = signature(&a.id);
            let age = last[i].map(|t| t.elapsed());
            let due = force
                || age.map(|e| e >= EVERY).unwrap_or(true)
                || (sig != sigs[i] && age.map(|e| e >= MIN_GAP).unwrap_or(true));
            if !due {
                continue;
            }
            sigs[i] = sig;
            last[i] = Some(Instant::now());
            let mut stamp = None;
            let fresh = match a.id.as_str() {
                "claude" => claude(true, &mut stamp),
                "codex" => codex(true, &mut stamp),
                _ => antigravity(),
            };
            merge(a, fresh);
            changed = true;
        }
        if changed {
            save_cache(&apps);
        }
        // T3 writes its own readings while it is open: pick them up as soon as they land
        let sig = crate::t3::signature();
        if force || sig != t3_sig {
            t3_sig = sig;
            t3 = crate::t3::accounts(now());
            changed = true;
        }
        if changed {
            if tx.send(Msg::Ai(crate::t3::combine(&apps, t3.clone(), now()))).is_err() {
                return;
            }
        }
        force = false;
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(()) => {
                force = true;
                while rx.try_recv().is_ok() {}
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
    }
}

/// Cheap fingerprint of the files an app touches when it is opened, used or signed in to.
fn signature(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    fn add_to(h: &mut std::collections::hash_map::DefaultHasher, p: &Path) {
        use std::hash::Hash;
        if let Ok(m) = std::fs::metadata(p).and_then(|m| m.modified()) {
            p.hash(h);
            m.hash(h);
        }
    }
    let mut alive = Vec::new();
    let mut add = |p: &Path| add_to(&mut h, p);
    match id {
        "claude" => {
            add(&claude_home().join(".credentials.json"));
            for f in claude_history_files() {
                add(&f);
            }
        }
        "codex" => {
            let home = codex_home();
            add(&home.join("auth.json"));
            // newest day folder of the session logs
            let mut d = home.join("sessions");
            for _ in 0..3 {
                let mut subs: Vec<PathBuf> = std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                subs.sort();
                match subs.pop() {
                    Some(s) => d = s,
                    None => break,
                }
            }
            add(&d);
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                add(&e.path());
            }
        }
        _ => {
            let daemon = crate::util::home().join(".gemini").join("antigravity").join("daemon");
            for e in std::fs::read_dir(daemon).into_iter().flatten().flatten() {
                add(&e.path());
                if let Some(pid) = read_json(&e.path()).and_then(|v| v["pid"].as_u64()) {
                    alive.push(pid_alive(pid as u32));
                }
            }
        }
    }
    alive.hash(&mut h);
    h.finish()
}

/// What one probe found.
enum Probe {
    /// app not installed / never signed in here
    Missing,
    /// installed, but no new numbers this time (keep the cached ones), with a reason
    Stale(String),
    Fresh(AiApp),
}

fn merge(a: &mut AiApp, p: Probe) {
    match p {
        Probe::Missing => {
            if a.updated == 0 {
                a.found = false;
            }
            a.note = if a.updated == 0 { String::new() } else { "Sin datos nuevos".into() };
        }
        Probe::Stale(why) => {
            a.found = true;
            a.note = why;
        }
        Probe::Fresh(n) => {
            // never go back in time (e.g. an older local log after a fresh API answer)
            if n.updated + 30 >= a.updated || a.updated == 0 {
                let (id, name) = (a.id.clone(), a.name.clone());
                *a = n;
                a.id = id;
                a.name = name;
                a.found = true;
            } else {
                a.found = true;
                a.note.clear();
            }
        }
    }
}

// ---------------------------------------------------------------- Claude
fn claude_home() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| crate::util::home().join(".claude"))
}

fn claude(remote_due: bool, last: &mut Option<Instant>) -> Probe {
    let creds = read_json(&claude_home().join(".credentials.json"));
    let desktop = claude_desktop();
    let mut why = String::new();
    if let Some(c) = creds.as_ref().map(|c| &c["claudeAiOauth"]).filter(|c| c.is_object()) {
        let token = c["accessToken"].as_str().unwrap_or("");
        let exp = c["expiresAt"].as_i64().unwrap_or(0) / 1000;
        let plan = c["subscriptionType"].as_str().unwrap_or("").to_string();
        if token.is_empty() || exp < now() + 30 {
            why = "Abre Claude Code para renovar la sesión".into();
        } else if remote_due {
            *last = Some(Instant::now());
            match claude_api(token) {
                Ok(mut a) => {
                    a.plan = plan_name(&plan);
                    a.account = claude_account();
                    return Probe::Fresh(a);
                }
                Err(e) => {
                    log(&format!("Claude: {e}"));
                    why = if e.contains("401") { "Abre Claude Code para renovar la sesión".into() } else { "Sin conexión con Claude".into() };
                }
            }
        } else {
            return Probe::Stale(String::new());
        }
    }
    match desktop {
        Some(a) => Probe::Fresh(a),
        None if creds.is_some() => Probe::Stale(why),
        None => Probe::Missing,
    }
}

/// Fingerprint of the organisation Claude Code is signed in to.
fn claude_account() -> String {
    let p = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) => PathBuf::from(d).join(".claude.json"),
        None => crate::util::home().join(".claude.json"),
    };
    read_json(&p).and_then(|v| v["oauthAccount"]["organizationUuid"].as_str().map(fingerprint)).unwrap_or_default()
}

fn plan_name(s: &str) -> String {
    match s.to_lowercase().as_str() {
        "" => String::new(),
        "pro" => "Pro".into(),
        "max" => "Max".into(),
        "team" => "Team".into(),
        "enterprise" => "Enterprise".into(),
        "plus" => "Plus".into(),
        "free" => "Free".into(),
        o => crate::util::cap(o),
    }
}

fn claude_api(token: &str) -> Result<AiApp, String> {
    let r = agent(15)
        .get("https://api.anthropic.com/api/oauth/usage")
        .set("Authorization", &format!("Bearer {token}"))
        .set("anthropic-beta", "oauth-2025-04-20")
        .set("Accept", "application/json")
        .call();
    let v: Value = match r {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(c, _)) => return Err(format!("HTTP {c}")),
        Err(e) => return Err(e.to_string()),
    };
    let win = |k: &str| -> Option<AiWin> {
        let w = &v[k];
        let used = pct(&w["utilization"])?;
        Some(AiWin { used, resets: parse_time(&w["resets_at"]), approx: false })
    };
    Ok(AiApp {
        five: win("five_hour"),
        week: win("seven_day").or_else(|| win("seven_day_oauth_apps")),
        updated: now(),
        ..Default::default()
    })
}

/// Windows: the Claude desktop app samples the plan usage (`fh` = 5 h, `sd` = 7 days, in %)
/// into %LOCALAPPDATA%\Claude-Data\<install>\plan-usage-history.json.
/// Every plan-usage-history.json the Claude desktop app may keep: %LOCALAPPDATA%\Claude-Data\<id>
/// on Windows; on Linux the Electron config folder (native, Flatpak or Snap builds).
fn claude_history_files() -> Vec<PathBuf> {
    let home = crate::util::home();
    let mut bases: Vec<PathBuf> = Vec::new();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        bases.push(PathBuf::from(&l).join("Claude-Data"));
        bases.push(PathBuf::from(&l).join("Claude"));
    }
    if let Some(a) = std::env::var_os("APPDATA") {
        bases.push(PathBuf::from(a).join("Claude"));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    for root in [config, data] {
        for n in ["Claude", "Claude-Data", "claude", "claude-desktop", "Claude Desktop"] {
            bases.push(root.join(n));
        }
    }
    // sandboxed builds keep their own config folders
    for (dir, subs) in [(home.join(".var/app"), ["config", "data"]), (home.join("snap"), ["current/.config", "current/.local/share"])] {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if !e.file_name().to_string_lossy().to_lowercase().contains("claude") {
                continue;
            }
            for sub in subs {
                for n in ["Claude", "Claude-Data", "claude", "claude-desktop"] {
                    bases.push(e.path().join(sub).join(n));
                }
            }
        }
    }
    bases.push(home.join("Library/Application Support/Claude"));
    let mut out = Vec::new();
    for b in bases {
        let direct = b.join("plan-usage-history.json");
        if direct.is_file() {
            out.push(direct);
        }
        for e in std::fs::read_dir(&b).into_iter().flatten().flatten() {
            let f = e.path().join("plan-usage-history.json");
            if f.is_file() {
                out.push(f);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn claude_desktop() -> Option<AiApp> {
    let mut best: Option<(i64, Vec<(i64, f32, f32)>)> = None;
    for f in claude_history_files() {
        let Some(v) = read_json(&f) else { continue };
        let samples: Vec<(i64, f32, f32)> = v["samples"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| {
                        Some((s["t"].as_i64()? / 1000, s["u"]["fh"].as_f64()? as f32 / 100.0, s["u"]["sd"].as_f64()? as f32 / 100.0))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let Some(last) = samples.last().map(|s| s.0) else { continue };
        if best.as_ref().map(|b| last > b.0).unwrap_or(true) {
            best = Some((last, samples));
        }
    }
    let (t, samples) = best?;
    let &(_, fh, sd) = samples.last()?;
    Some(AiApp {
        five: Some(estimate(&samples, |s| s.1, fh, 5 * 3600)),
        week: Some(estimate(&samples, |s| s.2, sd, 7 * 86400)),
        updated: t,
        ..Default::default()
    })
}

/// The desktop samples carry no reset time. The current window began at or before the first
/// sample of the current run of non-decreasing, non-zero values, so it resets at most `len`
/// after that sample (an upper bound, marked approximate). With no usage there is no reset.
fn estimate(samples: &[(i64, f32, f32)], f: impl Fn(&(i64, f32, f32)) -> f32, used: f32, len: i64) -> AiWin {
    let last_t = samples.last().map(|s| s.0).unwrap_or(0);
    if used <= 0.0 {
        return AiWin { used: 0.0, resets: None, approx: true };
    }
    let mut start = last_t;
    let mut prev = used;
    for s in samples.iter().rev() {
        let v = f(s);
        if v <= 0.0 || v > prev + 1e-4 || last_t - s.0 > len {
            break;
        }
        start = s.0;
        prev = v;
    }
    AiWin { used, resets: Some(start + len), approx: true }
}

// ---------------------------------------------------------------- Codex
fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| crate::util::home().join(".codex"))
}

fn codex(remote_due: bool, last: &mut Option<Instant>) -> Probe {
    let home = codex_home();
    let auth = read_json(&home.join("auth.json"));
    // only when the service does not answer
    let local = || codex_sessions(&home);
    let mut why = String::new();
    if let Some(a) = &auth {
        let token = a["tokens"]["access_token"].as_str().unwrap_or("");
        let account = a["tokens"]["account_id"].as_str().unwrap_or("");
        if !token.is_empty() && remote_due {
            *last = Some(Instant::now());
            match codex_api(token, account) {
                Ok(mut a) => {
                    a.account = fingerprint(account);
                    return Probe::Fresh(a);
                }
                Err(e) => {
                    log(&format!("Codex: {e}"));
                    why = if e.contains("401") { "Abre Codex para renovar la sesión".into() } else { "Sin conexión con ChatGPT".into() };
                }
            }
        } else if !token.is_empty() {
            return match local() {
                Some(l) => Probe::Fresh(l),
                None => Probe::Stale(String::new()),
            };
        }
    }
    match local() {
        Some(l) => Probe::Fresh(l),
        None if auth.is_some() || home.is_dir() => Probe::Stale(why),
        None => Probe::Missing,
    }
}

fn codex_api(token: &str, account: &str) -> Result<AiApp, String> {
    let mut req = agent(15)
        .get("https://chatgpt.com/backend-api/wham/usage")
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", "application/json");
    if !account.is_empty() {
        req = req.set("chatgpt-account-id", account);
    }
    let v: Value = match req.call() {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(c, _)) => return Err(format!("HTTP {c}")),
        Err(e) => return Err(e.to_string()),
    };
    let rl = &v["rate_limit"];
    let t = now();
    let win = |w: &Value| -> Option<AiWin> {
        let used = pct(&w["used_percent"])?;
        let resets = parse_time(&w["reset_at"]).or_else(|| w["reset_after_seconds"].as_i64().map(|s| t + s));
        Some(AiWin { used, resets, approx: false })
    };
    let (five, week) = split_windows(
        [(&rl["primary_window"], "limit_window_seconds"), (&rl["secondary_window"], "limit_window_seconds")],
        win,
        60,
    );
    if five.is_none() && week.is_none() {
        return Err("respuesta sin límites".into());
    }
    Ok(AiApp { plan: plan_name(v["plan_type"].as_str().unwrap_or("")), five, week, updated: t, ..Default::default() })
}

/// Sorts two windows into (≈5 hours, ≈weekly) by their length field, falling back to their order.
fn split_windows(
    ws: [(&Value, &str); 2],
    win: impl Fn(&Value) -> Option<AiWin>,
    secs_per_unit: i64,
) -> (Option<AiWin>, Option<AiWin>) {
    let mut five = None;
    let mut week = None;
    for (i, (w, len_key)) in ws.iter().enumerate() {
        let Some(x) = win(w) else { continue };
        let len = w[*len_key].as_i64().map(|l| l * secs_per_unit / 60);
        match len {
            Some(l) if l >= 24 * 3600 => week = Some(x),
            Some(_) => five = Some(x),
            None if i == 0 => five = Some(x),
            None => week = Some(x),
        }
    }
    (five, week)
}

/// Last line of a file that contains `what`, reading backwards in blocks: session logs reach
/// hundreds of MB, and the newest event is near the end. Gives up after 32 MB.
fn last_line_with(f: &Path, what: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const BLOCK: u64 = 1 << 20;
    let mut file = std::fs::File::open(f).ok()?;
    let mut end = file.metadata().ok()?.len();
    let stop = end.saturating_sub(32 * BLOCK);
    // what has been read and is still an incomplete first line
    let mut tail: Vec<u8> = Vec::new();
    while end > stop {
        let start = end.saturating_sub(BLOCK);
        let mut buf = vec![0u8; (end - start) as usize];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut buf).ok()?;
        buf.append(&mut tail);
        end = start;
        // the first line may continue in the previous block
        let first = if start == 0 { 0 } else { buf.iter().position(|b| *b == b'\n').map(|i| i + 1).unwrap_or(buf.len()) };
        let hit = String::from_utf8_lossy(&buf[first..]).lines().rev().find(|l| l.contains(what)).map(|l| l.to_string());
        if hit.is_some() {
            return hit;
        }
        buf.truncate(first);
        tail = buf;
    }
    None
}

/// Newest `rate_limits` event in the Codex session logs (sessions/YYYY/MM/DD/rollout-*.jsonl).
fn codex_sessions(home: &Path) -> Option<AiApp> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    // walk the newest day folders only
    let mut dirs = vec![home.join("sessions")];
    for _ in 0..3 {
        let mut next = Vec::new();
        for d in &dirs {
            let mut subs: Vec<PathBuf> = std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            subs.sort();
            next.extend(subs.into_iter().rev().take(2));
        }
        dirs = next;
    }
    for d in dirs {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                files.push((m, e.path()));
            }
        }
    }
    files.sort();
    for (mtime, f) in files.iter().rev().take(4) {
        let Some(line) = last_line_with(f, "\"rate_limits\"") else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let rl = find_key(&v, "rate_limits")?;
        let ts = v["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp())
            .unwrap_or_else(|| mtime.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0));
        let win = |w: &Value| -> Option<AiWin> {
            let used = pct(&w["used_percent"])?;
            let resets = parse_time(&w["resets_at"]).or_else(|| w["resets_in_seconds"].as_i64().map(|s| ts + s));
            Some(AiWin { used, resets, approx: false })
        };
        let (five, week) = split_windows([(&rl["primary"], "window_minutes"), (&rl["secondary"], "window_minutes")], win, 3600);
        if five.is_none() && week.is_none() {
            continue;
        }
        return Some(AiApp { plan: plan_name(rl["plan_type"].as_str().unwrap_or("")), five, week, updated: ts, ..Default::default() });
    }
    None
}

fn find_key<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(k).filter(|x| x.is_object()) {
                return Some(x);
            }
            m.values().find_map(|x| find_key(x, k))
        }
        Value::Array(a) => a.iter().find_map(|x| find_key(x, k)),
        _ => None,
    }
}

// ---------------------------------------------------------------- Antigravity
fn antigravity() -> Probe {
    let gem = crate::util::home().join(".gemini");
    let daemon = gem.join("antigravity").join("daemon");
    let installed = gem.join("antigravity").is_dir() || gem.join("antigravity-cli").is_dir();
    let mut hubs: Vec<(std::time::SystemTime, Value)> = std::fs::read_dir(&daemon)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("hub_"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, read_json(&e.path())?)))
        .collect();
    hubs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, h) in hubs.iter().filter(|(_, h)| h["pid"].as_u64().map(|p| pid_alive(p as u32)).unwrap_or(true)).take(3) {
        let token = h["csrfToken"].as_str().unwrap_or("");
        let http = h["httpPort"].as_u64().map(|p| format!("http://127.0.0.1:{p}"));
        let https = h["httpsPort"].as_u64().map(|p| format!("https://127.0.0.1:{p}"));
        for base in [http, https].into_iter().flatten() {
            match ag_query(&base, token) {
                Ok(Some(a)) => return Probe::Fresh(a),
                Ok(None) => {}
                Err(e) => {
                    if !e.contains("onnection refused") && !e.contains("denegó") && !e.contains("10061") {
                        log_once(format!("Antigravity {base}: {e}"));
                    }
                }
            }
        }
    }
    if installed {
        Probe::Stale("Abre Antigravity para actualizar".into())
    } else {
        Probe::Missing
    }
}

/// Logs a recurring failure only when it changes, so it does not fill the log.
fn log_once(msg: String) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&msg) {
        log(&msg);
        if seen.len() >= 16 {
            seen.remove(0);
        }
        seen.push(msg);
    }
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
            CloseHandle(h);
            ok
        }
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

fn ag_agent(https: bool) -> ureq::Agent {
    let b = ureq::AgentBuilder::new().timeout(Duration::from_secs(6)).timeout_connect(Duration::from_millis(700));
    if !https {
        return b.build();
    }
    // the language server uses a self-signed certificate on 127.0.0.1
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    match rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions() {
        Ok(cb) => {
            let cfg = cb.dangerous().with_custom_certificate_verifier(std::sync::Arc::new(LocalCert(provider))).with_no_client_auth();
            b.tls_config(std::sync::Arc::new(cfg)).build()
        }
        Err(_) => b.build(),
    }
}

fn ag_post(agent: &ureq::Agent, base: &str, method: &str, token: &str) -> Result<Option<Value>, String> {
    let body = serde_json::json!({
        "metadata": { "ideName": "antigravity", "extensionName": "antigravity", "locale": "en", "ideVersion": "unknown" }
    });
    let r = agent
        .post(&format!("{base}/exa.language_server_pb.LanguageServerService/{method}"))
        .set("Content-Type", "application/json")
        .set("Connect-Protocol-Version", "1")
        .set("X-Codeium-Csrf-Token", token)
        .send_json(body);
    match r {
        Ok(r) => {
            let v: Value = r.into_json().map_err(|e| e.to_string())?;
            // keep the last answer (quota fields only matter) to check the parsing later
            let _ = std::fs::create_dir_all(crate::util::cache_dir());
            let _ = std::fs::write(crate::util::cache_dir().join(format!("antigravity-{method}.json")), strip_private(&v).to_string());
            Ok(Some(v))
        }
        Err(ureq::Error::Status(404, _)) | Err(ureq::Error::Status(501, _)) => Ok(None),
        Err(ureq::Error::Status(c, _)) => Err(format!("HTTP {c}")),
        Err(e) => Err(e.to_string()),
    }
}

/// Drops anything that looks like an identity or a secret before a response is kept on disk.
fn strip_private(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| !["token", "email", "key", "secret", "name"].iter().any(|s| k.to_lowercase().contains(s)) || k.as_str() == "displayName")
                .map(|(k, x)| (k.clone(), strip_private(x)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(strip_private).collect()),
        o => o.clone(),
    }
}

fn ag_query(base: &str, token: &str) -> Result<Option<AiApp>, String> {
    let agent = ag_agent(base.starts_with("https"));
    let t = now();
    if let Some(v) = ag_post(&agent, base, "RetrieveUserQuotaSummary", token)? {
        let (five, week) = ag_buckets(&v);
        if five.is_some() || week.is_some() {
            return Ok(Some(AiApp { five, week, updated: t, ..Default::default() }));
        }
    }
    if let Some(v) = ag_post(&agent, base, "GetUserStatus", token)? {
        let plan = find_str(&v, "planName").unwrap_or_default();
        let (five, week) = ag_buckets(&v);
        if five.is_some() || week.is_some() {
            return Ok(Some(AiApp { plan, five, week, updated: t, ..Default::default() }));
        }
    }
    Ok(None)
}

fn find_str(v: &Value, k: &str) -> Option<String> {
    match v {
        Value::Object(m) => {
            if let Some(s) = m.get(k).and_then(|x| x.as_str()) {
                return Some(s.to_string());
            }
            m.values().find_map(|x| find_str(x, k))
        }
        Value::Array(a) => a.iter().find_map(|x| find_str(x, k)),
        _ => None,
    }
}

/// Collects every quota bucket (anything with a `remainingFraction`) and keeps the most
/// constrained one per cadence. Buckets without an explicit weekly marker count as the
/// 5-hour (session) window, which is what the IDE's per-model quotas are.
fn ag_buckets(v: &Value) -> (Option<AiWin>, Option<AiWin>) {
    let mut five: Option<AiWin> = None;
    let mut week: Option<AiWin> = None;
    fn walk(v: &Value, ctx: &str, out: &mut Vec<(String, f32, Option<i64>)>) {
        match v {
            Value::Object(m) => {
                let mut label = ctx.to_string();
                for k in ["bucketId", "displayName", "window", "description", "label", "modelName", "model"] {
                    if let Some(s) = m.get(k).and_then(|x| x.as_str()) {
                        label.push(' ');
                        label.push_str(s);
                    }
                }
                let frac = m
                    .get("remainingFraction")
                    .and_then(|x| x.as_f64())
                    .or_else(|| m.get("remaining").and_then(|r| r.get("remainingFraction")).and_then(|x| x.as_f64()))
                    .or_else(|| m.get("quotaInfo").and_then(|r| r.get("remainingFraction")).and_then(|x| x.as_f64()));
                let reset = m
                    .get("resetTime")
                    .or_else(|| m.get("remaining").and_then(|r| r.get("resetTime")))
                    .or_else(|| m.get("quotaInfo").and_then(|r| r.get("resetTime")))
                    .and_then(parse_time);
                if let Some(f) = frac {
                    out.push((label.to_lowercase(), f as f32, reset));
                    return;
                }
                for x in m.values() {
                    walk(x, &label, out);
                }
            }
            Value::Array(a) => {
                for x in a {
                    walk(x, ctx, out);
                }
            }
            _ => {}
        }
    }
    let mut all = Vec::new();
    walk(v, "", &mut all);
    for (label, frac, reset) in all {
        if ["image", "lite", "autocomplete", "tab "].iter().any(|k| label.contains(k)) {
            continue;
        }
        let w = AiWin { used: (1.0 - frac).clamp(0.0, 1.0), resets: reset, approx: false };
        let weekly = ["week", "7d", "7-day", "seven"].iter().any(|k| label.contains(k));
        let slot = if weekly { &mut week } else { &mut five };
        if slot.as_ref().map(|s| w.used > s.used).unwrap_or(true) {
            *slot = Some(w);
        }
    }
    (five, week)
}

/// Accepts the language server's self-signed certificate (only used for 127.0.0.1).
#[derive(Debug)]
struct LocalCert(std::sync::Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for LocalCert {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &rustls::pki_types::CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Human "time until": "2 h 14 min", "3 d 5 h", "12 min".
pub fn fmt_in(secs: i64) -> String {
    let m = (secs + 59) / 60;
    if m < 60 {
        format!("{m} min")
    } else if m < 24 * 60 {
        let (h, mm) = (m / 60, m % 60);
        if mm == 0 || h >= 10 {
            format!("{h} h")
        } else {
            format!("{h} h {mm} min")
        }
    } else {
        let (d, h) = (m / 1440, (m % 1440) / 60);
        if h == 0 {
            format!("{d} d")
        } else {
            format!("{d} d {h} h")
        }
    }
}

/// "hace 3 min" style age of a reading.
pub fn fmt_age(secs: i64) -> String {
    if secs < 90 {
        "ahora".into()
    } else {
        format!("hace {}", fmt_in(secs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_summary_buckets() {
        let v = serde_json::json!({"response": {"groups": [
            {"displayName": "Gemini Models", "buckets": [
                {"bucketId": "gemini-5h", "window": "5h", "remaining": {"remainingFraction": 0.8}, "resetTime": "2030-01-01T00:00:00Z"},
                {"bucketId": "gemini-weekly", "window": "weekly", "remaining": {"remainingFraction": 0.6}}
            ]},
            {"displayName": "Claude and GPT models", "buckets": [
                {"bucketId": "claude-gpt-5h", "remaining": {"remainingFraction": 0.3}},
                {"bucketId": "claude-gpt-weekly", "remaining": {"remainingFraction": 0.9}}
            ]}
        ]}});
        let (f, w) = ag_buckets(&v);
        assert!((f.unwrap().used - 0.7).abs() < 1e-4);
        assert!((w.unwrap().used - 0.4).abs() < 1e-4);
    }

    #[test]
    fn ag_status_models() {
        let v = serde_json::json!({"userStatus": {"cascadeModelConfigData": {"clientModelConfigs": [
            {"label": "Gemini 3 Pro", "quotaInfo": {"remainingFraction": 0.5, "resetTime": "2030-01-01T00:00:00Z"}},
            {"label": "Claude Sonnet", "quotaInfo": {"remainingFraction": 0.25, "resetTime": "2030-01-01T01:00:00Z"}}
        ]}}});
        let (f, w) = ag_buckets(&v);
        assert!((f.unwrap().used - 0.75).abs() < 1e-4);
        assert!(w.is_none());
    }

    #[test]
    fn codex_log_line() {
        let v: Value = serde_json::from_str(r#"{"timestamp":"2026-07-23T22:30:00Z","payload":{"rate_limits":{"primary":{"used_percent":10.0,"window_minutes":300,"resets_at":1796853727},"secondary":{"used_percent":23.0,"window_minutes":10080,"resets_at":1796908273},"plan_type":"plus"}}}"#).unwrap();
        let rl = find_key(&v, "rate_limits").unwrap();
        let win = |w: &Value| Some(AiWin { used: pct(&w["used_percent"])?, resets: parse_time(&w["resets_at"]), approx: false });
        let (f, w) = split_windows([(&rl["primary"], "window_minutes"), (&rl["secondary"], "window_minutes")], win, 3600);
        assert!((f.unwrap().used - 0.10).abs() < 1e-4);
        assert_eq!(w.unwrap().resets, Some(1796908273));
    }

    #[test]
    fn tail_of_a_long_log() {
        let p = std::env::temp_dir().join(format!("vitrina-test-{}.jsonl", std::process::id()));
        let long = "x".repeat(700_000);
        // the wanted line crosses a block boundary and is followed by others
        std::fs::write(&p, format!("KEY primera\n{long}\nKEY última {long}\n{long}\nfin\n")).unwrap();
        let got = last_line_with(&p, "KEY");
        let none = last_line_with(&p, "NADA");
        std::fs::write(&p, "KEY única").unwrap();
        let one = last_line_with(&p, "KEY");
        let _ = std::fs::remove_file(&p);
        let got = got.unwrap();
        assert!(got.starts_with("KEY última x") && got.ends_with('x') && got.len() > 700_000);
        assert!(none.is_none());
        assert_eq!(one.as_deref(), Some("KEY única"));
    }

    #[test]
    fn desktop_estimate() {
        let s = vec![(0, 0.0, 0.1), (3600, 0.1, 0.12), (7200, 0.2, 0.13)];
        let w = estimate(&s, |x| x.1, 0.2, 5 * 3600);
        assert_eq!(w.resets, Some(3600 + 5 * 3600));
    }
}

// ---------------------------------------------------------------- app icons
/// Image id of an app's icon tile for the light (dark = false) or dark theme.
pub fn icon_id(app: &str, dark: bool) -> Option<u64> {
    let k = APPS.iter().position(|(id, _)| *id == app)? as u64;
    Some(crate::data::IMG_AI + k * 2 + dark as u64)
}

/// Where each icon comes from: the app installed on this computer when it is there (its own
/// icon files), otherwise the official website. Logos are fetched at run time and cached; the
/// repository ships none of them.
struct IconSrc {
    id: &'static str,
    /// (light-theme picture, dark-theme picture); for plated icons both are the same tile
    local: fn() -> Option<(image::RgbaImage, image::RgbaImage)>,
    url: &'static str,
    /// the downloaded picture already is a full tile (its own background)
    plated: bool,
}

const ICONS: [IconSrc; 3] = [
    IconSrc { id: "claude", local: claude_icon_local, url: "https://claude.ai/apple-touch-icon.png", plated: true },
    IconSrc { id: "codex", local: codex_icon_local, url: "https://openai.com/apple-icon.png", plated: true },
    IconSrc { id: "antigravity", local: no_icon, url: "https://antigravity.google/assets/image/antigravity-logo.png", plated: false },
];

const TILE: u32 = 128;

fn no_icon() -> Option<(image::RgbaImage, image::RgbaImage)> {
    None
}

/// Root folders of installed MSIX packages whose full name starts with `prefix` (Windows).
#[cfg(windows)]
fn package_roots(prefix: &str) -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let base = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let wide: Vec<u16> = base.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out = Vec::new();
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        let mut i = 0;
        loop {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(key, i, buf.as_mut_ptr(), &mut len, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            i += 1;
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            if name.starts_with(prefix) {
                if let Some(root) = crate::plat::reg_string(&format!(r"{base}\{name}"), "PackageRootFolder") {
                    out.push(PathBuf::from(root));
                }
            }
        }
        RegCloseKey(key);
    }
    // newest version last
    out.sort();
    out
}

#[cfg(not(windows))]
fn package_roots(_prefix: &str) -> Vec<PathBuf> {
    Vec::new()
}

fn open_png(p: &Path) -> Option<image::RgbaImage> {
    image::open(p).ok().map(|i| i.to_rgba8())
}

fn claude_icon_local() -> Option<(image::RgbaImage, image::RgbaImage)> {
    let root = package_roots("Claude_").pop()?;
    let a = root.join("assets");
    let img = ["Square44x44Logo.targetsize-256.png", "Square310x310Logo.png", "Square150x150Logo.scale-400.png"]
        .iter()
        .find_map(|f| open_png(&a.join(f)))?;
    let t = tile(&img, None, 1.0);
    Some((t.clone(), t))
}

fn codex_icon_local() -> Option<(image::RgbaImage, image::RgbaImage)> {
    let root = package_roots("OpenAI.Codex_").pop()?;
    let a = root.join("assets");
    // white knot (for dark tiles) and black knot (for light tiles), as the app ships them
    let white = open_png(&a.join("Square44x44Logo.targetsize-256_altform-unplated.png"))?;
    let black = open_png(&a.join("Square44x44Logo.targetsize-256_altform-lightunplated.png")).unwrap_or_else(|| invert(&white));
    Some((tile(&black, Some([255, 255, 255]), 0.78), tile(&white, Some([12, 12, 12]), 0.78)))
}

fn invert(img: &image::RgbaImage) -> image::RgbaImage {
    let mut o = img.clone();
    for p in o.pixels_mut() {
        p[0] = 255 - p[0];
        p[1] = 255 - p[1];
        p[2] = 255 - p[2];
    }
    o
}

/// A TILE×TILE square: `img` scaled to `scale` of the tile, centred on `bg` (or the picture
/// itself filling the tile when it already has its own background).
fn tile(img: &image::RgbaImage, bg: Option<[u8; 3]>, scale: f32) -> image::RgbaImage {
    use image::imageops::FilterType;
    let Some(bg) = bg else {
        return image::imageops::resize(img, TILE, TILE, FilterType::Lanczos3);
    };
    let mut t = image::RgbaImage::from_pixel(TILE, TILE, image::Rgba([bg[0], bg[1], bg[2], 255]));
    let side = (TILE as f32 * scale).round() as u32;
    let (w, h) = if img.width() >= img.height() {
        (side, (side as f32 * img.height() as f32 / img.width() as f32).round().max(1.0) as u32)
    } else {
        ((side as f32 * img.width() as f32 / img.height() as f32).round().max(1.0) as u32, side)
    };
    let small = image::imageops::resize(img, w, h, FilterType::Lanczos3);
    image::imageops::overlay(&mut t, &small, ((TILE - w) / 2) as i64, ((TILE - h) / 2) as i64);
    t
}

fn fetch_icon(url: &str, cache: &Path) -> Option<image::RgbaImage> {
    let fresh = std::fs::metadata(cache)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().map(|e| e < Duration::from_secs(14 * 86400)).unwrap_or(true))
        .unwrap_or(false);
    if !fresh {
        for ua in [concat!("vitrina/", env!("CARGO_PKG_VERSION")), "Mozilla/5.0 (compatible; vitrina)"] {
            let r = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).user_agent(ua).build().get(url).call();
            if let Ok(r) = r {
                let mut v = Vec::new();
                use std::io::Read;
                if r.into_reader().take(4 << 20).read_to_end(&mut v).is_ok() && image::load_from_memory(&v).is_ok() {
                    let _ = std::fs::create_dir_all(cache.parent().unwrap_or(Path::new(".")));
                    let _ = std::fs::write(cache, &v);
                    break;
                }
            }
        }
    }
    image::open(cache).ok().map(|i| i.to_rgba8())
}

/// Loads the three app icons (local first, then the web) and sends them as images.
pub fn load_icons(tx: Tx) {
    for s in &ICONS {
        let pair = (s.local)().or_else(|| {
            let cache = crate::util::cache_dir().join("iconos").join(format!("{}.png", s.id));
            let img = fetch_icon(s.url, &cache)?;
            Some(if s.plated {
                // the web logos come as black-on-white (OpenAI) or full-colour tiles (Claude)
                let light = tile(&img, None, 1.0);
                let dark = if s.id == "codex" { invert(&light) } else { light.clone() };
                (light, dark)
            } else {
                (tile(&img, Some([255, 255, 255]), 0.86), tile(&img, Some([28, 28, 30]), 0.86))
            })
        });
        match pair {
            Some((light, dark)) => {
                for (img, d) in [(light, false), (dark, true)] {
                    let (w, h) = img.dimensions();
                    let Some(id) = icon_id(s.id, d) else { continue };
                    let _ = tx.send(Msg::Image { id, w, h, rgba: img.into_raw() });
                }
            }
            None => log(&format!("sin icono de {}: se dibuja uno genérico", s.id)),
        }
    }
}
