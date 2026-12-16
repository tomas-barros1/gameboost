#![windows_subsystem = "windows"]

mod config;
mod sys;
mod tray;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use config::Config;
use windows::core::{w, GUID, HSTRING};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GENERIC_WRITE, HANDLE,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, WriteConsoleW, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_ANY};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

const HELP_PT: &str = "GameBoost — monitor de jogos para Windows\n\
\n\
Uso: gameboost.exe [opção]\n\
\n\
Opções:\n\
  -h, --help, help               Mostra esta ajuda\n\
      --install                  Inicia com o Windows\n\
      --uninstall                Remove a inicialização com o Windows\n\
      --no-adjust-power-profile Não altera o plano de energia nesta execução\n";
const HELP_EN: &str = "GameBoost — Windows game monitor\n\
\n\
Usage: gameboost.exe [option]\n\
\n\
Options:\n\
  -h, --help, help               Shows this help\n\
      --install                  Start with Windows\n\
      --uninstall                Remove startup with Windows\n\
      --no-adjust-power-profile Do not change the power plan for this run\n";

fn is_portuguese() -> bool {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| {
            !value.is_empty()
                && !value.eq_ignore_ascii_case("C")
                && !value.eq_ignore_ascii_case("POSIX")
                && !value.to_ascii_lowercase().starts_with("c.")
        });
    if let Some(locale) = locale {
        return locale.to_ascii_lowercase().starts_with("pt");
    }
    (unsafe { GetUserDefaultUILanguage() } & 0x03ff) == 0x16
}

fn help_text() -> &'static str {
    if is_portuguese() {
        HELP_PT
    } else {
        HELP_EN
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CliAction {
    Run { no_power: bool },
    Install,
    Uninstall,
    Help,
    Invalid(CliError),
}

#[derive(Debug, PartialEq, Eq)]
enum CliError {
    Unknown(String),
    ConflictingActions,
    PowerOptionMisuse,
}

impl CliError {
    fn message(&self, portuguese: bool) -> String {
        match (self, portuguese) {
            (Self::Unknown(arg), true) => format!("argumento desconhecido: {arg}"),
            (Self::Unknown(arg), false) => format!("unknown argument: {arg}"),
            (Self::ConflictingActions, true) => {
                "--install e --uninstall não podem ser usados juntos".into()
            }
            (Self::ConflictingActions, false) => {
                "--install and --uninstall cannot be used together".into()
            }
            (Self::PowerOptionMisuse, true) => {
                "--no-adjust-power-profile só pode ser usado ao iniciar o monitor".into()
            }
            (Self::PowerOptionMisuse, false) => {
                "--no-adjust-power-profile can only be used when starting the monitor".into()
            }
        }
    }
}

fn parse_args(args: impl IntoIterator<Item = String>) -> CliAction {
    let (mut install, mut uninstall, mut no_power) = (false, false, false);
    let mut unknown: Option<String> = None;

    for arg in args {
        match arg.as_str() {
            "-h" | "--help" | "help" => return CliAction::Help,
            "--install" => install = true,
            "--uninstall" => uninstall = true,
            "--no-adjust-power-profile" => no_power = true,
            _ => {
                unknown.get_or_insert(arg);
            }
        }
    }

    // o resultado não depende da ordem dos argumentos
    if let Some(arg) = unknown {
        return CliAction::Invalid(CliError::Unknown(arg));
    }
    match (install, uninstall) {
        (true, true) => CliAction::Invalid(CliError::ConflictingActions),
        (true, false) | (false, true) if no_power => {
            CliAction::Invalid(CliError::PowerOptionMisuse)
        }
        (true, false) => CliAction::Install,
        (false, true) => CliAction::Uninstall,
        (false, false) => CliAction::Run { no_power },
    }
}

fn print_cli(text: &str) {
    // O executável é GUI para não abrir console ao iniciar pelo Explorer:
    // anexa ao console do terminal que o iniciou, se houver.
    let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok();

    // 1) stdout herdado: redirecionamento para arquivo/pipe, ou console já ligado.
    if let Ok(handle) = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) } {
        if !handle.is_invalid() && write_to_handle(handle, text) {
            return;
        }
    }

    // 2) Processo GUI sem handles herdados (cmd/PowerShell sem redirecionar):
    //    abre o console anexado diretamente.
    if attached {
        let conout = unsafe {
            CreateFileW(
                w!("CONOUT$"),
                GENERIC_WRITE.0,
                FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
        };
        if let Ok(conout) = conout {
            let ok = write_to_handle(conout, text);
            let _ = unsafe { CloseHandle(conout) };
            if ok {
                return;
            }
        }
    }

    // 3) Sem console nenhum (ex.: duplo clique com argumentos): mostra uma caixa de mensagem.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("GameBoost"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Escreve em UTF-16 se o handle for um console (independe da página de código)
/// ou em UTF-8 se for arquivo/pipe.
fn write_to_handle(handle: HANDLE, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if unsafe { WriteConsoleW(handle, &wide, None, None) }.is_ok() {
        return true;
    }
    let mut written = 0u32;
    unsafe { WriteFile(handle, Some(text.as_bytes()), Some(&mut written), None) }.is_ok()
}

fn state_file() -> PathBuf {
    config::data_dir("LOCALAPPDATA").join("state.txt")
}

fn wifi_flag() -> PathBuf {
    config::data_dir("LOCALAPPDATA").join("wifi.flag")
}

fn log_path() -> PathBuf {
    config::data_dir("LOCALAPPDATA").join("gameboost.log")
}

fn log(msg: &str) {
    let path = log_path();
    if fs::metadata(&path)
        .map(|m| m.len() > 512 * 1024)
        .unwrap_or(false)
    {
        let _ = fs::rename(
            &path,
            config::data_dir("LOCALAPPDATA").join("gameboost.log.1"),
        );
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
            games: lower(&c.games)
                .into_iter()
                .chain(lower(&c.extra_games))
                .collect(),
            background: lower(&c.background)
                .into_iter()
                .chain(lower(&c.extra_background))
                .collect(),
            bg_class: if c.background_priority.eq_ignore_ascii_case("idle") {
                sys::IDLE
            } else {
                sys::BELOW_NORMAL
            },
        }
    }
}

