//! Thread call-stack resolution via `dbghelp.dll` (`StackWalk64` + `SymFromAddrW`)
//! and per-thread Suspend / Resume / Terminate controls.

use crate::actions::{ThreadAction, ThreadStackFrame};
use crate::win::process_ops::open_process_verified;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::OnceLock;
use tm_core::error::{Result, TmError};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FLAGS, GetThreadContext, IMAGEHLP_MODULEW64, STACKFRAME64,
    SymFunctionTableAccess64, SymGetModuleBase64,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{
    OpenThread, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, ResumeThread, SuspendThread,
    THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME, THREAD_TERMINATE,
    TerminateThread,
};
use windows::core::{PCWSTR, s, w};

const IMAGE_FILE_MACHINE_AMD64: u32 = 0x8664;
const CONTEXT_AMD64: u32 = 0x0010_0000;
const CONTEXT_CONTROL: u32 = CONTEXT_AMD64 | 0x0000_0001;
const CONTEXT_INTEGER: u32 = CONTEXT_AMD64 | 0x0000_0002;
const CONTEXT_SEGMENTS: u32 = CONTEXT_AMD64 | 0x0000_0004;
const CONTEXT_FLOATING_POINT: u32 = CONTEXT_AMD64 | 0x0000_0008;
const CONTEXT_ALL_AMD64: u32 =
    CONTEXT_CONTROL | CONTEXT_INTEGER | CONTEXT_SEGMENTS | CONTEXT_FLOATING_POINT;

const SYMOPT_UNDNAME: u32 = 0x0000_0002;
const SYMOPT_DEFERRED_LOADS: u32 = 0x0000_0004;
const MAX_FRAMES: usize = 64;

#[repr(C)]
struct SymbolInfoW {
    size_of_struct: u32,
    type_index: u32,
    reserved: [u64; 2],
    index: u32,
    size: u32,
    mod_base: u64,
    flags: u32,
    value: u64,
    address: u64,
    register: u32,
    scope: u32,
    tag: u32,
    name_len: u32,
    max_name_len: u32,
    name: [u16; 256],
}

type SymSetOptionsFn = unsafe extern "system" fn(u32) -> u32;
type SymInitializeWFn = unsafe extern "system" fn(HANDLE, PCWSTR, i32) -> i32;
type SymCleanupFn = unsafe extern "system" fn(HANDLE) -> i32;
type SymFromAddrWFn = unsafe extern "system" fn(HANDLE, u64, *mut u64, *mut SymbolInfoW) -> i32;
type SymGetModuleInfoW64Fn = unsafe extern "system" fn(HANDLE, u64, *mut IMAGEHLP_MODULEW64) -> i32;
type StackWalk64Fn = unsafe extern "system" fn(
    u32,
    HANDLE,
    HANDLE,
    *mut STACKFRAME64,
    *mut c_void,
    *const c_void,
    *const c_void,
    *const c_void,
    *const c_void,
) -> i32;

struct DbgHelp {
    sym_set_options: SymSetOptionsFn,
    sym_initialize_w: SymInitializeWFn,
    sym_cleanup: SymCleanupFn,
    sym_from_addr_w: SymFromAddrWFn,
    sym_get_module_info_w64: SymGetModuleInfoW64Fn,
    stack_walk_64: StackWalk64Fn,
    func_table_access: *const c_void,
    get_module_base: *const c_void,
}

unsafe impl Send for DbgHelp {}
unsafe impl Sync for DbgHelp {}

fn dbghelp() -> Option<&'static DbgHelp> {
    static INSTANCE: OnceLock<Option<DbgHelp>> = OnceLock::new();
    INSTANCE
        .get_or_init(|| unsafe {
            let lib = LoadLibraryW(w!("dbghelp.dll")).ok()?;
            let sym_set_options = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                SymSetOptionsFn,
            >(GetProcAddress(lib, s!("SymSetOptions"))?);
            let sym_initialize_w = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                SymInitializeWFn,
            >(GetProcAddress(lib, s!("SymInitializeW"))?);
            let sym_cleanup = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                SymCleanupFn,
            >(GetProcAddress(lib, s!("SymCleanup"))?);
            let sym_from_addr_w = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                SymFromAddrWFn,
            >(GetProcAddress(lib, s!("SymFromAddrW"))?);
            let sym_get_module_info_w64 =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, SymGetModuleInfoW64Fn>(
                    GetProcAddress(lib, s!("SymGetModuleInfoW64"))?,
                );
            let stack_walk_64 = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                StackWalk64Fn,
            >(GetProcAddress(lib, s!("StackWalk64"))?);
            let func_table_access = SymFunctionTableAccess64 as *const c_void;
            let get_module_base = SymGetModuleBase64 as *const c_void;
            Some(DbgHelp {
                sym_set_options,
                sym_initialize_w,
                sym_cleanup,
                sym_from_addr_w,
                sym_get_module_info_w64,
                stack_walk_64,
                func_table_access,
                get_module_base,
            })
        })
        .as_ref()
}

