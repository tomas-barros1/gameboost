#![windows_subsystem = "windows"]

mod config;
mod sys;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use config::Config;
use windows::core::GUID;

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn state_file() -> PathBuf {
    config::data_dir("LOCALAPPDATA").join("state.txt")
}

fn wifi_flag() -> PathBuf {
    config::data_dir("LOCALAPPDATA").join("wifi.flag")
}

fn log(msg: &str) {
    let dir = config::data_dir("LOCALAPPDATA");
    let path = dir.join("gameboost.log");
    if fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = fs::rename(&path, dir.join("gameboost.log.1"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {}", sys::timestamp(), msg);
    }
}

struct Lists {
    games: HashSet<String>,
    background: HashSet<String>,
    bg_class: u32,
}

impl Lists {
    fn new(c: &Config) -> Self {
        let lower = |v: &Vec<String>| v.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>();
        Lists {
            games: lower(&c.games).into_iter().chain(lower(&c.extra_games).into_iter()).collect(),
            background: lower(&c.background).into_iter().chain(lower(&c.extra_background).into_iter()).collect(),
            bg_class: if c.background_priority.eq_ignore_ascii_case("idle") { sys::IDLE } else { sys::BELOW_NORMAL },
        }
    }
}

struct Throttled {
    name: String,
    orig_prio: u32,
    eco: bool,
    low_mem: bool,
}

struct Session {
    throttled: HashMap<u32, Throttled>, // pid -> estado aplicado
    boosted: HashMap<u32, (String, u32)>,
    prev_scheme: Option<GUID>,
    _wifi: Option<sys::WifiSession>,
    last_seen: Instant,
}

impl Session {
    fn start(cfg: &Config) -> Self {
        let mut prev_scheme = None;
        if cfg.high_performance_plan {
            if let Some(cur) = sys::active_scheme() {
                if cur != sys::HIGH_PERF && sys::set_scheme(&sys::HIGH_PERF) {
                    // persiste p/ restaurar mesmo se o processo for morto no meio do jogo
                    let _ = fs::write(state_file(), format!("{:032x}", cur.to_u128()));
                    prev_scheme = Some(cur);
                }
            }
        }
        let wifi = if cfg.wifi_media_mode { sys::WifiSession::start() } else { None };
        if wifi.is_some() {
            let _ = fs::write(wifi_flag(), "1"); // background scan desligado: marca p/ recuperar se crashar
        }
        log(&format!("jogo detectado (plano={}, wifi={})", prev_scheme.is_some(), wifi.is_some()));
        Session {
            throttled: HashMap::new(),
            boosted: HashMap::new(),
            prev_scheme,
            _wifi: wifi,
            last_seen: Instant::now(),
        }
    }

    fn apply(&mut self, cfg: &Config, l: &Lists, procs: &[sys::Proc]) {
        let me = std::process::id();
        for p in procs {
            if p.pid <= 4 || p.pid == me {
                continue;
            }
            if l.games.contains(&p.name) {
                if cfg.boost_game && !self.boosted.contains_key(&p.pid) {
                    if let Some(o) = sys::boost(p.pid, sys::ABOVE_NORMAL) {
                        self.boosted.insert(p.pid, (p.name.clone(), o));
                    }
                }
            } else if l.background.contains(&p.name) && !self.throttled.contains_key(&p.pid) {
                if let Some(o) = sys::throttle(p.pid, l.bg_class, cfg.eco_qos, cfg.low_memory_priority) {
                    self.throttled.insert(
                        p.pid,
                        Throttled {
                            name: p.name.clone(),
                            orig_prio: o,
                            eco: cfg.eco_qos,
                            low_mem: cfg.low_memory_priority,
                        },
                    );
                }
            }
        }
    }

    fn stop(mut self, procs: &[sys::Proc]) {
        let alive = |pid: u32, name: &str| procs.iter().any(|p| p.pid == pid && p.name == name); // evita PID reaproveitado
        for (pid, t) in self.throttled.drain() {
            if alive(pid, &t.name) {
                sys::restore(pid, t.orig_prio, t.eco, t.low_mem);
            }
        }
        for (pid, (name, orig)) in self.boosted.drain() {
            if alive(pid, &name) {
                sys::restore(pid, orig, false, false);
            }
        }
        if let Some(g) = self.prev_scheme.take() {
            // como o original: só restaura se o plano ainda é o High Performance
            // (respeita quem trocou de plano no meio do jogo)
            if sys::active_scheme().map_or(true, |c| c == sys::HIGH_PERF) {
                sys::set_scheme(&g);
            }
            let _ = fs::remove_file(state_file());
        }
        drop(self._wifi.take()); // desliga media streaming e religa o background scan
        let _ = fs::remove_file(wifi_flag());
        log("jogo encerrado, tudo restaurado");
    }
}

/// Se o programa foi morto durante um jogo, o plano de energia ficou em High Performance.
fn recover_after_crash() {
    if wifi_flag().exists() {
        sys::wifi_restore_scan();
        let _ = fs::remove_file(wifi_flag());
    }
    if let Ok(s) = fs::read_to_string(state_file()) {
        if let Ok(v) = u128::from_str_radix(s.trim(), 16) {
            sys::set_scheme(&GUID::from_u128(v));
            log("plano de energia restaurado após encerramento anormal");
        }
        let _ = fs::remove_file(state_file());
    }
}

fn autostart(on: bool) {
    let exe = std::env::current_exe().map(|p| format!("\"{}\"", p.display())).unwrap_or_default();
    let mut c = Command::new("reg");
    if on {
        c.args(["add", RUN_KEY, "/v", "GameBoost", "/t", "REG_SZ", "/d", &exe, "/f"]);
    } else {
        c.args(["delete", RUN_KEY, "/v", "GameBoost", "/f"]);
    }
    let ok = c.creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false); // CREATE_NO_WINDOW
    log(&format!("autostart {} -> {}", if on { "on" } else { "off" }, if ok { "ok" } else { "falhou" }));
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--install") => return autostart(true),
        Some("--uninstall") => return autostart(false),
        _ => {}
    }
    if sys::already_running() {
        return;
    }
    sys::lower_self();
    recover_after_crash(); // restaura o plano de energia se a execução anterior morreu no meio de um jogo

    // igual ao original: --no-adjust-power-profile não mexe no plano de energia
    let no_power = std::env::args().any(|a| a == "--no-adjust-power-profile");
    let load = || {
        let (mut c, warn) = config::load();
        if let Some(w) = warn {
            log(&w);
        }
        c.high_performance_plan &= !no_power;
        c
    };
    let mut cfg = load();
    let mut lists = Lists::new(&cfg);
    let mut cfg_time = config::mtime();
    let mut session: Option<Session> = None;
    log("iniciado");

    loop {
        if config::mtime() != cfg_time {
            cfg_time = config::mtime();
            cfg = load();
            lists = Lists::new(&cfg);
            log("configuração recarregada");
        }

        let procs = sys::snapshot();
        let game_up = procs.iter().any(|p| lists.games.contains(&p.name));

        if game_up {
            if session.is_none() {
                session = Some(Session::start(&cfg));
            }
            if let Some(s) = session.as_mut() {
                s.last_seen = Instant::now();
                s.apply(&cfg, &lists, &procs);
            }
        } else if session.as_ref().is_some_and(|s| s.last_seen.elapsed() > Duration::from_secs(cfg.exit_grace_secs)) {
            session.take().unwrap().stop(&procs);
        }

        let ms = if session.is_some() { cfg.active_poll_interval_ms } else { cfg.poll_interval_ms };
        std::thread::sleep(Duration::from_millis(ms.max(500)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_merge_and_lowercase() {
        let (mut cfg, _) = config::parse_merged(None);
        cfg.games = vec!["GameA.EXE".into()];
        cfg.extra_games = vec!["GameB.exe".into()];
        cfg.background = vec!["BgA.exe".into()];
        cfg.extra_background = vec!["BgB.EXE".into()];
        cfg.background_priority = "below_normal".into();

        let lists = Lists::new(&cfg);
        assert!(lists.games.contains("gamea.exe"));
        assert!(lists.games.contains("gameb.exe"));
        assert!(lists.background.contains("bga.exe"));
        assert!(lists.background.contains("bgb.exe"));
        assert_eq!(lists.bg_class, sys::BELOW_NORMAL);
    }

    #[test]
    fn lists_idle_priority_case_insensitive() {
        let (mut cfg, _) = config::parse_merged(None);
        cfg.background_priority = "IDLE".into();
        let lists = Lists::new(&cfg);
        assert_eq!(lists.bg_class, sys::IDLE);
    }
}
