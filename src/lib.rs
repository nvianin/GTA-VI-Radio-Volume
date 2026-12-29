//! GTA VI Radio Wheel Volume Control (`gta_vi_radio_volume.asi`)
//!
//! Zero-detour standalone ASI plugin for GTA VI (Xbox Series build 1.0.2.1 under VODKA/Larp/ViceHook):
//! - Adjusts live vehicle radio emitter linear gain (`audVehicleRadioEmitter + 0x3B8`) cleanly
//!   without altering master/dialogue/SFX volume.
//! - Shows a genuine native GTA VI bottom-right `CUiPrompt` (`Radio Volume: 100%`) while holding
//!   the Radio Wheel (`D-Pad Left`) via `type_mask |= 1 << 18` at `CUiPrompt + 0xC60`.
//! - Controls:
//!     - Gamepad: Hold `D-Pad Left` (Radio Wheel) + press `Y` -> cycle `Mute -> 25% -> 50% -> 75% -> 100% -> Mute`
//!     - Keyboard: `Ctrl + PageUp` (+10%), `Ctrl + PageDown` (-10%), `Ctrl + M` (Mute toggle)

use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows_sys::Win32::System::Memory::{
    VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY,
    PAGE_READWRITE, PAGE_WRITECOPY,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, Sleep};

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attrs: *const c_void, initial_owner: i32, name: *const u16) -> HANDLE;
    fn ReleaseMutex(handle: HANDLE) -> i32;
    fn WaitForSingleObject(handle: HANDLE, ms: u32) -> u32;
    fn AddVectoredExceptionHandler(first: u32, handler: VehHandler) -> *mut c_void;
    fn RemoveVectoredExceptionHandler(handle: *mut c_void) -> u32;
    fn GetTickCount64() -> u64;
}

type VehHandler = unsafe extern "system" fn(*mut ExceptionPointers) -> i32;

#[repr(C)]
struct ExceptionPointers {
    record: *mut u32,
    context: *mut u8,
}

const CTX_RIP: usize = 0xF8;
const EXC_ACCESS_VIOLATION: u32 = 0xC000_0005;
const EXC_GUARD_PAGE: u32 = 0x8000_0001;
const EXC_IN_PAGE_ERROR: u32 = 0xC000_0006;

std::arch::global_asm!(
    ".section .text",
    ".p2align 4",
    ".globl rv_probe_byte",
    ".globl rv_probe_insn",
    ".globl rv_probe_fail",
    "rv_probe_byte:",
    "    xor eax, eax",
    "rv_probe_insn:",
    "    movzx edx, byte ptr [rcx]",
    "    mov eax, 1",
    "rv_probe_fail:",
    "    ret",
);

extern "C" {
    fn rv_probe_byte(addr: usize) -> u32;
    static rv_probe_insn: u8;
    static rv_probe_fail: u8;
}

static PROBE_OK: AtomicBool = AtomicBool::new(false);
static VEH_HANDLE: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn rv_veh(ep: *mut ExceptionPointers) -> i32 {
    if ep.is_null() || (*ep).record.is_null() || (*ep).context.is_null() {
        return 0;
    }
    let code = *(*ep).record;
    if code != EXC_ACCESS_VIOLATION && code != EXC_GUARD_PAGE && code != EXC_IN_PAGE_ERROR {
        return 0;
    }
    let rip = (*ep).context.add(CTX_RIP) as *mut u64;
    if *rip as usize != (&raw const rv_probe_insn) as usize {
        return 0;
    }
    *rip = (&raw const rv_probe_fail) as usize as u64;
    -1
}

fn install_probe_handler() -> bool {
    if PROBE_OK.load(Ordering::Acquire) {
        return true;
    }
    let h = unsafe { AddVectoredExceptionHandler(1, rv_veh) };
    if h.is_null() {
        return false;
    }
    VEH_HANDLE.store(h as usize, Ordering::Release);
    let good = 0u64;
    let ok_good = unsafe { rv_probe_byte(&good as *const u64 as usize) } == 1;
    let ok_bad = unsafe { rv_probe_byte(0x1000) } == 0;
    if ok_good && ok_bad {
        PROBE_OK.store(true, Ordering::Release);
        true
    } else {
        unsafe { RemoveVectoredExceptionHandler(h) };
        VEH_HANDLE.store(0, Ordering::Release);
        false
    }
}

fn remove_probe_handler() {
    PROBE_OK.store(false, Ordering::Release);
    let h = VEH_HANDLE.swap(0, Ordering::AcqRel);
    if h != 0 {
        unsafe { RemoveVectoredExceptionHandler(h as *mut c_void) };
    }
}
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_PROCESS_DETACH: u32 = 0;

// Verified GTA VI 1.0.2.1 RVAs
const RVA_FN_TLS_INIT: usize = 0x055D_B994;
const RVA_G_TLS_INDEX: usize = 0x06E0_8B2C;
const RVA_TIMER_PAUSE_COUNTS: usize = 0x0744_62F0;
const RVA_G_PLAYER_VEHICLE: usize = 0x0AB7_60C8;
const RVA_GET_VEH_RADIO_EMITTER: usize = 0x04FD_45C0;
const RVA_G_RADIO_AUDIO_ENTITY: usize = 0x0AB5_CDF8;
const RVA_GET_EARBUDS_EMITTER: usize = 0x0064_3E00;

