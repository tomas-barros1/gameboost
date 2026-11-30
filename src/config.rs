use serde::Deserialize;
use std::{fs, path::PathBuf, time::SystemTime};

const DEFAULT: &str = include_str!("../default_config.toml");

#[derive(Deserialize, Clone)]
pub struct Config {
    pub poll_interval_ms: u64,
    pub active_poll_interval_ms: u64,
    pub exit_grace_secs: u64,
    pub min_game_secs: u64,
    pub high_performance_plan: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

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
