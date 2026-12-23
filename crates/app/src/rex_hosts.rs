//! Import only explicit SSH aliases from Rex home. Never import arbitrary URLs.
use flex_engine::Engine;
use serde_json::Value;
use shrew_core::Endpoint;
use std::{collections::HashSet, process::Command};

fn profiles(list: &Value, computer: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for entry in list["hosts"].as_array().into_iter().flatten() {
        let host = &entry["host"];
        let Some(name) = host["label"].as_str() else {
            continue;
        };
        let address = format!("ssh://{name}");
        if entry["held"] == true
            || host["endpoints"][0] != address
            || !matches!(Endpoint::parse(&address), Ok(Endpoint::Ssh(_)))
            || !seen.insert(name.to_ascii_lowercase())
        {
            continue;
        }
        let address = if cfg!(windows) && name.eq_ignore_ascii_case(computer) {
            "rex-local://".to_owned()
        } else {
            address
        };
        result.push((name.to_owned(), address));
    }
    result
}

pub fn import(engine: &Engine) -> Result<(), String> {
    let mut cmd = Command::new("rex");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .args(["--autostart=false", "--timeout", "6s", "hosts", "--json"])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("rex hosts: {e}"))?;
    if !out.status.success() {
        return Err("Could not read Rex home. Check rex hosts --json.".into());
    }
    let list: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let machine = std::env::var("COMPUTERNAME").unwrap_or_default();
    let saved = engine.state();
    for (name, address) in profiles(&list, &machine) {
        if saved
            .servers
            .iter()
            .any(|s| s.address.eq_ignore_ascii_case(&address) || s.name.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        engine
            .add_server(&name, &address)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_only_matching_unique_ssh_entries() {
        let list = serde_json::json!({"hosts":[
            {"host":{"label":"office","endpoints":["ssh://office"]}},
            {"host":{"label":"office","endpoints":["ssh://office"]}},
            {"host":{"label":"other","endpoints":["ssh://office"]}},
            {"host":{"label":"blocked","endpoints":["ssh://blocked"]},"held":true},
            {"host":{"label":"-option","endpoints":["ssh://-option"]}},
            {"host":{"label":"local","endpoints":["ssh://local"]}}
        ]});
        let p = profiles(&list, "LOCAL");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].1, "ssh://office");
        assert_eq!(
            p[1].1,
            if cfg!(windows) {
                "rex-local://"
            } else {
                "ssh://local"
            }
        );
    }
}
