//! Tudo que fala com a Win32 fica aqui.
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use windows::core::GUID;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;

pub const IDLE: u32 = 0x0000_0040;
pub const BELOW_NORMAL: u32 = 0x0000_4000;
pub const ABOVE_NORMAL: u32 = 0x0000_8000;

pub const HIGH_PERF: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    pub name: String, // minúsculo
}

pub fn snapshot() -> Vec<Proc> {
    let mut out = Vec::with_capacity(256);
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(e.szExeFile.len());
                out.push(Proc {
                    pid: e.th32ProcessID,
                    name: String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase(),
                });
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

// ---------- prioridade / EcoQoS / memória ----------

#[repr(C)]
struct MemPrio {
    memory_priority: u32,
}

unsafe fn open(pid: u32) -> Option<HANDLE> {
    OpenProcess(
        PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
        false,
        pid,
    )
    .ok()
}

unsafe fn set_eco(h: HANDLE, on: bool) {
    // ControlMask = 0 devolve o controle ao sistema (estado "automático")
    let mask = if on {
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED
    } else {
        0
    };
    let s = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: mask,
        StateMask: mask,
    };
    let _ = SetProcessInformation(
        h,
        ProcessPowerThrottling,
        &s as *const _ as *const c_void,
        size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
    );
}

unsafe fn set_mem(h: HANDLE, level: u32) {
    let m = MemPrio {
        memory_priority: level,
    };
    let _ = SetProcessInformation(
        h,
        ProcessMemoryPriority,
        &m as *const _ as *const c_void,
        size_of::<MemPrio>() as u32,
    );
}

/// Rebaixa um processo de fundo. Devolve a prioridade original (ou None se não deu).
pub fn throttle(pid: u32, class: u32, eco: bool, low_mem: bool) -> Option<u32> {
    unsafe {
        let h = open(pid)?;
        let orig = GetPriorityClass(h);
        let ok = orig != 0 && SetPriorityClass(h, PROCESS_CREATION_FLAGS(class)).is_ok();
        if ok {
            if eco {
                set_eco(h, true);
            }
            if low_mem {
                set_mem(h, 1); // MEMORY_PRIORITY_VERY_LOW
            }
        }
        let _ = CloseHandle(h);
        ok.then_some(orig)
    }
}

pub fn restore(pid: u32, orig: u32, eco: bool, low_mem: bool) {
    unsafe {
        let Some(h) = open(pid) else { return };
        let _ = SetPriorityClass(h, PROCESS_CREATION_FLAGS(orig));
        if eco {
            set_eco(h, false);
        }
        if low_mem {
            set_mem(h, 5); // MEMORY_PRIORITY_NORMAL
        }
        let _ = CloseHandle(h);
    }
}

/// Reaplica o rebaixamento se o processo reverteu a prioridade por conta própria
/// (o Chrome, por exemplo, devolve o renderer da aba visível para NORMAL).
/// `Some(true)` = tinha revertido e foi reaplicado; `Some(false)` = já estava correto;
/// `None` = não foi possível abrir o processo (provavelmente já saiu).
pub fn reapply_if_drifted(pid: u32, class: u32, eco: bool, low_mem: bool) -> Option<bool> {
    unsafe {
        let h = open(pid)?;
        // processo que já terminou mas ainda tem handle aberto em outro processo não conta
        const STILL_ACTIVE: u32 = 259;
        let mut exit_code = 0u32;
        if GetExitCodeProcess(h, &mut exit_code).is_err() || exit_code != STILL_ACTIVE {
            let _ = CloseHandle(h);
            return None;
        }
        let current = GetPriorityClass(h);
        let result = if current == 0 {
            None
        } else if current == class {
            Some(false)
        } else {
            if SetPriorityClass(h, PROCESS_CREATION_FLAGS(class)).is_ok() {
                if eco {
                    set_eco(h, true);
                }
                if low_mem {
                    set_mem(h, 1);
                }
            }
            Some(true)
        };
        let _ = CloseHandle(h);
        result
    }
}

/// Sobe a prioridade do jogo. Devolve a original.
pub fn boost(pid: u32, class: u32) -> Option<u32> {
    unsafe {
        let h = open(pid)?;
        let orig = GetPriorityClass(h);
        let ok = orig != 0 && SetPriorityClass(h, PROCESS_CREATION_FLAGS(class)).is_ok();
        let _ = CloseHandle(h);
        ok.then_some(orig)
    }
}

pub fn lower_self() {
    unsafe {
        let h = GetCurrentProcess();
        let _ = SetPriorityClass(h, PROCESS_CREATION_FLAGS(BELOW_NORMAL));
        set_eco(h, true);
        let _ = K32EmptyWorkingSet(h);
    }
}

