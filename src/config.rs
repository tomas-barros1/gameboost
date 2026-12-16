use serde::Deserialize;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use toml_edit::{value, Array, DocumentMut};

const DEFAULT: &str = include_str!("../default_config.toml");

#[derive(Deserialize, Clone)]
pub struct Config {
    pub poll_interval_ms: u64,
    pub active_poll_interval_ms: u64,
    pub exit_grace_secs: u64,
    pub min_game_secs: u64,
    pub high_performance_plan: bool,
    #[serde(default)]
    pub power_plan_guid: Option<String>,
    pub wifi_media_mode: bool,
    pub eco_qos: bool,
    pub low_memory_priority: bool,
    pub background_priority: String,
    pub boost_game: bool,
    #[serde(default)]
    pub games: Vec<String>,
    #[serde(default)]
    pub background: Vec<String>,
    #[serde(default)]
    pub extra_games: Vec<String>,
    #[serde(default)]
    pub extra_background: Vec<String>,
}

pub fn data_dir(var: &str) -> PathBuf {
    let base = std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join("gameboost");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn config_path() -> PathBuf {
    data_dir("APPDATA").join("config.toml")
}

pub fn mtime() -> Option<SystemTime> {
    fs::metadata(config_path()).and_then(|m| m.modified()).ok()
}

/// Mescla um TOML de usuário sobre o padrão embutido, retornando um aviso se o arquivo for inválido.
pub fn parse_merged(user_toml: Option<&str>) -> (Config, Option<String>) {
    let mut base: toml::Table = DEFAULT.parse().expect("default_config.toml inválido");
    let mut warn = None;
    if let Some(s) = user_toml {
        match s.parse::<toml::Table>() {
            Ok(user) => {
                for (k, v) in user {
                    base.insert(k, v);
                }
            }
            Err(e) => {
                warn = Some(format!("config.toml inválido ({e}); usando padrão"));
            }
        }
    }
    match base.try_into() {
        Ok(cfg) => (cfg, warn),
        Err(e) => {
            (
                toml::from_str(DEFAULT).expect("default_config.toml inválido"),
                Some(warn.unwrap_or_else(|| {
                    format!("config.toml com campo inválido ({e}); usando padrão")
                })),
            )
        }
    }
}

pub fn load() -> (Config, Option<String>) {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(s) => parse_merged(Some(&s)),
        Err(_) => {
            let _ = fs::write(&path, DEFAULT); // primeira execução: cria o arquivo editável
            parse_merged(None)
        }
    }
}

fn with_extra_game(source: &str, executable: &Path) -> io::Result<Option<String>> {
    let name = executable
        .file_name()
        .filter(|_| {
            executable
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a game executable (.exe)",
            )
        })?
        .to_string_lossy()
        .to_lowercase();

    let (config, warning) = parse_merged(Some(source));
    if let Some(warning) = warning {
        return Err(io::Error::new(io::ErrorKind::InvalidData, warning));
    }
    if config
        .games
        .iter()
        .chain(&config.extra_games)
        .any(|entry| entry.to_lowercase() == name)
    {
        return Ok(None);
    }

    let mut doc = source.parse::<DocumentMut>().map_err(io::Error::other)?;
    let games = doc.entry("extra_games").or_insert(value(Array::new()));
    games
        .as_array_mut()
        .expect("validated extra_games array")
        .push(name);
    Ok(Some(doc.to_string()))
}

