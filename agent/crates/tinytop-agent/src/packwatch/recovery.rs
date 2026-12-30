//! The operator grant lives outside the importable configuration and mesh.
use super::*;
use mesh::state::{read_private, write_private};

mod manager;
pub(super) mod worker;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    id: String,
    unit: String,
    url: String,
    identity: String,
    service: String,
    ready: String,
    revision: i64,
    observer: String,
    armed: bool,
}

fn read(dir: &Path) -> Result<Option<Policy>, String> {
    let path = dir.join("recovery.json");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => read_private(&path).map_err(|_| "cannot read private recovery policy".into()),
    }
}

pub(super) fn off(dir: &Path) -> Result<Value, String> {
    write_private(&dir.join("recovery.json"), &Option::<Policy>::None, true)?;
    Ok(json!({"mode":"off"}))
}

fn targets<'a>(cfg: &'a Config, service: &str, ready: &str) -> Result<(&'a str, &'a str), String> {
    if !cfg!(target_os = "linux") || cfg.profile == Profile::Monitor {
        return Err("recovery requires a Linux PackWatch profile".into());
    }
    let find = |id: &str, kind: &str| {
        cfg.checks.iter().find(|c| c.enabled && c.id == id && c.kind == kind
            && c.failures.unwrap_or(cfg.failures) >= 2
            && c.interval.unwrap_or(cfg.interval) * u64::from(c.recoveries.unwrap_or(cfg.recoveries)+1) < 120
            && cfg.local_freshness(id).as_secs() <= 60)
            .ok_or("select enabled local service and HTTP checks with at least two failures, freshness up to 60s and recovery within 120s")
    };
    let unit = find(service, "service")?
        .target
        .strip_prefix("user:")
        .filter(|s| valid_unit(s))
        .ok_or("select a named user:NAME.service")?;
    let check = find(ready, "http")?;
    let url = &check.target;
    let port = ["http://127.0.0.1:", "http://[::1]:"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .and_then(|s| s.split('/').next())
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u16>().ok());
    if url.len() > 2048
        || !url.bytes().all(|b| b.is_ascii_graphic())
        || !matches!(port, Some(1..))
        || url.contains(['?', '#', '\\'])
        || check.token_env.is_some()
        || !(200..300).contains(&check.expected)
    {
        return Err("select unauthenticated loopback HTTP with an explicit port, 2xx status and no query or fragment".into());
    }
    Ok((unit, url))
}

fn valid_unit(s: &str) -> bool {
    s.strip_suffix(".service").is_some_and(|name| {
        !name.is_empty()
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    }) && s.len() <= 128
        && !s.eq_ignore_ascii_case("tinytop.service")
}

// A copied store at another path must not authorize a second runner.
fn scope(dir: &Path, observer: &str) -> Result<String, String> {
    let path = dir
        .canonicalize()
        .map_err(|_| "private recovery directory unavailable")?;
    let hash = tinytop_link::sha256(
        &[
            observer.as_bytes(),
            b"\0",
            path.as_os_str().as_encoded_bytes(),
        ]
        .concat(),
    );
    Ok(tinytop_link::to_hex(&hash[..16]))
}

fn check_policy(
    p: &Policy,
    rev: i64,
    cfg: &Config,
    observer: &str,
    dir: &Path,
) -> Result<(), String> {
    let (unit, url) = targets(cfg, &p.service, &p.ready)?;
    if rev != p.revision
        || p.observer != scope(dir, observer)?
        || unit != p.unit
        || url != p.url
        || p.id.len() != 32
        || !p.id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("stale policy, turn recovery off and observe again".into());
    }
    Ok(())
}

