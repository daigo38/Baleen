use crate::Failure;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use strata_core::{home, new_uuid, parent};
use strata_platform::{atomic_write_private, current_uid, realpath, FileIdentity};

enum Problem {
    Ownership,
    InvalidSource,
    InvalidData,
    Conflict,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Problem::Ownership => "ownership",
            Problem::InvalidSource => "invalidSource",
            Problem::InvalidData => "invalidData",
            Problem::Conflict => "conflict",
        })
    }
}

fn exists(path: &str) -> bool {
    FileIdentity::from_path(path).is_some()
}

fn owned(path: &str, directory: bool) -> Result<(), Problem> {
    let identity = FileIdentity::from_path(path).ok_or(Problem::Ownership)?;
    if identity.uid != current_uid() || identity.is_link {
        return Err(Problem::Ownership);
    }
    if directory {
        if !identity.is_dir {
            return Err(Problem::Ownership);
        }
    } else if !identity.is_regular {
        return Err(Problem::Ownership);
    }
    Ok(())
}

fn set_private_directory(path: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut result = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Vec::new();
        };
        result.push(text.to_string());
    }
    result
}

fn migrate_into(source: &str, tmp: &str) -> Result<(), Problem> {
    let mut settings = serde_json::Map::new();
    let mut roots: Vec<String> = Vec::new();
    for key in ["settings", "scan", "usage", "history", "rules", "limits", "samples"] {
        let url = format!("{source}/{key}.json");
        if !exists(&url) {
            continue;
        }
        owned(&url, false)?;
        let data = fs::read(&url).map_err(|_| Problem::InvalidData)?;
        let json: Value = serde_json::from_slice(&data).map_err(|_| Problem::InvalidData)?;
        if key == "settings" {
            let Value::Object(object) = json else {
                return Err(Problem::InvalidData);
            };
            settings = object;
        } else {
            if key == "scan" {
                if let Value::Object(scan) = &json {
                    roots = string_array(scan.get("roots"));
                    roots.extend(string_array(scan.get("unavailable")));
                }
            }
            let destination = format!("{tmp}/{key}.json");
            atomic_write_private(&destination, &data).map_err(|_| Problem::InvalidData)?;
        }
    }

    let old_external = settings
        .remove("externalDev")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let mut folders = string_array(settings.get("folders"));
    if old_external {
        for path in &roots {
            if path.starts_with("/Volumes/") && !folders.contains(path) {
                folders.push(path.clone());
            }
        }
    }

    let user_home = home();
    let mut development = BTreeSet::new();
    for path in &roots {
        let trimmed = path.trim_end_matches('/');
        let Some(name) = trimmed.rsplit('/').next() else {
            continue;
        };
        if parent(trimmed) == user_home
            && !name.is_empty()
            && !name.starts_with('.')
            && name != "Applications"
            && !folders.contains(path)
        {
            development.insert(path.clone());
        }
    }
    if !settings.contains_key("automaticSelection") && !development.is_empty() {
        settings.insert(
            "automaticSelection".to_string(),
            Value::Array(development.into_iter().map(Value::String).collect()),
        );
    }
    if !settings.is_empty() {
        // A v1 installation might have a cache and no settings file. Keep the user's previously scanned roots.
        settings.insert(
            "folders".to_string(),
            Value::Array(folders.into_iter().map(Value::String).collect()),
        );
        let defaults = [
            ("ignore", serde_json::json!([])),
            ("guardHistory", serde_json::json!(true)),
            ("interval", serde_json::json!(60)),
            ("age", serde_json::json!(30)),
            ("notify", serde_json::json!(false)),
            ("menu", serde_json::json!(false)),
        ];
        for (key, value) in defaults {
            settings
                .entry(key.to_string())
                .or_insert(value);
        }
        let data = serde_json::to_vec(&Value::Object(settings)).map_err(|_| Problem::InvalidData)?;
        atomic_write_private(&format!("{tmp}/settings.json"), &data)
            .map_err(|_| Problem::InvalidData)?;
    }
    Ok(())
}

fn migrate(source: &str, root: &str, state: &str) -> Result<(), Problem> {
    let tmp = format!("{root}/.migrate-{}", new_uuid());
    fs::create_dir(&tmp).map_err(|_| Problem::InvalidSource)?;
    set_private_directory(&tmp);
    if let Err(problem) = migrate_into(source, &tmp) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(problem);
    }
    if fs::rename(&tmp, state).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(Problem::InvalidSource);
    }
    Ok(())
}

fn setup(checkout: &str, root: &str) -> Result<(), Problem> {
    owned(checkout, true)?;
    owned(&format!("{checkout}/Cargo.toml"), false)?;
    if checkout == "/" {
        return Err(Problem::InvalidSource);
    }
    if !exists(root) {
        fs::create_dir_all(root).map_err(|_| Problem::InvalidSource)?;
        set_private_directory(root);
    }
    owned(root, true)?;
    let state = format!("{root}/state");
    let checkout_file = format!("{root}/checkout.txt");
    let mut register = !exists(&checkout_file);
    let had_checkout_file = !register;
    if !register {
        owned(&checkout_file, false)?;
        let previous = fs::read_to_string(&checkout_file).map_err(|_| Problem::InvalidSource)?;
        if previous != checkout {
            // A moved checkout may register its new location. Never take over a live checkout.
            if !previous.starts_with('/') || previous.as_bytes().contains(&0) {
                return Err(Problem::Conflict);
            }
            match fs::symlink_metadata(&previous) {
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                _ => return Err(Problem::Conflict),
            }
            register = true;
        }
    }
    let source = format!("{checkout}/state");
    if exists(&state) {
        owned(&state, true)?;
        if exists(&source) && !had_checkout_file {
            return Err(Problem::Conflict);
        }
    } else if exists(&source) {
        owned(&source, true)?;
        migrate(&source, root, &state)?;
    }
    if register {
        atomic_write_private(&checkout_file, checkout.as_bytes())
            .map_err(|_| Problem::InvalidSource)?;
    }
    Ok(())
}

fn checkout() -> Result<String, Problem> {
    let current = std::env::current_dir().map_err(|_| Problem::InvalidSource)?;
    let current = current.to_string_lossy().into_owned();
    Ok(realpath(&current).unwrap_or(current))
}

pub fn run(args: &[String]) -> Result<(), Failure> {
    let outcome = (|| -> Result<(), Problem> {
        if args.is_empty() {
            let checkout = checkout()?;
            let root = format!("{}/Library/Application Support/Strata", home());
            setup(&checkout, &root)
        } else if args.len() == 2 && args[0] == "--fixture" {
            let checkout = checkout()?;
            let destination = crate::standardize_path(&args[1]);
            if !destination.starts_with(&format!("{checkout}/.build/")) {
                Err(Problem::InvalidSource)
            } else {
                setup(&checkout, &destination)
            }
        } else {
            Err(Problem::InvalidSource)
        }
    })();
    outcome.map_err(|problem| {
        Failure::new(format!(
            "Strata could not initialize the local installation. Existing data was preserved ({problem})."
        ))
    })
}