pub fn resolve_thread_callstack(
    pid: u32,
    expected_start_epoch_s: Option<i64>,
    tid: u32,
) -> Result<Vec<ThreadStackFrame>> {
    let dbg = dbghelp().ok_or(TmError::Unsupported("dbghelp.dll unavailable"))?;
    let proc_handle = open_process_verified(
        pid,
        PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
        expected_start_epoch_s,
    )?;

    let thread_handle = unsafe {
        OpenThread(
            THREAD_GET_CONTEXT | THREAD_SUSPEND_RESUME | THREAD_QUERY_INFORMATION,
            false,
            tid,
        )
    }
    .map_err(|e| {
        unsafe {
            let _ = CloseHandle(proc_handle);
        }
        TmError::platform("OpenThread", e.to_string())
    })?;

    let is_self_thread = pid == std::process::id();
    if !is_self_thread {
        unsafe {
            SuspendThread(thread_handle);
        }
    }

    #[repr(align(16))]
    struct AlignedContext(CONTEXT);
    let mut ctx: AlignedContext = unsafe { zeroed() };
    ctx.0.ContextFlags = CONTEXT_FLAGS(CONTEXT_ALL_AMD64);
    let ctx_res = unsafe { GetThreadContext(thread_handle, &mut ctx.0) };

    if !is_self_thread {
        unsafe {
            ResumeThread(thread_handle);
        }
    }

    if let Err(e) = ctx_res {
        unsafe {
            let _ = CloseHandle(thread_handle);
            let _ = CloseHandle(proc_handle);
        }
        return Err(TmError::platform("GetThreadContext", e.to_string()));
    }

    unsafe {
        (dbg.sym_set_options)(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
        (dbg.sym_initialize_w)(proc_handle, PCWSTR::null(), 1);
    }

    let mut frame: STACKFRAME64 = unsafe { zeroed() };
    frame.AddrPC.Offset = ctx.0.Rip;
    frame.AddrPC.Mode = windows::Win32::System::Diagnostics::Debug::AddrModeFlat;
    frame.AddrFrame.Offset = ctx.0.Rbp;
    frame.AddrFrame.Mode = windows::Win32::System::Diagnostics::Debug::AddrModeFlat;
    frame.AddrStack.Offset = ctx.0.Rsp;
    frame.AddrStack.Mode = windows::Win32::System::Diagnostics::Debug::AddrModeFlat;

    let mut frames = Vec::new();
    for idx in 0..MAX_FRAMES {
        let ok = unsafe {
            (dbg.stack_walk_64)(
                IMAGE_FILE_MACHINE_AMD64,
                proc_handle,
                thread_handle,
                &mut frame,
                (&raw mut ctx.0).cast(),
                std::ptr::null(),
                dbg.func_table_access,
                dbg.get_module_base,
                std::ptr::null(),
            )
        };
        if ok == 0 || frame.AddrPC.Offset == 0 {
            break;
        }

        let mut mod_info: IMAGEHLP_MODULEW64 = unsafe { zeroed() };
        mod_info.SizeOfStruct = size_of::<IMAGEHLP_MODULEW64>() as u32;
        let module = if unsafe {
            (dbg.sym_get_module_info_w64)(proc_handle, frame.AddrPC.Offset, &mut mod_info)
        } != 0
        {
            let nul = mod_info
                .ModuleName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mod_info.ModuleName.len());
            String::from_utf16_lossy(&mod_info.ModuleName[..nul])
        } else {
            String::new()
        };

        let mut sym: SymbolInfoW = unsafe { zeroed() };
        sym.size_of_struct = 88; // offsetof(SYMBOL_INFOW, Name)
        sym.max_name_len = 255;
        let mut disp = 0u64;
        let symbol = if unsafe {
            (dbg.sym_from_addr_w)(proc_handle, frame.AddrPC.Offset, &mut disp, &mut sym)
        } != 0
        {
            let len = (sym.name_len as usize).min(sym.name.len());
            String::from_utf16_lossy(&sym.name[..len])
        } else {
            String::new()
        };

        frames.push(ThreadStackFrame {
            index: idx,
            ip: frame.AddrPC.Offset,
            sp: frame.AddrStack.Offset,
            module,
            symbol,
            displacement: disp,
        });
    }

    unsafe {
        (dbg.sym_cleanup)(proc_handle);
        let _ = CloseHandle(thread_handle);
        let _ = CloseHandle(proc_handle);
    }
    Ok(frames)
}

pub fn control_thread(
    pid: u32,
    expected_start_epoch_s: Option<i64>,
    tid: u32,
    action: ThreadAction,
) -> Result<()> {
    // Verify PID identity before acting on one of its threads.
    let proc_handle =
        open_process_verified(pid, PROCESS_QUERY_INFORMATION, expected_start_epoch_s)?;
    unsafe {
        let _ = CloseHandle(proc_handle);
    }

    let access = match action {
        ThreadAction::Suspend | ThreadAction::Resume => THREAD_SUSPEND_RESUME,
        ThreadAction::Terminate => THREAD_TERMINATE,
    };
    let th = unsafe { OpenThread(access, false, tid) }
        .map_err(|e| TmError::platform("OpenThread", e.to_string()))?;

    let res = unsafe {
        match action {
            ThreadAction::Suspend => {
                let prev = SuspendThread(th);
                if prev == u32::MAX {
                    Err(TmError::platform(
                        "SuspendThread",
                        std::io::Error::last_os_error().to_string(),
                    ))
                } else {
                    Ok(())
                }
            }
            ThreadAction::Resume => {
                let prev = ResumeThread(th);
                if prev == u32::MAX {
                    Err(TmError::platform(
                        "ResumeThread",
                        std::io::Error::last_os_error().to_string(),
                    ))
                } else {
                    Ok(())
                }
            }
            ThreadAction::Terminate => TerminateThread(th, 1)
                .map_err(|e| TmError::platform("TerminateThread", e.to_string())),
        }
    };

    unsafe {
        let _ = CloseHandle(th);
    }
    res
}
