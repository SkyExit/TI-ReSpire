use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use directories::BaseDirs;
use ti_library::{AppData, Expected, fingerprint};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, value};

const SERVER: &str = "ti-respire";
const APP_DATA_ENV: &str = "TI_RESPIRE_HOME";
const CLI_NAME: &str = if cfg!(windows) {
    "ti-respire-cli.exe"
} else {
    "ti-respire-cli"
};

#[derive(Default)]
pub enum Status {
    #[default]
    Idle,
    Installing,
    Installed,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    Startup,
    Requested,
}

fn installed_cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let cli = exe.with_file_name(CLI_NAME);
    cli.is_file().then_some(cli)
}

fn app_data_path(data: &AppData) -> Result<String> {
    let path = std::path::absolute(data.path())?;
    path.to_str()
        .context("Der App-Datenpfad ist kein UTF-8-Pfad")?;
    Ok(crate::editor::display_path(&path))
}

pub fn json_config(data: Option<&AppData>) -> String {
    let command = installed_cli().map_or_else(
        || CLI_NAME.to_owned(),
        |path| crate::editor::display_path(&path),
    );
    let mut server = serde_json::json!({ "command": command, "args": ["mcp"] });
    if let Some(path) = data.and_then(|data| app_data_path(data).ok()) {
        server["env"] = serde_json::json!({ APP_DATA_ENV: path });
    }
    serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": { SERVER: server } }))
        .expect("MCP configuration contains only strings and arrays")
}

pub fn install_for_codex(data: &AppData, setup: Setup) -> Result<bool> {
    let config_dir = if let Some(path) = std::env::var_os("CODEX_HOME").filter(|p| !p.is_empty()) {
        PathBuf::from(path)
    } else {
        BaseDirs::new()
            .context("Das Benutzerverzeichnis ist nicht verfügbar")?
            .home_dir()
            .join(".codex")
    };
    if setup == Setup::Startup && !config_dir.try_exists()? {
        return Ok(false);
    }
    let cli = installed_cli().context("Die TI-ReSpire-CLI fehlt neben der Desktop-App")?;
    cli.to_str().context("Der CLI-Pfad ist kein UTF-8-Pfad")?;
    let config = config_dir.join("config.toml");
    configure_server(
        &config,
        &crate::editor::display_path(&cli),
        &app_data_path(data)?,
        setup,
    )
    .with_context(|| format!("Codex-Einrichtung in {}", config.display()))
}

fn configure_server(path: &Path, command: &str, data_dir: &str, setup: Setup) -> Result<bool> {
    let (path, original, expected) = match fs::canonicalize(path) {
        Ok(existing) => {
            let bytes = ti_library::read(&existing)?;
            let expected = Expected::Content(fingerprint(&bytes));
            (existing, String::from_utf8(bytes)?, expected)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (path.to_path_buf(), String::new(), Expected::Missing)
        }
        Err(error) => return Err(error.into()),
    };
    let mut config = original
        .parse::<DocumentMut>()
        .map_err(|error| anyhow::anyhow!("Ungültige Codex-Konfiguration ({})", error.message()))?;
    let servers = table(config.as_table_mut(), "mcp_servers")?;
    if setup == Setup::Startup && servers.contains_key(SERVER) {
        return Ok(false);
    }
    let server = table(servers, SERVER)?;
    if server.contains_key("url") {
        bail!("Unter '{SERVER}' ist bereits ein HTTP-Server konfiguriert");
    }
    let mut args = Array::new();
    args.push("mcp");
    server.insert("command", value(command));
    server.insert("args", value(args));
    if server.get("enabled").and_then(Item::as_bool) == Some(false) {
        server.insert("enabled", value(true));
    }
    table(server, "env")?.insert(APP_DATA_ENV, value(data_dir));
    let updated = config.to_string();
    if expected == Expected::Missing || updated != original {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        ti_library::save(&path, updated.as_bytes(), expected)?;
    }
    Ok(true)
}