struct Throttled {
    name: String,
    orig_prio: u32,
    eco: bool,
    low_mem: bool,
}

fn game_power_plan(cfg: &Config) -> Result<Option<GUID>, &'static str> {
    if !cfg.high_performance_plan {
        return Ok(None);
    }
    let Some(guid) = &cfg.power_plan_guid else {
        return Ok(Some(sys::HIGH_PERF));
    };
    let parts: Vec<_> = guid.trim().split('-').collect();
    if parts.iter().map(|part| part.len()).ne([8, 4, 4, 4, 12])
        || !parts
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("power_plan_guid must be a GUID in the format shown by powercfg /list");
    }
    u128::from_str_radix(&parts.concat(), 16)
        .map(|guid| Some(GUID::from_u128(guid)))
        .map_err(|_| "power_plan_guid contains invalid hexadecimal digits")
}

struct PowerChange {
    previous: GUID,
    applied: GUID,
}

impl PowerChange {
    fn encode(&self) -> String {
        format!(
            "{:032x} {:032x}",
            self.previous.to_u128(),
            self.applied.to_u128()
        )
    }

    fn decode(state: &str) -> Option<Self> {
        let parse = |s| u128::from_str_radix(s, 16).ok().map(GUID::from_u128);
        let mut parts = state.split_whitespace();
        let previous = parse(parts.next()?)?;
        let applied = match parts.next() {
            Some(part) => parse(part)?,
            None => sys::HIGH_PERF, // Older releases only stored the previous plan.
        };
        parts.next().is_none().then_some(Self { previous, applied })
    }

    fn restore_target(&self, active: Option<GUID>) -> Option<GUID> {
        (active == Some(self.applied)).then_some(self.previous)
    }

    fn begin(cfg: &Config) -> Option<Self> {
        let applied = match game_power_plan(cfg) {
            Ok(plan) => plan?,
            Err(error) => {
                log(error);
                return None;
            }
        };
        let previous = sys::active_scheme()?;
        if previous == applied {
            return None;
        }
        let change = Self { previous, applied };
        // Record both plans before switching so recovery can respect manual changes.
        if let Err(error) = fs::write(state_file(), change.encode()) {
            log(&format!(
                "could not save power plan recovery state: {error}"
            ));
            return None;
        }
        if !sys::set_scheme(&applied) {
            log(&format!("could not activate power plan {applied:?}"));
            let _ = fs::remove_file(state_file());
            return None;
        }
        Some(change)
    }

    fn restore(&self) {
        let active = sys::active_scheme();
        if active.is_none() {
            log("could not read the active power plan; keeping recovery state");
            return;
        }
        if let Some(previous) = self.restore_target(active) {
            if !sys::set_scheme(&previous) {
                log("could not restore the previous power plan; keeping recovery state");
                return;
            }
        }
        let _ = fs::remove_file(state_file());
    }
}