pub(super) async fn execute(
    dir: &Path,
    store: &HealthStore,
    rev: i64,
    cfg: &Config,
    action: &str,
    f: &mut cli::Flags,
) -> Result<Value, String> {
    let path = dir.join("recovery.json");
    let current = read(dir)?;
    match action {
        "status" => {
            f.done()?;
            let mut result = store.recovery_status().await?;
            result["linux"] = json!(cfg!(target_os = "linux"));
            result["mode"] = json!("off");
            if let Some(p) = current {
                let e = store.recovery_evidence(&p.service, &p.ready).await?;
                let mode = if check_policy(&p, rev, cfg, &e.observer_id, dir).is_err() {
                    "stale"
                } else if !store.recovery_authorized(&p.unit, &p.id).await? {
                    "blocked"
                } else if p.armed {
                    "armed"
                } else {
                    "observe"
                };
                result["mode"] = json!(mode);
                result["policy"] = json!({"id":p.id,"unit":p.unit,"service":p.service,"ready":p.ready,"revision":p.revision});
            }
            Ok(result)
        }
        "preview" | "observe" => {
            let service = f.need("--service")?;
            let ready = f.need("--ready")?;
            f.done()?;
            let (unit, url) = targets(cfg, &service, &ready)?;
            let observer = store.recovery_evidence(&service, &ready).await?.observer_id;
            let observer = scope(dir, &observer)?;
            if action == "preview" {
                return Ok(
                    json!({"unit":unit,"service":service,"ready":ready,"documentation":manager::marker(unit,url,&observer)}),
                );
            }
            if current.is_some() {
                return Err("turn recovery off before replacing a policy".into());
            }
            let info = manager::inspect(unit, url, &observer).await?;
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes).map_err(|_| "policy ID unavailable")?;
            let p = Policy {
                id: tinytop_link::to_hex(&bytes),
                unit: unit.into(),
                url: url.into(),
                identity: info.identity,
                service,
                ready,
                revision: rev,
                observer,
                armed: false,
            };
            store
                .recovery_provision(&p.unit, &p.id, runtime::now())
                .await?;
            write_private(&path, &p, true)?;
            Ok(
                json!({"mode":"observe","unit":unit,"service":p.service,"ready":p.ready,"revision":rev,"confirm":p.id}),
            )
        }
        "arm" => {
            let confirmation = f.need("--confirm")?;
            f.done()?;
            let mut p = current
                .filter(|p| !p.armed && p.id == confirmation)
                .ok_or("confirm the current observation policy")?;
            let e = store.recovery_evidence(&p.service, &p.ready).await?;
            check_policy(&p, rev, cfg, &e.observer_id, dir)?;
            let ready = cfg
                .checks
                .iter()
                .find(|c| c.id == p.ready)
                .ok_or("missing readiness check")?;
            if probes::probe(
                ready,
                Duration::from_secs(ready.timeout.unwrap_or(cfg.timeout)),
            )
            .await
            .0 != "healthy"
            {
                return Err("verify local readiness before arming".into());
            }
            let info = manager::inspect(&p.unit, &p.url, &p.observer).await?;
            if info.identity != p.identity || !info.running {
                return Err("restore the service and verify its definition before arming".into());
            }
            if !store.recovery_authorized(&p.unit, &p.id).await? {
                return Err(
                    "recovery ledger unavailable or blocked, inspect recovery status".into(),
                );
            }
            p.armed = true;
            write_private(&path, &p, true)?;
            Ok(json!({"mode":"armed","unit":p.unit,"revision":rev}))
        }
        "reconcile" => {
            let unit = f.need("--unit")?;
            let confirmation = f.need("--confirm")?;
            f.done()?;
            if current.is_some() || !valid_unit(&unit) || unit != confirmation {
                return Err("turn recovery off and confirm the exact service".into());
            }
            let _runner = lock(dir, RUN_LOCK)?;
            store.recovery_reconcile(&unit, runtime::now()).await?;
            Ok(json!({"reconciled":unit}))
        }
        _ => Err("unknown recovery command".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_cannot_follow_a_copied_database_or_replacement_observer() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let original = scope(a.path(), "observer-a").unwrap();
        assert_ne!(original, scope(b.path(), "observer-a").unwrap());
        assert_ne!(original, scope(a.path(), "observer-b").unwrap());
    }

    #[test]
    fn off_is_durable_without_a_database() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("private");
        prepare(&dir).unwrap();
        off(&dir).unwrap();
        assert!(read(&dir).unwrap().is_none());
        assert!(!dir.join(DATABASE).exists());
    }
}
