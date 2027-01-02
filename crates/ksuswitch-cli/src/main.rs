mod backends;
mod device;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod elf_mod;
mod state;

use anyhow::{Context, Result, bail, ensure};
use device::Device;
use ksuswitch_core::{
    apk,
    compat::BackendId,
    discovery::discover,
    packages::{InstalledApp, parse_list},
};
use serde_json::json;
use state::{DIR, Store};
use std::{env, fs, path::Path, process::Command, str::FromStr};

const USAGE: &str = "ksuswitch status [USER_ID]
ksuswitch apps [USER_ID]
ksuswitch inspect USER_ID PACKAGE
ksuswitch verify APK [ANDROID_API]
ksuswitch config [set [--preferred-backend auto|proc_profile|dynamic_manager|debug_param|companion_lkm] [--boot-fail-limit N]]
ksuswitch register USER_ID PACKAGE SHA256[,SHA256...]
ksuswitch forget PACKAGE
ksuswitch apply PACKAGE [--backend ID] [--user USER_ID] [--no-trial] [--allow-unknown]
ksuswitch confirm TRIAL_ID
ksuswitch cancel
ksuswitch restore
ksuswitch lkm-lock 0|1
ksuswitch logs [LINES]";

pub fn command(binary: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(binary)
        .args(args)
        .output()
        .with_context(|| format!("cannot run {binary}"))?;
    ensure!(
        output.status.success(),
        "{binary} failed ({}): {} {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim(),
        String::from_utf8_lossy(&output.stdout).trim()
    );
    Ok(String::from_utf8(output.stdout)?)
}

pub fn installed(user_id: u32) -> Result<Vec<InstalledApp>> {
    let text = command(
        "/system/bin/cmd",
        &[
            "package",
            "list",
            "packages",
            "-f",
            "-U",
            "--show-versioncode",
            "--user",
            &user_id.to_string(),
        ],
    )?;
    parse_list(&text, user_id)
}

fn status(user_id: u32) -> Result<serde_json::Value> {
    let state::Snapshot {
        config,
        state,
        trusted,
        profiles,
    } = state::load_snapshot()?;
    let device = Device::load(config.preferred_backend, state.dm_owned.as_ref())?;
    let other;
    let apps = if user_id == 0 {
        &device.apps
    } else {
        other = installed(user_id)?;
        &other
    };
    let (candidates, skipped) = discover(
        apps,
        device.current.as_deref(),
        device.sdk,
        &trusted,
        &profiles,
        device.backend,
        device.caps.as_ref(),
    );
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "user_id": user_id,
        "kernel": device.release,
        "kmi": device.kmi,
        "caps": device.caps,
        "profile": device.profile,
        "current": device.current,
        "current_appid": device.current_appid,
        "backend": device.backend,
        "preferred_backend": config.preferred_backend,
        "probes": device.probes,
        "lkm": device.lkm,
        "config": config,
        "state": state.view()?,
        "apps": candidates,
        "all_apps_count": apps.len(),
        "skipped": skipped,
    }))
}

fn inspect(user_id: u32, package: &str) -> Result<serde_json::Value> {
    let state::Snapshot {
        trusted, profiles, ..
    } = state::load_snapshot()?;
    let apps = installed(user_id)?;
    let app = apps
        .iter()
        .find(|a| a.package == package)
        .context("manager_missing")?;
    let sdk = device::sdk()?;
    let verified = app.verify(sdk)?;
    let shared: Vec<_> = apps
        .iter()
        .filter(|peer| peer.uid == app.uid && peer.package != app.package)
        .map(|peer| &peer.package)
        .collect();
    let known = ksuswitch_core::compat::match_profile(&profiles, package, &verified.signer_sha256);
    let registered = trusted.get(package) == Some(&verified.signer_sha256);
    Ok(json!({
        "app": app,
        "apk": verified,
        "sdk": sdk,
        "shared_uid_packages": shared,
        "known_family": known.map(|p| &p.name),
        "locally_registered": registered,
    }))
}

fn handle_config(store: &mut Store, args: &[String]) -> Result<serde_json::Value> {
    if args.len() == 1 {
        return Ok(json!(store.config));
    }
    ensure!(args.get(1).map(String::as_str) == Some("set"), "{USAGE}");
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--preferred-backend" => {
                let val = args.get(i + 1).context("missing value")?.as_str();
                store.config.preferred_backend = if val == "auto" {
                    None
                } else {
                    Some(BackendId::from_str(val)?)
                };
                i += 2;
            }
            "--boot-fail-limit" => {
                let val: u32 = args.get(i + 1).context("missing value")?.parse()?;
                ensure!((1..=10).contains(&val), "invalid_input");
                store.config.boot_fail_limit = val;
                i += 2;
            }
            _ => bail!("{USAGE}"),
        }
    }
    store.save_config()?;
    store.log(&format!("config updated: {:?}", store.config));
    Ok(json!(store.config))
}