struct Session {
    throttled: HashMap<u32, Throttled>, // pid -> estado aplicado
    boosted: HashMap<u32, (String, u32)>,
    denied: HashSet<u32>, // pids em que o ajuste falhou (não tenta de novo)
    denied_logged: HashSet<String>, // nomes de app já avisados no log
    reapplied: u32,       // vezes em que um app reverteu a prioridade e foi reaplicada
    drift_logged: HashSet<String>, // nomes de app já avisados no log
    power_change: Option<PowerChange>,
    _wifi: Option<sys::WifiSession>,
    last_seen: Instant,
}

impl Session {
    fn start(cfg: &Config) -> Self {
        let power_change = PowerChange::begin(cfg);
        let wifi = if cfg.wifi_media_mode {
            sys::WifiSession::start()
        } else {
            None
        };
        if wifi.is_some() {
            let _ = fs::write(wifi_flag(), "1"); // background scan desligado: marca p/ recuperar se crashar
        }
        log(&format!(
            "jogo detectado (plano={}, wifi={})",
            power_change.is_some(),
            wifi.is_some()
        ));
        Session {
            throttled: HashMap::new(),
            boosted: HashMap::new(),
            denied: HashSet::new(),
            denied_logged: HashSet::new(),
            reapplied: 0,
            drift_logged: HashSet::new(),
            power_change,
            _wifi: wifi,
            last_seen: Instant::now(),
        }
    }

    fn apply(&mut self, cfg: &Config, l: &Lists, procs: &[sys::Proc]) {
        let me = std::process::id();
        // descarta estado de processos que já saíram (evita PID reaproveitado)
        let alive: HashMap<u32, &str> = procs.iter().map(|p| (p.pid, p.name.as_str())).collect();
        self.throttled
            .retain(|pid, t| alive.get(pid).is_some_and(|n| *n == t.name));
        self.boosted
            .retain(|pid, (name, _)| alive.get(pid).is_some_and(|n| *n == name.as_str()));
        self.denied.retain(|pid| alive.contains_key(pid));

        // reaplica em quem reverteu a prioridade sozinho (ex.: renderer da aba visível do Chrome)
        for (pid, t) in &self.throttled {
            if sys::reapply_if_drifted(*pid, l.bg_class, t.eco, t.low_mem) == Some(true) {
                self.reapplied += 1;
                if self.drift_logged.insert(t.name.clone()) {
                    log(&format!(
                        "{} (pid {}) reverteu a prioridade; reaplicando a cada verificação",
                        t.name, pid
                    ));
                }
            }
        }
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
            } else if l.background.contains(&p.name)
                && !self.throttled.contains_key(&p.pid)
                && !self.denied.contains(&p.pid)
            {
                if let Some(o) =
                    sys::throttle(p.pid, l.bg_class, cfg.eco_qos, cfg.low_memory_priority)
                {
                    self.throttled.insert(
                        p.pid,
                        Throttled {
                            name: p.name.clone(),
                            orig_prio: o,
                            eco: cfg.eco_qos,
                            low_mem: cfg.low_memory_priority,
                        },
                    );
                } else {
                    // não repete a tentativa a cada poll; avisa uma vez por app
                    self.denied.insert(p.pid);
                    if self.denied_logged.insert(p.name.clone()) {
                        log(&format!(
                            "não foi possível ajustar {} (pid {}): provável falta de permissão; \
                             rode o GameBoost como administrador para afetá-lo",
                            p.name, p.pid
                        ));
                    }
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
        if let Some(change) = self.power_change.take() {
            change.restore();
        }
        drop(self._wifi.take()); // desliga media streaming e religa o background scan
        let _ = fs::remove_file(wifi_flag());
        if self.reapplied > 0 {
            log(&format!(
                "{} reaplicações de prioridade durante a sessão",
                self.reapplied
            ));
        }
        log("jogo encerrado, tudo restaurado");
    }
}

/// Recover power and Wi-Fi settings after an interrupted game session.
fn recover_after_crash() {
    if wifi_flag().exists() {
        sys::wifi_restore_scan();
        let _ = fs::remove_file(wifi_flag());
    }
    if let Ok(s) = fs::read_to_string(state_file()) {
        if let Some(change) = PowerChange::decode(&s) {
            change.restore();
        } else {
            log("invalid power plan recovery state; ignoring it");
            let _ = fs::remove_file(state_file());
        }
    }
}

fn autostart_status() -> Option<bool> {
    let mut size = 0;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            w!("GameBoost"),
            RRF_RT_ANY,
            None,
            None,
            Some(&mut size),
        )
    };
    match result {
        ERROR_SUCCESS => Some(true),
        ERROR_FILE_NOT_FOUND => Some(false),
        _ => None,
    }
}

