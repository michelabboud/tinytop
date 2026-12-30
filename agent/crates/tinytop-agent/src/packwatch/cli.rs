use super::*;
use std::{collections::BTreeMap, io::Read};

#[derive(Default)]
pub(super) struct Flags(BTreeMap<String, String>);
impl Flags {
    fn parse(args: &[String]) -> Result<(Vec<&str>, Self), String> {
        let mut words = Vec::new();
        let mut flags = Self::default();
        let mut it = args.iter();
        while let Some(word) = it.next() {
            if word == "--json" {
                continue;
            }
            if word.starts_with("--") {
                let value = it
                    .next()
                    .filter(|s| !s.starts_with("--") && !s.is_empty())
                    .ok_or("missing option value")?;
                if flags.0.insert(word.clone(), value.clone()).is_some() {
                    return Err("duplicate PackWatch option".into());
                }
            } else {
                words.push(word.as_str())
            }
        }
        Ok((words, flags))
    }
    fn take(&mut self, k: &str) -> Option<String> {
        self.0.remove(k)
    }
    pub(super) fn need(&mut self, k: &str) -> Result<String, String> {
        self.take(k).ok_or_else(|| format!("missing {k}"))
    }
    pub(super) fn done(&self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("unexpected option for this PackWatch command".into())
        }
    }
}
fn input(flags: &mut Flags) -> Result<String, String> {
    if flags.need("--input")? != "-" {
        return Err("use --input - to read from stdin".into());
    }
    flags.done()?;
    let mut s = String::new();
    std::io::stdin()
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut s)
        .map_err(|_| "could not read UTF-8 input")?;
    if s.len() as u64 > MAX_CONFIG_BYTES {
        return Err("input exceeds 256 KiB".into());
    }
    Ok(s)
}
pub async fn cli(args: &[String]) -> Result<(), String> {
    let (words, mut f) = Flags::parse(args)?;
    let url = match f.take("--sqlite") {
        Some(path) => crate::normalize_sqlite_url(&path),
        None => crate::default_sqlite_url(),
    }
    .map_err(|e| e.to_string())?;
    let dir = directory(&url)?;
    let result = execute(&dir, &words, &mut f).await?;
    println!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
    );
    Ok(())
}