fn handle_apply(store: &mut Store, args: &[String]) -> Result<serde_json::Value> {
    ensure!(args.len() >= 2, "{USAGE}");
    let package = &args[1];
    let mut backend_override: Option<BackendId> = None;
    let mut user_id: u32 = 0;
    let mut no_trial = false;
    let mut allow_unknown = false;

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--backend" => {
                let val = args.get(i + 1).context("missing value")?;
                backend_override = Some(BackendId::from_str(val)?);
                i += 2;
            }
            "--user" => {
                user_id = args.get(i + 1).context("missing value")?.parse()?;
                i += 2;
            }
            "--no-trial" => {
                no_trial = true;
                i += 1;
            }
            "--allow-unknown" => {
                allow_unknown = true;
                i += 1;
            }
            _ => bail!("{USAGE}"),
        }
    }

    let device = Device::load(
        store.config.preferred_backend,
        store.state.dm_owned.as_ref(),
    )?;
    store.start(
        &device,
        package,
        user_id,
        backend_override,
        no_trial,
        allow_unknown,
    )?;
    store.state.view()
}

fn uninstall(dir: &Path) -> Result<serde_json::Value> {
    let mut store = Store::open(dir)?;
    let outcome = store.restore()?;
    fs::remove_dir_all(dir).context("remove KsuSwitch state")?;
    Ok(json!({
        "cleared": outcome.cleared,
        "lkm_unloaded": outcome.lkm_unloaded,
        "uninstalled": true,
    }))
}

fn update(args: &[String]) -> Result<serde_json::Value> {
    let mut store = Store::open(Path::new(DIR))?;
    match args[0].as_str() {
        "config" => return handle_config(&mut store, args),
        "register" if args.len() == 4 => {
            let apps = installed(args[1].parse()?)?;
            let app = apps
                .iter()
                .find(|a| a.package == args[2])
                .context("manager_missing")?;
            let apk = app.verify(device::sdk()?)?;
            ensure!(apk.signer_sha256.join(",") == args[3], "identity_changed");
            store.trusted.insert(app.package.clone(), apk.signer_sha256);
            store.save_trusted()?;
            store.log(&format!("register: pkg={}", app.package));
        }
        "forget" if args.len() == 2 => {
            store.trusted.remove(&args[1]);
            store.save_trusted()?;
            store.log(&format!("forget: pkg={}", args[1]));
        }
        "apply" => return handle_apply(&mut store, args),
        "confirm" if args.len() == 2 => {
            let device = Device::load(
                store.config.preferred_backend,
                store.state.dm_owned.as_ref(),
            )?;
            store.confirm(&device, &args[1])?;
        }
        "cancel" if args.len() == 1 => {
            let device = Device::load(
                store.config.preferred_backend,
                store.state.dm_owned.as_ref(),
            )?;
            let outcome = store.rollback(&device, false)?;
            return Ok(json!({
                "cleared": outcome.cleared,
                "lkm_unloaded": outcome.lkm_unloaded,
                "state": store.state.view()?,
            }));
        }
        "restore" if args.len() == 1 => {
            let outcome = store.restore()?;
            return Ok(json!({
                "cleared": outcome.cleared,
                "lkm_unloaded": outcome.lkm_unloaded,
                "state": store.state.view()?,
            }));
        }
        "prepare" if args.len() == 1 => store.prepare()?,
        "resume" | "completed" if args.len() == 1 => store.resume(args[0] == "completed")?,
        _ => bail!("{USAGE}"),
    }
    store.state.view()
}

fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let data = match args.first().map(String::as_str) {
        None | Some("-h" | "--help") => {
            println!("{USAGE}");
            return Ok(());
        }
        Some("status") if args.len() <= 2 => {
            status(args.get(1).map(|s| s.parse()).transpose()?.unwrap_or(0))?
        }
        Some("apps") if args.len() <= 2 => {
            let uid = args.get(1).map(|s| s.parse()).transpose()?.unwrap_or(0);
            json!({ "user_id": uid, "apps": installed(uid)? })
        }
        Some("inspect") if args.len() == 3 => inspect(args[1].parse()?, &args[2])?,
        Some("verify") if (2..=3).contains(&args.len()) => {
            let api = args.get(2).map(|s| s.parse()).transpose()?;
            json!(apk::verify(args[1].as_ref(), api)?)
        }
        Some("lkm-lock") if args.len() == 2 => {
            let enabled = match args[1].as_str() {
                "1" | "true" => true,
                "0" | "false" => false,
                _ => bail!("invalid_input"),
            };
            backends::set_lkm_lock_on_rescan(enabled)?;
            json!({ "lock_on_rescan": enabled })
        }
        Some("logs") if args.len() <= 2 => {
            let n = args.get(1).map(|s| s.parse()).transpose()?.unwrap_or(100);
            json!({ "lines": state::read_logs(n) })
        }
        Some("watch") if args.len() == 2 => return state::watch(&args[1]),
        Some("monitor") if args.len() == 1 => return state::monitor(),
        Some("uninstall") if args.len() == 1 => {
            let dir = Path::new(DIR);
            uninstall(dir)
                .inspect_err(|err| state::append_log(dir, &format!("uninstall failed: {err:#}")))?
        }
        Some(
            "config" | "apply" | "confirm" | "cancel" | "register" | "forget" | "restore"
            | "prepare" | "resume" | "completed",
        ) => update(&args)?,
        _ => bail!("{USAGE}"),
    };
    println!("{data}");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        let message = error.to_string();
        let code = if !message.is_empty()
            && message
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'_' || c.is_ascii_digit())
        {
            message.as_str()
        } else {
            "operation_failed"
        };
        eprintln!("{}", json!({"code": code, "detail": format!("{error:#}")}));
        std::process::exit(1);
    }
}