fn autostart(on: bool) -> bool {
    let exe = std::env::current_exe()
        .map(|p| format!("\"{}\"", p.display()))
        .unwrap_or_default();
    let mut c = Command::new("reg");
    if on {
        c.args([
            "add",
            RUN_KEY,
            "/v",
            "GameBoost",
            "/t",
            "REG_SZ",
            "/d",
            &exe,
            "/f",
        ]);
    } else {
        c.args(["delete", RUN_KEY, "/v", "GameBoost", "/f"]);
    }
    let ok = c
        .creation_flags(0x0800_0000)
        .status()
        .map(|s| s.success())
        .unwrap_or(false); // CREATE_NO_WINDOW
    log(&format!(
        "autostart {} -> {}",
        if on { "on" } else { "off" },
        if ok { "ok" } else { "falhou" }
    ));
    ok
}

fn open_config() {
    let p = config::config_path();
    if !p.exists() {
        let _ = config::load();
    }
    tray::open_path(&p);
}

fn open_log() {
    let p = log_path();
    if !p.exists() {
        log("log aberto pelo usuário");
    }
    tray::open_path(&p);
}

fn worker_loop(tray: &'static tray::TrayState, no_power: bool) {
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
    let mut was_paused = false;
    let mut pending: Option<(String, Instant)> = None; // jogo visto, ainda dentro de min_game_secs
    log("iniciado");

    while !tray.should_quit() {
        if config::mtime() != cfg_time {
            cfg_time = config::mtime();
            cfg = load();
            lists = Lists::new(&cfg);
            log("configuração recarregada");
        }

        let paused = tray.is_paused();
        if paused {
            pending = None;
            if !was_paused {
                if let Some(s) = session.take() {
                    let procs = sys::snapshot();
                    s.stop(&procs);
                }
                log("pausado pelo usuário");
                was_paused = true;
            }
            tray.set_status(tray::Status::Paused);
            tray.wait(Duration::from_millis(cfg.poll_interval_ms.max(500)), paused);
            continue;
        } else if was_paused {
            log("retomado pelo usuário");
            was_paused = false;
        }

        let procs = sys::snapshot();
        let active_game = procs
            .iter()
            .find(|p| lists.games.contains(&p.name))
            .map(|p| p.name.as_str());

        if active_game.is_none() {
            pending = None;
        }

        if let Some(game) = active_game {
            if session.is_none() {
                // só ativa depois de min_game_secs (evita stubs e crashes na abertura)
                let first_seen = match pending.as_ref() {
                    Some((name, t)) if name == game => Some(*t),
                    _ => None,
                };
                let first_seen = first_seen.unwrap_or_else(|| {
                    let now = Instant::now();
                    pending = Some((game.to_string(), now));
                    now
                });
                if first_seen.elapsed() < Duration::from_secs(cfg.min_game_secs) {
                    tray.set_status(tray::Status::Waiting(game));
                    tray.wait(Duration::from_millis(1000), paused);
                    continue;
                }
                pending = None;
                session = Some(Session::start(&cfg));
            }
            if let Some(s) = session.as_mut() {
                s.last_seen = Instant::now();
                s.apply(&cfg, &lists, &procs);
            }
            tray.set_status(tray::Status::InGame(game));
        } else if session
            .as_ref()
            .is_some_and(|s| s.last_seen.elapsed() > Duration::from_secs(cfg.exit_grace_secs))
        {
            session.take().unwrap().stop(&procs);
            tray.set_status(tray::Status::Idle);
        } else if session.is_none() {
            tray.set_status(tray::Status::Idle);
        }

        let ms = if session.is_some() {
            cfg.active_poll_interval_ms
        } else {
            cfg.poll_interval_ms
        };
        tray.wait(Duration::from_millis(ms.max(500)), paused);
    }

    if let Some(s) = session.take() {
        let procs = sys::snapshot();
        s.stop(&procs);
    }
    log("encerrado");
    tray.mark_worker_done();
}