pub fn add_game(executable: &Path) -> io::Result<bool> {
    let path = config_path();
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => DEFAULT.to_owned(),
        Err(error) => return Err(error),
    };
    let Some(updated) = with_extra_game(&source, executable)? else {
        return Ok(false);
    };

    let temporary = path.with_extension(format!("toml.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(updated.as_bytes());
    drop(file);
    let saved = written.and_then(|()| fs::rename(&temporary, &path));
    if let Err(error) = saved {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_game_keeps_comments_and_only_saves_executable_name() {
        let source = "# My config\npoll_interval_ms = 9000\nextra_games = [\"old.exe\"] # keep\n";
        let updated = with_extra_game(source, Path::new(r"C:\Games\My Game.EXE"))
            .unwrap()
            .unwrap();
        assert!(updated.contains("# My config"));
        assert!(updated.contains("# keep"));
        let (config, warning) = parse_merged(Some(&updated));
        assert!(warning.is_none());
        assert_eq!(config.poll_interval_ms, 9000);
        assert_eq!(config.extra_games, ["old.exe", "my game.exe"]);
    }

    #[test]
    fn add_game_avoids_duplicates_and_rejects_invalid_input() {
        assert_eq!(with_extra_game("", Path::new("CS2.EXE")).unwrap(), None);
        assert_eq!(
            with_extra_game("extra_games = [\"MyGame.EXE\"]", Path::new("mygame.exe")).unwrap(),
            None
        );
        assert!(with_extra_game("extra_games = [1]", Path::new("new.exe")).is_err());
        assert!(with_extra_game("", Path::new("not-a-game.txt")).is_err());
        let updated = with_extra_game("", Path::new("new.exe")).unwrap().unwrap();
        assert_eq!(parse_merged(Some(&updated)).0.extra_games, ["new.exe"]);
    }

    #[test]
    fn default_config_is_valid_and_has_no_steam_in_games() {
        let (cfg, warn) = parse_merged(None);
        assert!(warn.is_none());
        assert!(!cfg
            .games
            .iter()
            .any(|g| g.eq_ignore_ascii_case("steam.exe")));
        assert!(cfg
            .background
            .iter()
            .any(|b| b.eq_ignore_ascii_case("steam.exe")));
        assert!(cfg.extra_background.is_empty());
    }

    #[test]
    fn extra_lists_preserve_default_lists() {
        let user = r#"
            extra_games = ["mygame.exe"]
            extra_background = ["discord.exe"]
        "#;
        let (cfg, warn) = parse_merged(Some(user));
        assert!(warn.is_none());
        assert!(cfg.games.iter().any(|g| g == "cs2.exe"));
        assert!(cfg.background.iter().any(|b| b == "chrome.exe"));
        assert_eq!(cfg.extra_games, vec!["mygame.exe"]);
        assert_eq!(cfg.extra_background, vec!["discord.exe"]);
    }

    #[test]
    fn invalid_toml_falls_back_with_warning() {
        let (cfg, warn) = parse_merged(Some("poll_interval_ms = [unclosed"));
        assert!(warn.is_some());
        assert_eq!(cfg.poll_interval_ms, 5000);
    }

    #[test]
    fn wrong_field_type_falls_back_with_warning() {
        let (cfg, warn) = parse_merged(Some("poll_interval_ms = \"not_a_number\""));
        assert!(warn.is_some());
        assert_eq!(cfg.poll_interval_ms, 5000);
    }

    #[test]
    fn games_and_background_do_not_overlap_and_exclude_launchers() {
        let (cfg, _) = parse_merged(None);
        for g in &cfg.games {
            assert_eq!(
                g,
                &g.to_lowercase(),
                "game exe deve estar em minúsculas: {g}"
            );
            assert!(
                !cfg.background.iter().any(|b| b.eq_ignore_ascii_case(g)),
                "{g} está em games e background ao mesmo tempo"
            );
        }
        assert!(!cfg
            .games
            .iter()
            .any(|g| g.eq_ignore_ascii_case("leagueclient.exe")));
        assert!(!cfg
            .games
            .iter()
            .any(|g| g.eq_ignore_ascii_case("valorant.exe")));
    }

    #[test]
    fn min_game_secs_default_and_override() {
        let (cfg, warn) = parse_merged(None);
        assert!(warn.is_none());
        assert_eq!(cfg.min_game_secs, 5);

        let (cfg, warn) = parse_merged(Some("min_game_secs = 0"));
        assert!(warn.is_none());
        assert_eq!(cfg.min_game_secs, 0);
    }
}