// Native CUiPrompt RVAs
const RVA_PROMPT_SYSTEM_PTR: usize = 0x09E2_5800;
const RVA_PROMPT_GROUP_MGR_PTR: usize = 0x078A_EEE0;
const RVA_PROMPT_REG_ORIENTATION: usize = 0x022D_D400;
const RVA_PROMPT_UNREG_ORIENTATION: usize = 0x022D_D4E0;
const ENTRY_PROMPT_REG_ORIENTATION: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57];
const ENTRY_PROMPT_UNREG_ORIENTATION: &[u8] = &[0x56, 0x0F, 0xB7, 0x41, 0x28, 0x48, 0x85, 0xC0, 0x74, 0x71];
// RetainedUI (`fwuiSystemManager` -> `MV_ButtonPrompts` -> `VB_Prompts` -> `PAN_PromptStripPositioner` -> `SP_SpacerStack`)
// bottom-left anchor: aligns the full prompt container chain to `HALIGN_LEFT` with 64px edge margin on
// `PAN_PromptStripPositioner` while the Radio Wheel is open in a vehicle (the minimap hides automatically
// when the wheel opens), keeping prompts flush in the bottom-left safezone and clear of the Vehicle Stats card!
const RVA_GAME_UI_ROOT_PTR: usize = 0x0999_ABB0;
const FWUI_SYS_MGR_DELTA: usize = 0x7058;
const RVA_UI_INVALIDATE_LAYOUT: usize = 0x00CD_CEB0;
const ENTRY_UI_INVALIDATE_LAYOUT: &[u8] = &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0x48, 0x8B, 0x49, 0x70];
const HASH_SP_SPACER_STACK: u32 = 0xF26B_8A3A;
const HASH_PAN_PROMPT_POS: u32 = 0x817F_94DE;
const HASH_PAN_PROMPT_POS_LC: u32 = 0xD432_88D9;
const HASH_VB_PROMPTS: u32 = 0x07D0_E461;
const HASH_VB_PROMPTS_LC: u32 = 0x282C_1C86;
const RVA_CONTROL_HASH_MAP: usize = 0x0AB7_7B90;
const RVA_RAGE_ALLOC: usize = 0x04F9_7130;
const RVA_UIPROMPT_PARAMS_CTOR: usize = 0x05A7_4910;
const RVA_UIPROMPT_CTOR: usize = 0x0050_ADA0;
const RVA_UIPROMPT_SET_FLAG: usize = 0x0050_8870;
const RVA_UIPROMPT_SET_ENABLED: usize = 0x0050_88F0;
const RVA_UIPROMPT_SET_ID: usize = 0x0050_8DB0;
const RVA_UIPROMPT_ADD_CONTROL: usize = 0x0050_8D50;
const RVA_UIPROMPT_SET_STD_MODE: usize = 0x056C_6780;
const RVA_UIPROMPT_SET_TEXT_CSTR: usize = 0x056C_6710;
const RVA_UIPROMPT_AFTER_SET_TEXT: usize = 0x0050_AC40;
const RVA_UIPROMPT_REGISTER: usize = 0x0050_A080;
const RVA_CONTROL_HASH_TO_INPUT: usize = 0x00B1_B050;

const PROMPT_ID_VOL: u64 = 0x0000_0000_5256_4F4C; // "RVOL"
const CTRL_Y: &[u32] = &[0xD51B_784F, 0x7C01_62C0]; // INPUT_CONTEXT_Y, INPUT_FRONTEND_Y

static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static VOL_MILLI: AtomicI32 = AtomicI32::new(1000);
static LAST_NONZERO: AtomicI32 = AtomicI32::new(1000);
static VOL_DIRTY: AtomicBool = AtomicBool::new(false);
static VOL_PROMPT: AtomicUsize = AtomicUsize::new(0);
static CACHED_SPACER: AtomicUsize = AtomicUsize::new(0);
static SHARED_PROMPT_MUTEX: AtomicUsize = AtomicUsize::new(0);

/// Cross-DLL guard shared with `GTA-VI-YouTube-Music-Radio` to serialize `CPromptSystem::Register`
/// and `g_PromptGroupMgr` horizontal orientation refcount calls.
struct SharedPromptGuard(HANDLE);

impl SharedPromptGuard {
    fn lock() -> Self {
        let mut raw = SHARED_PROMPT_MUTEX.load(Ordering::Acquire);
        if raw == 0 {
            let name: Vec<u16> = "Local\\GTAVI_UiPrompt_Sync\0".encode_utf16().collect();
            let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if !h.is_null() {
                let h_usize = h as usize;
                match SHARED_PROMPT_MUTEX.compare_exchange(0, h_usize, Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => raw = h_usize,
                    Err(prev) => {
                        unsafe { CloseHandle(h) };
                        raw = prev;
                    }
                }
            }
        }
        let h = raw as HANDLE;
        if !h.is_null() {
            let _ = unsafe { WaitForSingleObject(h, 200) };
        }
        Self(h)
    }
}

impl Drop for SharedPromptGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ReleaseMutex(self.0) };
        }
    }
}

#[repr(C, align(16))]
struct AlignedPromptParams {
    bytes: [u8; 0xC0],
}

#[inline]
fn is_canon(p: usize) -> bool {
    p >= 0x10000 && p < 0x0000_8000_0000_0000
}

#[inline]
fn probe_readable_range(addr: usize, end: usize) -> bool {
    let now = unsafe { GetTickCount64() };
    let first_page = addr & !0xFFF;
    let last_page = (end - 1) & !0xFFF;
    let bad_cached = TLS_BAD_PAGES.with(|c| {
        let mut cache = c.borrow_mut();
        for &(pg, ts) in cache.iter() {
            if pg >= first_page && pg <= last_page && now.wrapping_sub(ts) < 250 {
                return true;
            }
        }
        let mut cur = addr;
        loop {
            if unsafe { rv_probe_byte(cur) } == 0 {
                cache.rotate_right(1);
                cache[0] = (cur & !0xFFF, now);
                return true;
            }
            let next = (cur & !0xFFF).wrapping_add(0x1000);
            if next >= end || next < cur {
                break;
            }
            cur = next;
        }
        false
    });
    !bad_cached
}

thread_local! {
    static TLS_BAD_PAGES: std::cell::RefCell<[(usize, u64); 8]> = const { std::cell::RefCell::new([(0, 0); 8]) };
    static TLS_WRITE_CACHE: std::cell::RefCell<[(usize, usize, bool, u64); 16]> =
        const { std::cell::RefCell::new([(0, 0, false, 0); 16]) };
}