// ---------- plano de energia ----------

pub fn active_scheme() -> Option<GUID> {
    unsafe {
        let mut p: *mut GUID = null_mut();
        if PowerGetActiveScheme(None, &mut p).0 != 0 || p.is_null() {
            return None;
        }
        let g = *p;
        let _ = LocalFree(HLOCAL(p as *mut c_void));
        Some(g)
    }
}

pub fn set_scheme(g: &GUID) -> bool {
    unsafe { PowerSetActiveScheme(None, Some(g)).0 == 0 }
}

// ---------- Wi-Fi ----------

/// O media streaming mode vale enquanto o handle WLAN estiver aberto,
/// então a sessão segura o handle e desliga/fecha no Drop.
pub struct WifiSession {
    handle: HANDLE,
}

/// media = media streaming mode; scan = background scan habilitado.
unsafe fn for_each_iface(h: HANDLE, media: bool, scan: bool) {
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
    if WlanEnumInterfaces(h, None, &mut list) != 0 || list.is_null() {
        return;
    }
    let n = (*list).dwNumberOfItems as usize;
    let items = (*list).InterfaceInfo.as_ptr();
    let media_v = BOOL::from(media);
    let scan_v = BOOL::from(scan);
    for i in 0..n {
        let info = &*items.add(i);
        let _ = WlanSetInterface(
            h,
            &info.InterfaceGuid,
            wlan_intf_opcode_media_streaming_mode,
            size_of::<BOOL>() as u32,
            &media_v as *const _ as *const c_void,
            None,
        );
        // o original também desliga o background scan (e religa ao sair)
        let _ = WlanSetInterface(
            h,
            &info.InterfaceGuid,
            wlan_intf_opcode_background_scan_enabled,
            size_of::<BOOL>() as u32,
            &scan_v as *const _ as *const c_void,
            None,
        );
    }
    WlanFreeMemory(list as *const c_void);
}

impl WifiSession {
    pub fn start() -> Option<Self> {
        unsafe {
            let mut ver = 0u32;
            let mut h = HANDLE::default();
            if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
                return None; // sem adaptador Wi-Fi / serviço WLAN parado
            }
            for_each_iface(h, true, false);
            Some(Self { handle: h })
        }
    }
}

impl Drop for WifiSession {
    fn drop(&mut self) {
        unsafe {
            for_each_iface(self.handle, false, true);
            let _ = WlanCloseHandle(self.handle, None);
        }
    }
}

/// Religa o background scan (usado se o processo morreu durante um jogo).
pub fn wifi_restore_scan() {
    unsafe {
        let mut ver = 0u32;
        let mut h = HANDLE::default();
        if WlanOpenHandle(2, None, &mut ver, &mut h) == 0 {
            for_each_iface(h, false, true);
            let _ = WlanCloseHandle(h, None);
        }
    }
}

// ---------- instância única ----------

pub fn already_running() -> bool {
    use windows::core::w;
    unsafe {
        // o handle fica vivo até o processo terminar de propósito
        match CreateMutexW(None, true, w!("Local\\GameBoostRS-single-instance")) {
            Ok(_) => GetLastError() == ERROR_ALREADY_EXISTS,
            Err(_) => false,
        }
    }
}

// ---------- log ----------

pub fn timestamp() -> String {
    unsafe {
        let t = GetLocalTime();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    fn spawn_sleeper() -> Child {
        Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            // Do not depend on the priority inherited from the CI runner.
            .creation_flags(BELOW_NORMAL)
            .stdout(Stdio::null())
            .spawn()
            .expect("ping deve existir no Windows")
    }

    #[test]
    fn reapply_detects_and_fixes_priority_drift() {
        let mut child = spawn_sleeper();
        let pid = child.id();

        let orig = throttle(pid, IDLE, false, false).expect("deve rebaixar o próprio filho");
        assert_eq!(orig, BELOW_NORMAL);
        // já está correto: nada a fazer
        assert_eq!(reapply_if_drifted(pid, IDLE, false, false), Some(false));

        // Simula um app aumentando a própria prioridade.
        assert!(boost(pid, orig).is_some());
        assert_eq!(reapply_if_drifted(pid, IDLE, false, false), Some(true));
        assert_eq!(reapply_if_drifted(pid, IDLE, false, false), Some(false));

        restore(pid, orig, false, false);
        assert_eq!(reapply_if_drifted(pid, orig, false, false), Some(false));

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn reapply_returns_none_for_missing_process() {
        let mut child = spawn_sleeper();
        let pid = child.id();
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(reapply_if_drifted(pid, IDLE, false, false), None);
    }
}
