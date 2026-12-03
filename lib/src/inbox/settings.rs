//! A source's settings: the keys of its `[inbox.sources.<name>]` table, as
//! the JSON it reads from `HAL_INBOX_SETTINGS`.
//!
//! A value is written as it is, or read when the source runs, so a token
//! need not sit in `config.toml`:
//!
//! ```toml
//! token = { env = "BITBUCKET_TOKEN" }
//! token = { keychain = "bitbucket" }                  # the keychain item's service
//! token = { keychain = "bitbucket", account = "me" }  # … and its account
//! ```
//!
//! The keychain is macOS's (`security`) or the Secret Service on Linux
//! (`secret-tool`). A table with any other keys is a table of settings.

use serde_json::Value;
#[cfg(unix)]
use std::process::Command;

/// `settings` as JSON, every secret in it read.
pub fn resolved(settings: &toml::Table) -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    for (key, value) in settings {
        let value = json(value).map_err(|e| format!("{key}: {e}"))?;
        out.insert(key.clone(), value);
    }
    Ok(Value::Object(out))
}

fn json(value: &toml::Value) -> Result<Value, String> {
    if let Some(secret) = Secret::written_as(value) {
        return secret.read().map(Value::String);
    }
    Ok(match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(n) => Value::from(*n),
        toml::Value::Float(f) => Value::from(*f),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(items) => {
            Value::Array(items.iter().map(json).collect::<Result<_, _>>()?)
        }
        toml::Value::Table(table) => resolved(table)?,
    })
}

/// A value read when the source runs, not written in the config.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Secret {
    Env(String),
    Keychain {
        service: String,
        account: Option<String>,
    },
}

impl Secret {
    /// The secret `value` stands for, if it is written as one.
    fn written_as(value: &toml::Value) -> Option<Secret> {
        let table = value.as_table()?;
        let text = |key: &str| table.get(key).and_then(toml::Value::as_str);
        let keys: Vec<&str> = table.keys().map(String::as_str).collect();
        match keys.as_slice() {
            ["env"] => Some(Secret::Env(text("env")?.to_string())),
            ["keychain"] => Some(Secret::Keychain {
                service: text("keychain")?.to_string(),
                account: None,
            }),
            ["account", "keychain"] => Some(Secret::Keychain {
                service: text("keychain")?.to_string(),
                account: Some(text("account")?.to_string()),
            }),
            _ => None,
        }
    }

    fn read(&self) -> Result<String, String> {
        match self {
            Secret::Env(name) => std::env::var(name)
                .ok()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("${name} is not set")),
            Secret::Keychain { service, account } => {
                let found = keychain(service, account.as_deref());
                let named = match account {
                    Some(account) => format!("{service} ({account})"),
                    None => service.clone(),
                };
                found.ok_or_else(|| format!("no keychain item {named}"))
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn keychain(service: &str, account: Option<&str>) -> Option<String> {
    let mut cmd = Command::new("security");
    cmd.args(["find-generic-password", "-s", service, "-w"]);
    if let Some(account) = account {
        cmd.args(["-a", account]);
    }
    stdout(cmd)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn keychain(service: &str, account: Option<&str>) -> Option<String> {
    let mut cmd = Command::new("secret-tool");
    cmd.args(["lookup", "service", service]);
    if let Some(account) = account {
        cmd.args(["account", account]);
    }
    stdout(cmd)
}

#[cfg(windows)]
fn keychain(_service: &str, _account: Option<&str>) -> Option<String> {
    None
}

#[cfg(unix)]
fn stdout(mut cmd: Command) -> Option<String> {
    let out = cmd.stdin(std::process::Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(src: &str) -> toml::Table {
        src.parse().unwrap()
    }

    #[test]
    fn written_values_pass_through_nested_tables_and_lists() {
        let json = resolved(&settings(
            "url = \"https://x\"\nlimit = 3\n[agent]\nname = \"Claude\"\nmarks = [\"a\", \"b\"]",
        ))
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"url": "https://x", "limit": 3,
                               "agent": {"name": "Claude", "marks": ["a", "b"]}})
        );
    }

    #[test]
    fn a_secret_from_the_environment_is_read_and_a_missing_one_named() {
        std::env::set_var("HAL_TEST_INBOX_TOKEN", "s3cret");
        let json = resolved(&settings("token = { env = \"HAL_TEST_INBOX_TOKEN\" }")).unwrap();
        assert_eq!(json["token"], "s3cret");

        let missing = resolved(&settings("token = { env = \"HAL_TEST_INBOX_NONE\" }"));
        assert_eq!(
            missing.unwrap_err(),
            "token: $HAL_TEST_INBOX_NONE is not set"
        );
    }

    #[test]
    fn only_the_secret_shapes_are_secrets() {
        let parse = |src: &str| Secret::written_as(&settings(src)["v"]);
        assert_eq!(
            parse("v = { keychain = \"svc\", account = \"me\" }"),
            Some(Secret::Keychain {
                service: "svc".into(),
                account: Some("me".into())
            })
        );
        assert_eq!(parse("v = { env = \"X\", other = 1 }"), None);
        assert_eq!(parse("v = { account = \"me\" }"), None);
    }

    #[test]
    fn a_missing_keychain_item_is_named() {
        let missing = resolved(&settings(
            "token = { keychain = \"hal-test-no-such-item\", account = \"nobody\" }",
        ));
        assert_eq!(
            missing.unwrap_err(),
            "token: no keychain item hal-test-no-such-item (nobody)"
        );
    }
}