fn is_mem(addr: usize, len: usize, write: bool) -> bool {
    if !is_canon(addr) || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else { return false };
    if !write && PROBE_OK.load(Ordering::Acquire) {
        return probe_readable_range(addr, end);
    }
    let now = unsafe { GetTickCount64() };
    if write {
        if let Some(ok) = TLS_WRITE_CACHE.with(|c| {
            for &(b, e, ok, ts) in c.borrow().iter() {
                if b <= addr && end <= e && now.wrapping_sub(ts) < 250 {
                    return Some(ok);
                }
            }
            None
        }) {
            return ok;
        }
    }
    let mut cur = addr;
    while cur < end {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let got = unsafe { VirtualQuery(cur as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || mbi.State != MEM_COMMIT || (mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) != 0 {
            return false;
        }
        let mask = if write {
            PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY
        } else {
            PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY
        };
        let ok = (mbi.Protect & mask) != 0;
        let rbase = mbi.BaseAddress as usize;
        let next = rbase.saturating_add(mbi.RegionSize);
        if write && next > rbase {
            TLS_WRITE_CACHE.with(|c| {
                let mut cache = c.borrow_mut();
                cache.rotate_right(1);
                cache[0] = (rbase, next, ok, now);
            });
        }
        if !ok {
            return false;
        }
        if next <= cur { return false; }
        cur = next;
    }
    true
}

unsafe fn tls_ready(base: usize) {
    if !is_mem(base + RVA_G_TLS_INDEX, 4, false) { return; }
    let arr: usize;
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) arr, options(nostack, readonly, preserves_flags)) };
    let idx = unsafe { *((base + RVA_G_TLS_INDEX) as *const u32) } as usize;
    let slot = arr.wrapping_add(idx * 8);
    let block = if is_mem(slot, 8, false) { unsafe { *(slot as *const usize) } } else { 0 };
    if !is_canon(block) || !is_mem(block + 8, 1, false) || unsafe { *((block + 8) as *const u8) } == 0 {
        let init_fn: unsafe extern "system" fn() -> usize = unsafe { std::mem::transmute(base + RVA_FN_TLS_INIT) };
        let _ = unsafe { init_fn() };
    }
}

fn is_focused() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() { return false; }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        pid == GetCurrentProcessId()
    }
}

fn read_iopad_buttons(base: usize) -> u16 {
    const RVA_IOPAD_ARRAY: usize = 0x09AB_1CE0;
    const IOPAD_STRIDE: usize = 0x04B0;
    if !is_canon(base) || !is_mem(base + RVA_IOPAD_ARRAY, 4 * IOPAD_STRIDE, false) {
        return 0;
    }
    let mut m = 0u16;
    for i in 0..4usize {
        let pad = base + RVA_IOPAD_ARRAY + i * IOPAD_STRIDE;
        if unsafe { *((pad + 0x28) as *const u8) } != 1 {
            continue;
        }
        let bits = unsafe { *((pad + 0x4A8) as *const u32) };
        if (bits & (1 << 4)) != 0 { m |= 0x8000; }  // Y
        if (bits & (1 << 15)) != 0 { m |= 0x0004; } // D-Pad Left
    }
    m
}

fn read_xinput(base: usize) -> u16 {
    let mut m = 0u16;
    for i in 0..4u32 {
        let mut st: XINPUT_STATE = unsafe { std::mem::zeroed() };
        if unsafe { XInputGetState(i, &mut st) } == 0 {
            m |= st.Gamepad.wButtons;
        }
    }
    m | read_iopad_buttons(base)
}

unsafe fn set_prompt_flag(base: usize, p: usize, flag: u32, v: bool) {
    let f: unsafe extern "win64" fn(usize, u32, u8) = unsafe { std::mem::transmute(base + RVA_UIPROMPT_SET_FLAG) };
    unsafe { f(p, flag, v as u8) };
}

unsafe fn set_prompt_enabled(base: usize, p: usize, en: bool) {
    let f: unsafe extern "win64" fn(usize, u8) = unsafe { std::mem::transmute(base + RVA_UIPROMPT_SET_ENABLED) };
    unsafe { f(p, en as u8) };
}

unsafe fn set_prompt_text(base: usize, p: usize, label: &str) {
    let Ok(cs) = CString::new(label) else { return };
    let set_cstr: unsafe extern "win64" fn(usize, *const i8) -> u8 =
        unsafe { std::mem::transmute(base + RVA_UIPROMPT_SET_TEXT_CSTR) };
    let after: unsafe extern "win64" fn(usize, u8) =
        unsafe { std::mem::transmute(base + RVA_UIPROMPT_AFTER_SET_TEXT) };
    if unsafe { set_cstr(p + 0xB50, cs.as_ptr()) } != 0 {
        unsafe { *((p + 0x124) as *mut u8) |= 2 };
    }
    unsafe { after(p, 0) };
}