pub(super) async fn status(dir: &Path) -> Result<Value, String> {
    if !dir.join(DATABASE).try_exists().map_err(|e| e.to_string())? {
        return Ok(
            json!({"configuration": Config::default().summary(),"running":false,"peers":[]}),
        );
    }
    prepare(dir)?;
    let store = HealthStore::open(&dir.join(DATABASE)).await?;
    reconcile(dir, &store).await?;
    let (_, cfg) = load(&store).await?;
    let peers = mesh::MeshStore::new(dir.into()).peers()?;
    let running = match File::open(dir.join(RUN_LOCK)) {
        Ok(file) => match file.try_lock_shared() {
            Ok(()) => false,
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.to_string()),
    };
    // A process suspended while holding its file lock is not live evidence.
    // Use monotonic elapsed time here and in the runner, never wall-clock age.
    let running = if running {
        tokio::time::timeout(Duration::from_secs(2), async {
            let Some(ticket) = store.request_pulse().await? else {
                return Ok::<bool, String>(false);
            };
            loop {
                if store.pulse_confirmed(ticket).await? {
                    return Ok(true);
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or(Ok(false))?
    } else {
        false
    };
    let mut data = store.status().await?;
    if let Some(states) = data["states"].as_array_mut() {
        for s in states {
            if !running {
                s["state"] = json!("stale");
            }
        }
    }
    data["configuration"] = cfg.summary();
    data["running"] = json!(running);
    data["peers"] = json!(
        peers
            .iter()
            .map(|p| json!({"id":p.id,"failure_zone":cfg.peer_zones.get(&p.id),"shares_local_zone":cfg.peer_zones.get(&p.id).zip(cfg.failure_zone.as_ref()).map(|(a,b)|a==b),"sharing":p.inbound_checks,"watching":p.outbound_checks}))
            .collect::<Vec<_>>()
    );
    Ok(data)
}
async fn execute(dir: &Path, words: &[&str], f: &mut Flags) -> Result<Value, String> {
    if words == ["status"] {
        f.done()?;
        return status(dir).await;
    }
    if words == ["alerts", "test"] {
        f.done()?;
        runtime::send(&json!({"event":"packwatch.test","version":1})).await?;
        return Ok(json!({"delivered":true}));
    }
    prepare(dir)?;
    // A status poll must never contend with an impending dispatch.
    if words == ["recovery", "status"] {
        let store = HealthStore::open(&dir.join(DATABASE)).await?;
        let (rev, cfg) = load(&store).await?;
        return recovery::execute(dir, &store, rev, &cfg, "status", f).await;
    }
    let _write = lock(dir, "edit.lock")?;
    if words == ["recovery", "off"] {
        f.done()?;
        return recovery::off(dir);
    }
    // Stopping uploads must not depend on a working health store or mesh.
    if words == ["hub", "off"] {
        f.done()?;
        return hub::off(dir);
    }
    let store = HealthStore::open(&dir.join(DATABASE)).await?;
    reconcile(dir, &store).await?;
    let (rev, old) = load(&store).await?;
    if let ["recovery", action] = words {
        return recovery::execute(dir, &store, rev, &old, action, f).await;
    }
    let mut cfg = old.clone();
    let trust = mesh::MeshStore::new(dir.into());
    match words {
        ["hub", action @ ("preview" | "on")] => {
            let labels = f.need("--share")?.split(',').map(str::to_owned).collect();
            let confirm = if *action == "on" {
                Some(f.need("--confirm")?)
            } else {
                None
            };
            f.done()?;
            let incidents = if confirm.is_some() {
                store.local_incidents().await?
            } else {
                BTreeMap::new()
            };
            return hub::select(dir, rev, &old, labels, confirm, incidents);
        }
        ["hub", "status"] => {
            f.done()?;
            return hub::status(dir, rev, &old);
        }
        ["config", "export"] => {
            f.done()?;
            return serde_json::to_value(cfg).map_err(|e| e.to_string());
        }
        ["config", "import"] => {
            let text = input(f)?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|_| "expected a PackWatch configuration object")?;
            if value["version"] != 1 {
                return Err("expected configuration version 1".into());
            }
            cfg = serde_json::from_value(value).map_err(|_| "invalid PackWatch configuration")?;
            // Targets are local. Imports cannot turn on a listener or send alerts.
            if cfg.listen != old.listen || cfg.alerts != old.alerts || cfg.profile != old.profile {
                return Err("change profile, alerts or listener explicitly before import".into());
            }
        }
        ["profile", "set", profile] => {
            cfg.profile = serde_json::from_value(json!(profile))
                .map_err(|_| "choose monitor, watchdog-only or combined")?
        }
        ["disable"] => {
            cfg.profile = Profile::Monitor;
            cfg.listen = None;
        }
        ["enable"] => {
            cfg.listen = Some(
                f.need("--listen")?
                    .parse()
                    .map_err(|_| "expected --listen IP:PORT")?,
            );
            if cfg.profile == Profile::Monitor {
                return Err("select a watchdog profile first".into());
            }
        }
        ["mesh", "off"] => cfg.listen = None,
        ["alerts", setting] => {
            cfg.alerts = match *setting {
                "on" => true,
                "off" => false,
                _ => return Err("choose alerts on, off or test".into()),
            }
        }
        ["check", "add", kind] => {
            let target = match *kind {
                "agent" => String::new(),
                "http" => f.need("--url")?,
                "service" | "process" => f.need("--name")?,
                _ => return Err("choose agent, process, service or http".into()),
            };
            let mut check = Check {
                id: f.need("--id")?,
                kind: kind.to_string(),
                target,
                expected: expected_status(),
                token_env: None,
                version: 1,
                enabled: true,
                privacy: Default::default(),
                interval: None,
                timeout: None,
                failures: None,
                recoveries: None,
            };
            if *kind == "http" {
                check.token_env = f.take("--token-env");
                if let Some(raw) = f.take("--expected") {
                    check.expected = raw.parse().map_err(|_| "invalid HTTP status")?
                }
            }
            check.interval = f
                .take("--interval")
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| "invalid interval")?;
            check.timeout = f
                .take("--timeout")
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| "invalid timeout")?;
            check.failures = f
                .take("--failures")
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| "invalid failures")?;
            check.recoveries = f
                .take("--recoveries")
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| "invalid recoveries")?;
            if let Some(v) = f.take("--privacy") {
                check.privacy = serde_json::from_value(json!(v))
                    .map_err(|_| "choose local-only or explicit-grant")?;
            }
            cfg.checks.push(check);
        }
        ["check", action @ ("enable" | "disable"), id] => {
            cfg.checks
                .iter_mut()
                .find(|c| c.id == *id)
                .ok_or("unknown check")?
                .enabled = *action == "enable";
        }
        ["zone", "set", observer, zone] => {
            if *observer == "local" {
                cfg.failure_zone = Some(zone.to_string());
            } else if trust.peers()?.iter().any(|p| p.id == *observer) {
                cfg.peer_zones
                    .insert(observer.to_string(), zone.to_string());
            } else {
                return Err("choose local or a paired observer ID".into());
            }
        }
        ["check", "remove", id] => {
            cfg.checks.retain(|c| c.id != *id);
            if old == cfg {
                return Err("unknown check".into());
            }
        }
        ["policy", "set"] => {
            for (k, dest) in [
                ("--interval", &mut cfg.interval),
                ("--timeout", &mut cfg.timeout),
            ] {
                if let Some(v) = f.take(k) {
                    *dest = v.parse().map_err(|_| "invalid seconds")?
                }
            }
            for (k, dest) in [
                ("--freshness-intervals", &mut cfg.freshness_intervals),
                ("--failures", &mut cfg.failures),
                ("--recoveries", &mut cfg.recoveries),
            ] {
                if let Some(v) = f.take(k) {
                    *dest = v.parse().map_err(|_| "invalid threshold")?
                }
            }
        }
        ["pairing", "create"] => {
            let addr = cfg
                .listen
                .filter(|_| cfg.profile != Profile::Monitor)
                .ok_or("enable a mesh listener first")?;
            let minutes = match f.take("--expires") {
                None => 10u64,
                Some(s) => s
                    .strip_suffix('m')
                    .and_then(|v| v.parse().ok())
                    .filter(|m| (1..=10).contains(m))
                    .ok_or("use 1m to 10m")?,
            };
            let ids: Vec<String> = f
                .take("--share")
                .map(|s| s.split(',').map(str::to_owned).collect())
                .unwrap_or_default();
            if ids.iter().any(|id| {
                !cfg.checks
                    .iter()
                    .any(|c| c.id == *id && c.enabled && c.privacy == Privacy::ExplicitGrant)
            }) {
                return Err("share only enabled explicit-grant check IDs".into());
            }
            f.done()?;
            let identity = mesh::MeshIdentity::load_or_create(dir)?;
            let offer: mesh::PairingOffer =
                trust.create_offer(&identity, addr, ids, Duration::from_secs(minutes * 60))?;
            return serde_json::to_value(offer).map_err(|e| e.to_string());
        }
        ["peer", "pair"] => {
            let id = f.need("--offer")?;
            let fingerprint = f.need("--fingerprint")?;
            let text = input(f)?;
            let identity = mesh::MeshIdentity::load_or_create(dir)?;
            let peer = trust.pair(&identity, &id, &text, &fingerprint)?;
            reconcile(dir, &store).await.map_err(
                |_| "peer paired, local state update pending. Run packwatch status to retry",
            )?;
            return Ok(
                json!({"paired":peer.id,"fingerprint":peer.fingerprint,"watching":peer.outbound_checks,"sharing":peer.inbound_checks}),
            );
        }
        ["peer", "revoke", id] => {
            f.done()?;
            if id.len() != 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return Err("expected a lowercase peer fingerprint".into());
            }
            let changed = trust.revoke(id)?;
            reconcile(dir, &store).await.map_err(
                |_| "peer revoked, local state update pending. Run packwatch status to retry",
            )?;
            return Ok(json!({"revoked":id,"changed":changed}));
        }
        _ => return Err("unknown command, see tinytop packwatch --help".into()),
    }
    f.done()?;
    cfg.validate()?;
    // A monitoring process cannot turn off telemetry in place. Make the
    // operator stop it before switching between active profiles.
    if cfg.profile != old.profile
        && cfg.profile != Profile::Monitor
        && old.profile != Profile::Monitor
    {
        let _idle = lock(dir, RUN_LOCK)
            .map_err(|_| "stop the active service before switching watchdog profiles")?;
    }
    if cfg == old {
        return Ok(
            json!({"revision":rev,"configuration":cfg.summary(),"listener":cfg.listen,"restart_required":false}),
        );
    }
    let mut reset = Vec::new();
    for c in &old.checks {
        if !cfg.checks.contains(c) {
            if trust
                .peers()?
                .iter()
                .any(|p| p.inbound_checks.contains(&c.id))
            {
                return Err("revoke sharing peers before changing a shared check".into());
            }
            reset.push(format!("local/{}", c.id));
        }
    }
    if cfg.listen != old.listen || cfg.checks != old.checks || cfg.profile == Profile::Monitor {
        trust.invalidate_offers()?;
    }
    let revision = store
        .compare_exchange_reset(
            rev,
            &serde_json::to_value(&cfg).map_err(|e| e.to_string())?,
            &reset,
            runtime::now(),
        )
        .await?;
    Ok(
        json!({"revision":revision,"configuration":cfg.summary(),"listener":cfg.listen,"restart_required":cfg.profile!=old.profile||cfg.listen!=old.listen}),
    )
}