fn main() {
    match parse_args(std::env::args().skip(1)) {
        CliAction::Help => {
            print_cli(help_text());
        }
        CliAction::Invalid(error) => {
            let portuguese = is_portuguese();
            let text = if portuguese {
                format!("Erro: {}\n\n{}", error.message(true), HELP_PT)
            } else {
                format!("Error: {}\n\n{}", error.message(false), HELP_EN)
            };
            print_cli(&text);
            std::process::exit(2);
        }
        CliAction::Install => {
            autostart(true);
        }
        CliAction::Uninstall => {
            autostart(false);
        }
        CliAction::Run { no_power } => {
            if sys::already_running() {
                return;
            }
            sys::lower_self();
            recover_after_crash(); // restaura o plano de energia se a execução anterior morreu no meio de um jogo

            let tray_state = tray::init(open_config, open_log);
            let worker = std::thread::spawn(move || worker_loop(tray_state, no_power));

            tray::run(tray_state);
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_custom_power_plan_and_respects_disable_flag() {
        let (defaults, _) = config::parse_merged(None);
        assert_eq!(game_power_plan(&defaults), Ok(Some(sys::HIGH_PERF)));
        let (mut cfg, warning) = config::parse_merged(Some(
            r#"power_plan_guid = "54BA75DF-b01e-4558-8581-00ae21f20794""#,
        ));
        assert!(warning.is_none());
        assert_eq!(
            game_power_plan(&cfg),
            Ok(Some(GUID::from_u128(
                0x54ba75df_b01e_4558_8581_00ae21f20794
            )))
        );
        cfg.power_plan_guid = Some("invalid".into());
        assert!(game_power_plan(&cfg).is_err());
        cfg.high_performance_plan = false;
        assert_eq!(game_power_plan(&cfg), Ok(None));
    }

    #[test]
    fn power_recovery_tracks_the_plan_applied_and_reads_legacy_state() {
        let previous = GUID::from_u128(1);
        let applied = GUID::from_u128(2);
        let state = PowerChange { previous, applied };
        let recovered = PowerChange::decode(&state.encode()).unwrap();
        assert_eq!(recovered.restore_target(Some(applied)), Some(previous));
        assert_eq!(recovered.restore_target(Some(GUID::from_u128(3))), None);
        assert_eq!(recovered.restore_target(None), None);
        let legacy = PowerChange::decode(&format!("{:032x}", previous.to_u128())).unwrap();
        assert_eq!(legacy.restore_target(Some(sys::HIGH_PERF)), Some(previous));
        assert!(PowerChange::decode("invalid").is_none());
    }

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

    fn parse(v: &[&str]) -> CliAction {
        parse_args(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn cli_no_args_runs_monitor() {
        assert_eq!(parse(&[]), CliAction::Run { no_power: false });
        assert_eq!(
            parse(&["--no-adjust-power-profile"]),
            CliAction::Run { no_power: true }
        );
    }

    #[test]
    fn cli_install_and_uninstall() {
        assert_eq!(parse(&["--install"]), CliAction::Install);
        assert_eq!(parse(&["--uninstall"]), CliAction::Uninstall);
        // repetir a mesma ação é inofensivo
        assert_eq!(parse(&["--install", "--install"]), CliAction::Install);
    }

    #[test]
    fn cli_help_variants_and_precedence() {
        for a in ["-h", "--help", "help"] {
            assert_eq!(parse(&[a]), CliAction::Help);
        }
        assert_eq!(parse(&["--foo", "--help"]), CliAction::Help);
        assert_eq!(parse(&["--install", "--uninstall", "-h"]), CliAction::Help);
    }

    #[test]
    fn cli_power_flag_with_action_is_rejected_in_any_order() {
        let cases: [&[&str]; 4] = [
            &["--install", "--no-adjust-power-profile"],
            &["--no-adjust-power-profile", "--install"],
            &["--uninstall", "--no-adjust-power-profile"],
            &["--no-adjust-power-profile", "--uninstall"],
        ];
        for c in cases {
            assert_eq!(
                parse(c),
                CliAction::Invalid(CliError::PowerOptionMisuse),
                "{c:?}"
            );
        }
    }

    #[test]
    fn cli_conflicting_and_unknown_arguments() {
        let conflict = CliAction::Invalid(CliError::ConflictingActions);
        assert_eq!(parse(&["--install", "--uninstall"]), conflict);
        assert_eq!(parse(&["--uninstall", "--install"]), conflict);

        assert_eq!(
            parse(&["--foo"]),
            CliAction::Invalid(CliError::Unknown("--foo".into()))
        );
        // o primeiro argumento desconhecido é o reportado
        assert_eq!(
            parse(&["--a", "--b"]),
            CliAction::Invalid(CliError::Unknown("--a".into()))
        );
        // argumento desconhecido tem prioridade sobre os demais erros
        assert_eq!(
            parse(&["--install", "--uninstall", "--x"]),
            CliAction::Invalid(CliError::Unknown("--x".into()))
        );
    }
}