unsafe fn ensure_vol_prompt(base: usize) -> usize {
    let cur = VOL_PROMPT.load(Ordering::Acquire);
    if is_canon(cur) { return cur; }
    if !is_mem(base + RVA_PROMPT_SYSTEM_PTR, 8, false) { return 0; }
    let sys = unsafe { *((base + RVA_PROMPT_SYSTEM_PTR) as *const usize) };
    if !is_canon(sys) { return 0; }

    let map = base + RVA_CONTROL_HASH_MAP;
    let resolve: unsafe extern "win64" fn(usize, *mut [u8; 4], u32) =
        unsafe { std::mem::transmute(base + RVA_CONTROL_HASH_TO_INPUT) };
    let mut ctrl = None;
    for &h in CTRL_Y {
        let mut out = [0u8; 4];
        unsafe { resolve(map, &mut out, h) };
        let id = u16::from_le_bytes([out[0], out[1]]);
        let fl = out[2];
        if id != 0 && fl != 0 {
            ctrl = Some((id, fl));
            break;
        }
    }
    let Some((cid, cfl)) = ctrl else { return 0 };

    let alloc: unsafe extern "win64" fn(usize) -> usize = unsafe { std::mem::transmute(base + RVA_RAGE_ALLOC) };
    let p = unsafe { alloc(0xD00) };
    if !is_canon(p) { return 0; }

    let mut params = AlignedPromptParams { bytes: [0u8; 0xC0] };
    let pctor: unsafe extern "win64" fn(*mut AlignedPromptParams) -> *mut AlignedPromptParams =
        unsafe { std::mem::transmute(base + RVA_UIPROMPT_PARAMS_CTOR) };
    let ctor: unsafe extern "win64" fn(usize, *const AlignedPromptParams) -> usize =
        unsafe { std::mem::transmute(base + RVA_UIPROMPT_CTOR) };
    let set_id: unsafe extern "win64" fn(usize, u64) = unsafe { std::mem::transmute(base + RVA_UIPROMPT_SET_ID) };
    let set_std: unsafe extern "win64" fn(usize) = unsafe { std::mem::transmute(base + RVA_UIPROMPT_SET_STD_MODE) };
    let add_c: unsafe extern "win64" fn(usize, u16, u8) -> u32 = unsafe { std::mem::transmute(base + RVA_UIPROMPT_ADD_CONTROL) };
    let reg: unsafe extern "win64" fn(usize, usize) = unsafe { std::mem::transmute(base + RVA_UIPROMPT_REGISTER) };

    unsafe {
        pctor(&mut params);
        ctor(p, &params);
        set_prompt_flag(base, p, 0, false);
        set_prompt_flag(base, p, 1, true);
        set_prompt_flag(base, p, 61, true);
        set_prompt_flag(base, p, 13, false);
        std::ptr::write_volatile((p + 0xC7A) as *mut u16, 0);
        let rf = std::ptr::read_volatile((p + 0xC7C) as *const u8);
        std::ptr::write_volatile((p + 0xC7C) as *mut u8, rf | 0x02);
        let tm = std::ptr::read_volatile((p + 0xC60) as *const u32);
        std::ptr::write_volatile((p + 0xC60) as *mut u32, tm | (1u32 << 18));
        set_id(p, PROMPT_ID_VOL);
        set_std(p);
        let _ = add_c(p, cid, cfl);
        std::ptr::write_volatile((p + 0xC00) as *mut i32, 14);
        std::ptr::write_volatile((p + 0xC04) as *mut u8, 1);
        std::ptr::write_volatile((p + 0xBF8) as *mut i32, 0x7FFF_FFFF);
        set_prompt_text(base, p, "Radio Volume: 100%");
        set_prompt_enabled(base, p, false);
        let _guard = SharedPromptGuard::lock();
        reg(sys, p);
    }
    VOL_PROMPT.store(p, Ordering::Release);
    p
}

unsafe fn find_button_prompts_spacer(base: usize) -> Option<usize> {
    let cached = CACHED_SPACER.load(Ordering::Acquire);
    if is_canon(cached)
        && is_mem(cached + 0x134, 4, false)
        && unsafe { *((cached + 0x134) as *const u32) } == HASH_SP_SPACER_STACK
    {
        return Some(cached);
    }
    if !is_mem(base + RVA_GAME_UI_ROOT_PTR, 8, false) {
        return None;
    }
    let root_off = unsafe { *((base + RVA_GAME_UI_ROOT_PTR) as *const usize) };
    if !is_canon(root_off) {
        return None;
    }
    let sys_mgr = root_off.wrapping_add(FWUI_SYS_MGR_DELTA);
    if !is_mem(sys_mgr + 0x1C, 0x10, false) {
        return None;
    }
    let total = unsafe { *((sys_mgr + 0x1C) as *const u32) } as usize;
    let sys_arr = unsafe { *((sys_mgr + 0x20) as *const usize) };
    if total == 0 || total > 128 || !is_canon(sys_arr) || !is_mem(sys_arr, total * 8, false) {
        return None;
    }
    for i in 0..total {
        let sys = unsafe { *((sys_arr + i * 8) as *const usize) };
        if !is_canon(sys) || !is_mem(sys + 0x12E4, 0x20, false) {
            continue;
        }
        let cnt = unsafe { *((sys + 0x12E4) as *const u32) } as usize;
        let arr = unsafe { *((sys + 0x12E8) as *const usize) };
        let flags = unsafe { *((sys + 0x12F8) as *const usize) };
        if cnt == 0 || cnt > 65_536 || !is_canon(arr) || !is_mem(arr, cnt * 8, false) {
            continue;
        }
        let flags_ok = is_canon(flags) && is_mem(flags, cnt, false);
        for j in 0..cnt {
            if flags_ok && (unsafe { *((flags + j) as *const u8) } & 4) != 0 {
                continue;
            }
            let obj = unsafe { *((arr + j * 8) as *const usize) };
            if !is_canon(obj) || !is_mem(obj, 0x140, false) {
                continue;
            }
            if unsafe { *((obj + 0x134) as *const u32) } == HASH_SP_SPACER_STACK {
                let par = unsafe { *((obj + 0x70) as *const usize) };
                if is_canon(par)
                    && is_mem(par + 0x134, 4, false)
                    && unsafe { *((par + 0x134) as *const u32) } == HASH_PAN_PROMPT_POS
                {
                    CACHED_SPACER.store(obj, Ordering::Release);
                    return Some(obj);
                }
            }
        }
    }
    None
}