fn table<'a>(parent: &'a mut dyn TableLike, key: &str) -> Result<&'a mut dyn TableLike> {
    if !parent.contains_key(key) {
        parent.insert(key, Item::Table(Table::new()));
    }
    parent
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .with_context(|| format!("'{key}' muss eine TOML-Tabelle sein"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install_config(path: &Path, command: &str, data_dir: &str) -> Result<bool> {
        configure_server(path, command, data_dir, Setup::Requested)
    }

    #[test]
    fn startup_adds_the_server_once_and_preserves_a_disabled_entry() -> Result<()> {
        let home = tempfile::tempdir()?;
        let config = home.path().join("config.toml");
        fs::write(&config, "model = \"example\"\n")?;
        let command = "/usr/bin/ti-respire-cli";
        assert!(configure_server(
            &config,
            command,
            "/data/TI-ReSpire",
            Setup::Startup
        )?);
        let first = fs::read_to_string(&config)?;
        assert!(!configure_server(
            &config,
            "/other/cli",
            "/other/data",
            Setup::Startup
        )?);
        assert_eq!(fs::read_to_string(&config)?, first);

        let disabled = "[mcp_servers.ti-respire]\nenabled = false\ncommand = \"custom-cli\"\n";
        fs::write(&config, disabled)?;
        assert!(!configure_server(
            &config,
            command,
            "/data/TI-ReSpire",
            Setup::Startup
        )?);
        assert_eq!(fs::read_to_string(&config)?, disabled);
        Ok(())
    }

    #[test]
    fn fresh_codex_install_matches_the_desktop_and_is_idempotent() -> Result<()> {
        let home = tempfile::tempdir()?;
        let config = home.path().join(".codex").join("config.toml");
        let command = r"C:\Program Files\TI-ReSpire\ti-respire-cli.exe";
        let data = r"C:\Users\Stéphanie\AppData\Local\TI-ReSpire";
        install_config(&config, command, data)?;
        let first = fs::read_to_string(&config)?;
        let settings = first.parse::<DocumentMut>()?;
        let server = &settings["mcp_servers"][SERVER];
        assert_eq!(server["command"].as_str(), Some(command));
        assert_eq!(
            server["args"].as_array().unwrap().get(0).unwrap().as_str(),
            Some("mcp")
        );
        assert_eq!(server["env"][APP_DATA_ENV].as_str(), Some(data));
        install_config(&config, command, data)?;
        assert_eq!(fs::read_to_string(&config)?, first);
        Ok(())
    }

    #[test]
    fn upgrades_existing_server_and_preserves_other_settings() -> Result<()> {
        let home = tempfile::tempdir()?;
        let config = home.path().join("config.toml");
        fs::write(
            &config,
            r#"# User settings
model = "example"

[mcp_servers.other]
url = "https://example.com/mcp"

[mcp_servers.ti-respire]
command = "/previous/ti-respire-cli"
args = ["wrong"]
enabled = false
startup_timeout_sec = 10
env = { EXAMPLE = "value" }
"#,
        )?;
        install_config(&config, "/usr/bin/ti-respire-cli", "/data/TI-ReSpire")?;
        let text = fs::read_to_string(&config)?;
        let settings = text.parse::<DocumentMut>()?;
        let servers = &settings["mcp_servers"];
        assert!(text.starts_with("# User settings"));
        assert_eq!(settings["model"].as_str(), Some("example"));
        assert_eq!(
            servers["other"]["url"].as_str(),
            Some("https://example.com/mcp")
        );
        assert_eq!(
            servers[SERVER]["command"].as_str(),
            Some("/usr/bin/ti-respire-cli")
        );
        assert_eq!(servers[SERVER]["enabled"].as_bool(), Some(true));
        assert_eq!(
            servers[SERVER]["startup_timeout_sec"].as_integer(),
            Some(10)
        );
        assert_eq!(servers[SERVER]["env"]["EXAMPLE"].as_str(), Some("value"));
        assert_eq!(
            servers[SERVER]["env"][APP_DATA_ENV].as_str(),
            Some("/data/TI-ReSpire")
        );
        Ok(())
    }

    #[test]
    fn avoids_overwriting_malformed_configs_or_a_conflicting_http_server() -> Result<()> {
        let home = tempfile::tempdir()?;
        let config = home.path().join("config.toml");
        for original in [
            "model = [",
            "mcp_servers = 1",
            "[mcp_servers.ti-respire]\nurl = \"https://example.com/mcp\"\n",
        ] {
            fs::write(&config, original)?;
            assert!(install_config(&config, "/bin/ti-respire-cli", "/data/ti-respire").is_err());
            assert_eq!(fs::read_to_string(&config)?, original);
        }
        Ok(())
    }

    #[test]
    fn copied_configuration_uses_the_desktop_data_dir() -> Result<()> {
        let home = tempfile::tempdir()?;
        let data = AppData::open(home.path().to_path_buf())?;
        let config: serde_json::Value = serde_json::from_str(&json_config(Some(&data)))?;
        let server = &config["mcpServers"][SERVER];
        assert_eq!(server["args"], serde_json::json!(["mcp"]));
        assert_eq!(server["env"][APP_DATA_ENV], app_data_path(&data)?);
        Ok(())
    }

    #[test]
    fn adds_a_server_to_an_inline_table() -> Result<()> {
        let home = tempfile::tempdir()?;
        let config = home.path().join("config.toml");
        fs::write(
            &config,
            r#"mcp_servers = { other = { command = "other" } }"#,
        )?;
        install_config(&config, "/bin/ti-respire-cli", "/data/TI-ReSpire")?;
        let settings = fs::read_to_string(&config)?.parse::<DocumentMut>()?;
        let servers = &settings["mcp_servers"];
        assert_eq!(servers["other"]["command"].as_str(), Some("other"));
        assert_eq!(
            servers[SERVER]["env"][APP_DATA_ENV].as_str(),
            Some("/data/TI-ReSpire")
        );
        Ok(())
    }
}