unsafe fn set_prompt_strip_left(base: usize, layout_ok: bool, anchor_left: bool) -> bool {
    if !layout_ok {
        return false;
    }
    let Some(spacer) = (unsafe { find_button_prompts_spacer(base) }) else {
        return false;
    };
    if !is_mem(spacer + 0x30, 0x38, true) {
        return false;
    }
    let target_ha: i32 = if anchor_left { 0 } else { 2 }; // HALIGN_LEFT vs HALIGN_RIGHT
    let lm_ptr = (spacer + 0x30) as *mut f32;
    let rm_ptr = (spacer + 0x38) as *mut f32;
    let ha_ptr = (spacer + 0x60) as *mut i32;
    let cur_lm = unsafe { *lm_ptr };
    let cur_rm = unsafe { *rm_ptr };
    let cur_ha = unsafe { *ha_ptr };
    let mut changed = false;
    if cur_ha != target_ha || cur_lm.abs() > 0.5 || cur_rm.abs() > 0.5 {
        unsafe {
            *ha_ptr = target_ha;
            *lm_ptr = 0.0;
            *rm_ptr = 0.0;
        }
        changed = true;
    }

    let mut pan_node: Option<usize> = None;
    let mut vb_node: Option<usize> = None;
    if is_mem(spacer + 0x70, 8, false) {
        let pan = unsafe { *((spacer + 0x70) as *const usize) };
        if is_canon(pan)
            && is_mem(pan + 0x134, 4, false)
            && is_mem(pan + 0x30, 0x38, true)
        {
            let pan_h = unsafe { *((pan + 0x134) as *const u32) };
            if pan_h == HASH_PAN_PROMPT_POS || pan_h == HASH_PAN_PROMPT_POS_LC {
                pan_node = Some(pan);
                let pan_target_lm: f32 = if anchor_left { 64.0 } else { 0.0 };
                let pan_target_rm: f32 = if anchor_left { 0.0 } else { 64.0 };
                let pan_lm_ptr = (pan + 0x30) as *mut f32;
                let pan_rm_ptr = (pan + 0x38) as *mut f32;
                let pan_ha_ptr = (pan + 0x60) as *mut i32;
                let pan_cur_lm = unsafe { *pan_lm_ptr };
                let pan_cur_rm = unsafe { *pan_rm_ptr };
                let pan_cur_ha = unsafe { *pan_ha_ptr };
                if pan_cur_ha != target_ha
                    || (pan_cur_lm - pan_target_lm).abs() > 0.5
                    || (pan_cur_rm - pan_target_rm).abs() > 0.5
                {
                    unsafe {
                        *pan_ha_ptr = target_ha;
                        *pan_lm_ptr = pan_target_lm;
                        *pan_rm_ptr = pan_target_rm;
                    }
                    changed = true;
                }
                if is_mem(pan + 0x70, 8, false) {
                    let vb = unsafe { *((pan + 0x70) as *const usize) };
                    if is_canon(vb)
                        && is_mem(vb + 0x134, 4, false)
                        && is_mem(vb + 0x60, 8, true)
                    {
                        let vb_h = unsafe { *((vb + 0x134) as *const u32) };
                        if vb_h == HASH_VB_PROMPTS || vb_h == HASH_VB_PROMPTS_LC {
                            vb_node = Some(vb);
                            let vb_ha_ptr = (vb + 0x60) as *mut i32;
                            if unsafe { *vb_ha_ptr } != target_ha {
                                unsafe { *vb_ha_ptr = target_ha };
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
    }

    if changed {
        unsafe {
            let inv: unsafe extern "win64" fn(usize) =
                std::mem::transmute(base + RVA_UI_INVALIDATE_LAYOUT);
            inv(spacer);
            if let Some(pan) = pan_node {
                inv(pan);
            }
            if let Some(vb) = vb_node {
                inv(vb);
            }
        }
    }
    let complete = pan_node.is_some() && vb_node.is_some();
    if !anchor_left && !complete {
        CACHED_SPACER.store(0, Ordering::Release);
    }
    anchor_left || complete
}

fn cycle_5step() {
    let cur = VOL_MILLI.load(Ordering::Relaxed);
    let next = if cur < 125 { 250 } else if cur < 375 { 500 } else if cur < 625 { 750 } else if cur < 875 { 1000 } else { 0 };
    if next > 0 { LAST_NONZERO.store(next, Ordering::Relaxed); }
    VOL_MILLI.store(next, Ordering::Release);
    VOL_DIRTY.store(true, Ordering::Release);
}

unsafe fn get_earbuds_emitter_if_equipped(base: usize) -> usize {
    if !is_mem(base + RVA_G_RADIO_AUDIO_ENTITY, 8, false) {
        return 0;
    }
    let g_radio = unsafe { *((base + RVA_G_RADIO_AUDIO_ENTITY) as *const usize) };
    if !is_canon(g_radio) || !is_mem(g_radio + 0xFA0, 16, false) {
        return 0;
    }
    let cap = unsafe { *((g_radio + 0xFA0) as *const u32) };
    let tbl = unsafe { *((g_radio + 0xFA8) as *const usize) };
    if cap == 0 || !is_canon(tbl) {
        return 0;
    }
    let f: unsafe extern "C" fn(u32, usize) -> usize =
        unsafe { std::mem::transmute(base + RVA_GET_EARBUDS_EMITTER) };
    let em = unsafe { f(cap, tbl) };
    if is_canon(em) && is_mem(em, 0x408, false) && unsafe { *((em + 0x3F4) as *const u32) } == 0xFFFF_FFFF {
        em
    } else {
        0
    }
}

/// Binary-verified helper: locates `SV_ContentList` (`0x36F9_5C45`) inside `fwuiSystemManager`
/// and returns `AudioMenuTray`'s `item_cnt` (`>= 15` on RADIO tab, `<= 10` on VEHICLE / ON DEMAND).
fn find_audio_menu_tray_item_count(base: usize) -> Option<i32> {
    const HASH_SV_CONTENT_LIST_CS: u32 = 0x36F9_5C45;
    const HASH_SV_CONTENT_LIST_LO: u32 = 0x029D_734B;
    const HASH_AUDIO_MENU_TRAY_CS: u32 = 0x5536_C725;
    const HASH_AUDIO_MENU_TRAY_LO: u32 = 0x7B4C_78D0;

    if !is_mem(base + RVA_GAME_UI_ROOT_PTR, 8, false) {
        return None;
    }
    let root_off = unsafe { *((base + RVA_GAME_UI_ROOT_PTR) as *const usize) };
    if !is_canon(root_off) {
        return None;
    }
    let sys_mgr = root_off.wrapping_add(FWUI_SYS_MGR_DELTA);
    if !is_mem(sys_mgr + 0x1C, 0x10, false) {
        return None;
    }
    let total = unsafe { *((sys_mgr + 0x1C) as *const u32) } as usize;
    let sys_arr = unsafe { *((sys_mgr + 0x20) as *const usize) };
    if total == 0 || total > 128 || !is_canon(sys_arr) || !is_mem(sys_arr, total * 8, false) {
        return None;
    }
    for si in 0..total {
        let sys = unsafe { *((sys_arr + si * 8) as *const usize) };
        if !is_canon(sys) || !is_mem(sys + 0x12E4, 0x20, false) {
            continue;
        }
        let cnt = unsafe { *((sys + 0x12E4) as *const u32) } as usize;
        let arr = unsafe { *((sys + 0x12E8) as *const usize) };
        let flags = unsafe { *((sys + 0x12F8) as *const usize) };
        if cnt == 0 || cnt > 65_536 || !is_canon(arr) || !is_mem(arr, cnt * 8, false) {
            continue;
        }
        let flags_ok = is_canon(flags) && is_mem(flags, cnt, false);
        for i in 0..cnt {
            if flags_ok && (unsafe { *((flags + i) as *const u8) } & 4) != 0 {
                continue;
            }
            let obj = unsafe { *((arr + i * 8) as *const usize) };
            if !is_canon(obj) || !is_mem(obj, 0x140, false) {
                continue;
            }
            let h = unsafe { *((obj + 0x134) as *const u32) };
            if h != HASH_SV_CONTENT_LIST_CS && h != HASH_SV_CONTENT_LIST_LO {
                continue;
            }
            let beh_set = unsafe { *((obj + 0x78) as *const usize) };
            if !is_canon(beh_set) || !is_mem(beh_set, 0x10, false) {
                continue;
            }
            let b_arr = unsafe { *(beh_set as *const usize) };
            let b_cnt = unsafe { *((beh_set + 0x08) as *const u16) } as usize;
            if b_cnt == 0 || b_cnt > 64 || !is_canon(b_arr) || !is_mem(b_arr, b_cnt * 8, false) {
                continue;
            }
            for j in 0..b_cnt {
                let beh = unsafe { *((b_arr + j * 8) as *const usize) };
                if !is_canon(beh) || !is_mem(beh, 0x1B8, false) {
                    continue;
                }
                let nav_id = unsafe { *((beh + 0x1AC) as *const u32) };
                if nav_id == HASH_AUDIO_MENU_TRAY_CS || nav_id == HASH_AUDIO_MENU_TRAY_LO {
                    return Some(unsafe { *((beh + 0x1A8) as *const u32) } as i32);
                }
            }
        }
    }
    None
}

/// Returns `(quick_select_open, is_radio_tab_open)`:
/// - `quick_select_open`: true while `hud_quick_select` (`0x2C79_0E9C`) is open.
/// - `is_radio_tab_open`: true ONLY on the `RADIO` tab of `inventory_audio_menu` (`0x9A00_EF05`),
///   rejecting the `VEHICLE` options tab, `ON DEMAND` podcasts tab, tracklist overlay, and weapon/trunk wheels.
fn query_radio_wheel_state(base: usize) -> (bool, bool) {
    const RVA_UI_HUD_MGR_PTR: usize = 0x0999_ABD8;
    const RVA_HUD_STD_STATE_VFN: usize = 0x04DF_8430;
    const HUD_QUICK_SELECT: u32 = 0x2C79_0E9C;
    const ACT_INVENTORY_AUDIO_MENU: u32 = 0x9A00_EF05;

    if !is_canon(base) || !is_mem(base + RVA_UI_HUD_MGR_PTR, 8, false) {
        return (false, false);
    }
    let mgr = unsafe { *((base + RVA_UI_HUD_MGR_PTR) as *const usize) };
    if !is_canon(mgr) || !is_mem(mgr + 0x20, 0x10, false) {
        return (false, false);
    }
    let data = unsafe { *((mgr + 0x20) as *const usize) };
    let count = unsafe { *((mgr + 0x28) as *const u16) } as usize;
    if count == 0 || count > 2048 || !is_canon(data) || !is_mem(data, count * 16, false) {
        return (false, false);
    }
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1);
        let h = unsafe { *((data + mid * 16) as *const u32) };
        if h < HUD_QUICK_SELECT {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo >= count {
        return (false, false);
    }
    let entry = data + lo * 16;
    if unsafe { *(entry as *const u32) } != HUD_QUICK_SELECT {
        return (false, false);
    }
    let comp = unsafe { *((entry + 0x08) as *const usize) };
    if !is_canon(comp) || !is_mem(comp, 0x40, false) {
        return (false, false);
    }
    let vtbl = unsafe { *(comp as *const usize) };
    if !is_canon(vtbl) || !is_mem(vtbl + 0x28, 8, false) {
        return (false, false);
    }
    if unsafe { *((vtbl + 0x28) as *const usize) } != base + RVA_HUD_STD_STATE_VFN {
        return (false, false);
    }
    let open = unsafe { *((comp + 0x3A) as *const u8) == 2 && *((comp + 0x38) as *const u16) == 0 };
    if !open {
        return (false, false);
    }
    let stack = unsafe { *((comp + 0x20) as *const usize) };
    let fallback = unsafe { *((comp + 0x30) as *const u32) };
    let activity_hash = if is_canon(stack) && is_mem(stack + 0x04, 12, false) {
        let cnt = unsafe { *((stack + 0x04) as *const u32) } as usize;
        if cnt > 0 && cnt <= 64 {
            let arr = unsafe { *((stack + 0x08) as *const usize) };
            if is_canon(arr) && is_mem(arr + (cnt - 1) * 8, 8, false) {
                let top = unsafe { *((arr + (cnt - 1) * 8) as *const usize) };
                if is_canon(top) && is_mem(top + 0x08, 4, false) {
                    unsafe { *((top + 0x08) as *const u32) }
                } else {
                    fallback
                }
            } else {
                fallback
            }
        } else {
            fallback
        }
    } else {
        fallback
    };
    if activity_hash != ACT_INVENTORY_AUDIO_MENU {
        return (true, false);
    }
    if let Some(item_cnt) = find_audio_menu_tray_item_count(base) {
        return (true, item_cnt >= 15);
    }
    (true, true)
}

fn worker(base: usize) {
    unsafe { tls_ready(base) };
    let mut prev_mask = 0u32;
    let mut prev_vis = false;
    let mut prev_pct = 999i32;
    let mut horiz_handle: u32 = 0xFFFF_FFFF;
    let mut anchored_left = false;
    let orient_ok = is_mem(base + RVA_PROMPT_REG_ORIENTATION, 10, false)
        && is_mem(base + RVA_PROMPT_UNREG_ORIENTATION, 10, false)
        && unsafe {
            std::slice::from_raw_parts((base + RVA_PROMPT_REG_ORIENTATION) as *const u8, 10)
                == ENTRY_PROMPT_REG_ORIENTATION
                && std::slice::from_raw_parts((base + RVA_PROMPT_UNREG_ORIENTATION) as *const u8, 10)
                    == ENTRY_PROMPT_UNREG_ORIENTATION
        };
    let layout_ok = is_mem(base + RVA_UI_INVALIDATE_LAYOUT, 12, false)
        && unsafe {
            std::slice::from_raw_parts((base + RVA_UI_INVALIDATE_LAYOUT) as *const u8, 12)
                == ENTRY_UI_INVALIDATE_LAYOUT
        };

    while !SHUTDOWN.load(Ordering::Acquire) {
        let paused = is_mem(base + RVA_TIMER_PAUSE_COUNTS, 8, false)
            && unsafe { *((base + RVA_TIMER_PAUSE_COUNTS) as *const u64) } != 0;
        let veh = if is_mem(base + RVA_G_PLAYER_VEHICLE, 8, false) {
            unsafe { *((base + RVA_G_PLAYER_VEHICLE) as *const usize) }
        } else {
            0
        };
        let in_veh = is_canon(veh);
        let eb_em = if !in_veh && !paused {
            unsafe { get_earbuds_emitter_if_equipped(base) }
        } else {
            0
        };
        let has_earbuds = is_canon(eb_em);
        let can_control = in_veh || has_earbuds;

        if can_control && !paused {
            let em = if in_veh {
                let get_em: unsafe extern "C" fn(usize) -> usize =
                    unsafe { std::mem::transmute(base + RVA_GET_VEH_RADIO_EMITTER) };
                let e = unsafe { get_em(veh) };
                if is_canon(e) && is_mem(e, 0x3F0, false) && unsafe { *((e + 0x3E8) as *const usize) } == veh {
                    e
                } else {
                    0
                }
            } else {
                eb_em
            };
            if is_canon(em) && is_mem(em + 0x3B8, 4, true) {
                let target = VOL_MILLI.load(Ordering::Relaxed).clamp(0, 1000) as f32 / 1000.0;
                let dirty = VOL_DIRTY.load(Ordering::Acquire);
                if target < 0.999 || dirty {
                    let fade_state = unsafe { *((em + 0x390) as *const u32) };
                    let cur = unsafe { *((em + 0x3B8) as *const f32) };
                    if cur.is_finite() && ((fade_state == 4 && (cur - target).abs() > 0.002) || cur > target + 0.002) {
                        unsafe { *((em + 0x3B8) as *mut f32) = target };
                        if target >= 0.999 {
                            VOL_DIRTY.store(false, Ordering::Release);
                        }
                    } else if target >= 0.999 && cur.is_finite() && (cur - target).abs() <= 0.002 {
                        VOL_DIRTY.store(false, Ordering::Release);
                    }
                }
            }
        }

        let (_, radio_tab_open) = query_radio_wheel_state(base);
        let kbd_focused = is_focused() && !paused;
        let pad = if !paused { read_xinput(base) } else { 0 };
        let wheel_held = can_control && !paused && radio_tab_open;

        let p = unsafe { ensure_vol_prompt(base) };
        if is_canon(p) {
            let pct = ((VOL_MILLI.load(Ordering::Relaxed).clamp(0, 1000) + 5) / 10).clamp(0, 100);
            if pct != prev_pct {
                prev_pct = pct;
                let lbl = if pct == 0 {
                    "Radio Volume: Mute".to_string()
                } else {
                    format!("Radio Volume: {pct}%")
                };
                unsafe { set_prompt_text(base, p, &lbl) };
            }
            if wheel_held != prev_vis {
                prev_vis = wheel_held;
                unsafe {
                    set_prompt_flag(base, p, 0, wheel_held);
                    set_prompt_enabled(base, p, wheel_held);
                }
                if orient_ok && is_mem(base + RVA_PROMPT_GROUP_MGR_PTR, 8, false) {
                    let mgr = unsafe { *((base + RVA_PROMPT_GROUP_MGR_PTR) as *const usize) };
                    if is_canon(mgr) && is_mem(mgr + 0xB2A, 4, false) {
                        let _guard = SharedPromptGuard::lock();
                        if wheel_held && horiz_handle == 0xFFFF_FFFF {
                            let reg: unsafe extern "win64" fn(usize, u32) -> u32 =
                                unsafe { std::mem::transmute(base + RVA_PROMPT_REG_ORIENTATION) };
                            horiz_handle = unsafe { reg(mgr, 1) };
                        } else if !wheel_held && horiz_handle != 0xFFFF_FFFF {
                            let unreg: unsafe extern "win64" fn(usize, *mut u32) =
                                unsafe { std::mem::transmute(base + RVA_PROMPT_UNREG_ORIENTATION) };
                            unsafe { unreg(mgr, &mut horiz_handle) };
                            horiz_handle = 0xFFFF_FFFF;
                        }
                    }
                }
            }
            let want_left = wheel_held && in_veh;
            if want_left && !anchored_left {
                let _guard = SharedPromptGuard::lock();
                if unsafe { set_prompt_strip_left(base, layout_ok, true) } {
                    anchored_left = true;
                }
            } else if !want_left && anchored_left {
                let _guard = SharedPromptGuard::lock();
                if unsafe { set_prompt_strip_left(base, layout_ok, false) } {
                    anchored_left = false;
                }
            }
        }

        if can_control && !paused {
            let ctrl = kbd_focused
                && unsafe { GetAsyncKeyState(0x11) < 0 || GetAsyncKeyState(0xA2) < 0 || GetAsyncKeyState(0xA3) < 0 };
            let k_cyc = wheel_held && (pad & 0x8000) != 0;
            let k_up = ctrl && unsafe { GetAsyncKeyState(0x21) } < 0;   // Ctrl+PageUp
            let k_dn = ctrl && unsafe { GetAsyncKeyState(0x22) } < 0;   // Ctrl+PageDown
            let k_mute = ctrl && unsafe { GetAsyncKeyState(0x4D) } < 0; // Ctrl+M
            let mask = (k_cyc as u32) | ((k_up as u32) << 1) | ((k_dn as u32) << 2) | ((k_mute as u32) << 3);
            let rising = mask & !prev_mask;
            prev_mask = mask;
            if (rising & 1) != 0 {
                cycle_5step();
            } else if (rising & 2) != 0 {
                let v = (VOL_MILLI.load(Ordering::Relaxed) + 100).min(1000);
                LAST_NONZERO.store(v, Ordering::Relaxed);
                VOL_MILLI.store(v, Ordering::Release);
                VOL_DIRTY.store(true, Ordering::Release);
            } else if (rising & 4) != 0 {
                let v = (VOL_MILLI.load(Ordering::Relaxed) - 100).max(0);
                if v > 0 { LAST_NONZERO.store(v, Ordering::Relaxed); }
                VOL_MILLI.store(v, Ordering::Release);
                VOL_DIRTY.store(true, Ordering::Release);
            } else if (rising & 8) != 0 {
                let cur = VOL_MILLI.load(Ordering::Relaxed);
                if cur > 0 {
                    LAST_NONZERO.store(cur, Ordering::Relaxed);
                    VOL_MILLI.store(0, Ordering::Release);
                } else {
                    let r = LAST_NONZERO.load(Ordering::Relaxed).clamp(100, 1000);
                    VOL_MILLI.store(r, Ordering::Release);
                }
                VOL_DIRTY.store(true, Ordering::Release);
            }
        } else {
            prev_mask = 0;
        }
        unsafe { Sleep(30) };
    }

    // Cleanly hide prompt and release horizontal orientation refcount on worker exit
    let p = VOL_PROMPT.load(Ordering::Acquire);
    if is_canon(p) && prev_vis {
        unsafe {
            set_prompt_flag(base, p, 0, false);
            set_prompt_enabled(base, p, false);
        }
    }
    if anchored_left {
        let _guard = SharedPromptGuard::lock();
        let _ = unsafe { set_prompt_strip_left(base, layout_ok, false) };
    }
    if horiz_handle != 0xFFFF_FFFF && orient_ok && is_mem(base + RVA_PROMPT_GROUP_MGR_PTR, 8, false) {
        let mgr = unsafe { *((base + RVA_PROMPT_GROUP_MGR_PTR) as *const usize) };
        if is_canon(mgr) && is_mem(mgr + 0xB2A, 4, false) {
            let _guard = SharedPromptGuard::lock();
            let unreg: unsafe extern "win64" fn(usize, *mut u32) =
                unsafe { std::mem::transmute(base + RVA_PROMPT_UNREG_ORIENTATION) };
            unsafe { unreg(mgr, &mut horiz_handle) };
        }
    }
}

fn find_gtavi_image_base() -> usize {
    const RVA_VT_TEXT_OBJ: usize = 0x0650_1A20;
    const RVA_VT_TEXT_FIRST: usize = 0x0375_6740;
    let pid = unsafe { GetCurrentProcessId() };
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
    if snap.is_null() || snap == INVALID_HANDLE_VALUE {
        return 0;
    }
    let mut me: MODULEENTRY32W = unsafe { std::mem::zeroed() };
    me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
    let mut found = 0usize;
    if unsafe { Module32FirstW(snap, &mut me) } != 0 {
        loop {
            let base = me.modBaseAddr as usize;
            let size = me.modBaseSize as usize;
            if size >= 0x0700_0000
                && is_mem(base, 0x1000, false)
                && unsafe { std::ptr::read_unaligned(base as *const u16) } == 0x5A4D
                && is_mem(base + RVA_VT_TEXT_OBJ, 8, false)
                && unsafe { *((base + RVA_VT_TEXT_OBJ) as *const usize) } == base + RVA_VT_TEXT_FIRST
            {
                found = base;
                break;
            }
            if unsafe { Module32NextW(snap, &mut me) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snap) };
    found
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(hmod: HMODULE, reason: u32, _reserved: *mut c_void) -> i32 {
    match reason {
        DLL_PROCESS_ATTACH => {
            let mut pinned: HMODULE = std::ptr::null_mut();
            let _ = unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                    hmod as *const u16,
                    &mut pinned,
                )
            };
            let _ = std::thread::Builder::new()
                .name("gta_vi_radio_vol".to_string())
                .spawn(|| {
                    let _ = install_probe_handler();
                    for _ in 0..300 {
                        let base = find_gtavi_image_base();
                        if is_canon(base) {
                            worker(base);
                            remove_probe_handler();
                            return;
                        }
                        unsafe { Sleep(250) };
                    }
                    remove_probe_handler();
                });
        }
        DLL_PROCESS_DETACH => SHUTDOWN.store(true, Ordering::Release),
        _ => {}
    }
    1
}
