//! ArduPilot crash dumps (`@SYS/crash_dump.bin`): the CrashCatcher v3 format the firmware writes when the
//! processor faults (libraries/AP_HAL_ChibiOS/CrashCatcher.cpp). The registers, the fault status words and the
//! words on the stack come from the dump alone; function names and source lines need the ELF of the exact build.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FAULT_STATUS: u32 = 0xE000_ED28;
const OVERFLOW_MARKER: [u8; 4] = [0xAC, 0xCE, 0x55, 0xED];
const CORE_NAMES: [&str; 20] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp", "lr", "pc", "xpsr", "msp", "psp",
    "exc_psr",
];

pub struct Region {
    pub start: u32,
    pub data: Vec<u8>,
}

pub struct Dump {
    pub regs: [u32; 20],
    pub fpu: bool,
    pub regions: Vec<Region>,
    /// CFSR, HFSR, DFSR, MMFAR, BFAR.
    pub fault: Option<[u32; 5]>,
    pub stack_overflow: bool,
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
}

pub fn parse(bytes: &[u8]) -> Result<Dump, String> {
    if bytes.len() < 8 || bytes[0] != b'c' || bytes[1] != b'C' {
        return Err("Not a CrashCatcher dump: the file does not start with cC".into());
    }
    if bytes[2] != 3 {
        return Err(format!("CrashCatcher dump version {}.{} is not known; this reader knows 3.x", bytes[2], bytes[3]));
    }
    let flags = word(bytes, 4).unwrap_or(0);
    let mut at = 8;
    let mut regs = [0u32; 20];
    for reg in regs.iter_mut() {
        *reg = word(bytes, at).ok_or("The dump ends inside the registers")?;
        at += 4;
    }
    let fpu = flags & 1 != 0;
    if fpu {
        at += 33 * 4;
    }
    let mut regions = Vec::new();
    let mut fault = None;
    let mut stack_overflow = false;
    while at + 8 <= bytes.len() {
        let (Some(start), Some(end)) = (word(bytes, at), word(bytes, at + 4)) else { break };
        // Erased flash after the dump, or a broken header.
        if start == u32::MAX || end <= start || (end - start) as usize > bytes.len() {
            if bytes[at..at + 4] == OVERFLOW_MARKER {
                stack_overflow = true;
            }
            break;
        }
        at += 8;
        let len = (end - start) as usize;
        let data = bytes.get(at..(at + len).min(bytes.len())).unwrap_or(&[]).to_vec();
        at += len;
        if start == FAULT_STATUS && data.len() >= 20 {
            let mut f = [0u32; 5];
            for (i, v) in f.iter_mut().enumerate() {
                *v = word(&data, i * 4).unwrap_or(0);
            }
            fault = Some(f);
            // The fault status words are the last region; only the overflow marker can follow.
            break;
        } else {
            regions.push(Region { start, data });
        }
    }
    if at + 4 <= bytes.len() && bytes[at..at + 4] == OVERFLOW_MARKER {
        stack_overflow = true;
    }
    Ok(Dump { regs, fpu, regions, fault, stack_overflow })
}

fn exception_name(n: u32) -> &'static str {
    match n {
        2 => "NMI",
        3 => "HardFault",
        4 => "MemManage",
        5 => "BusFault",
        6 => "UsageFault",
        11 => "SVCall",
        12 => "DebugMonitor",
        14 => "PendSV",
        15 => "SysTick",
        0 => "thread mode",
        _ => "interrupt",
    }
}

/// The fault status bits set, in ARMv7-M terms (CFSR = MMFSR | BFSR | UFSR, then HFSR).
fn fault_bits(cfsr: u32, hfsr: u32) -> Vec<&'static str> {
    let table: [(u32, &str); 19] = [
        (1 << 0, "IACCVIOL: instruction fetch from a protected or non-executable address"),
        (1 << 1, "DACCVIOL: data access to a protected address (MPU)"),
        (1 << 3, "MUNSTKERR: MPU fault while unstacking on exception return"),
        (1 << 4, "MSTKERR: MPU fault while stacking on exception entry (stack overflow likely)"),
        (1 << 5, "MLSPERR: MPU fault during lazy FPU state save"),
        (1 << 8, "IBUSERR: bus error on instruction fetch"),
        (1 << 9, "PRECISERR: precise data bus error; BFAR holds the address"),
        (1 << 10, "IMPRECISERR: imprecise data bus error; the PC is after the faulting store"),
        (1 << 11, "UNSTKERR: bus error while unstacking on exception return"),
        (1 << 12, "STKERR: bus error while stacking on exception entry (stack overflow likely)"),
        (1 << 13, "LSPERR: bus error during lazy FPU state save"),
        (1 << 16, "UNDEFINSTR: undefined instruction"),
        (1 << 17, "INVSTATE: invalid EPSR state, such as a jump to an even address (a null or corrupt function pointer)"),
        (1 << 18, "INVPC: invalid PC load on exception return"),
        (1 << 19, "NOCP: coprocessor (FPU) access while it is disabled"),
        (1 << 24, "UNALIGNED: unaligned memory access"),
        (1 << 25, "DIVBYZERO: integer division by zero"),
        (0, ""),
        (0, ""),
    ];
    let mut out: Vec<&str> = table.iter().filter(|(bit, _)| *bit != 0 && cfsr & bit != 0).map(|(_, text)| *text).collect();
    if hfsr & (1 << 1) != 0 {
        out.push("VECTTBL: bus fault reading the vector table");
    }
    if hfsr & (1 << 30) != 0 {
        out.push("FORCED: a configurable fault escalated to HardFault");
    }
    if hfsr & (1 << 31) != 0 {
        out.push("DEBUGEVT: debug event");
    }
    out
}

/// Code addresses: internal flash on STM32 (0x08000000) and external flash (0x90000000).
fn is_code(addr: u32) -> bool {
    (0x0800_0000..0x0820_0000).contains(&addr) || (0x9000_0000..0x9400_0000).contains(&addr)
}

/// Words on the stack above SP that look like Thumb return addresses (odd, in code), nearest first.
fn stack_candidates(dump: &Dump, limit: usize) -> Vec<u32> {
    let sp = dump.regs[13];
    let Some(region) = dump.regions.iter().find(|r| sp >= r.start && sp < r.start + r.data.len() as u32) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut at = ((sp - region.start) as usize) & !3;
    while at + 4 <= region.data.len() && out.len() < limit {
        let v = word(&region.data, at).unwrap_or(0);
        if v & 1 == 1 && is_code(v & !1) && !out.contains(&(v & !1)) {
            out.push(v & !1);
        }
        at += 4;
    }
    out
}

pub struct Symbols {
    loader: addr2line::Loader,
}

impl Symbols {
    pub fn open(path: &Path) -> Result<Self, String> {
        addr2line::Loader::new(path).map(|loader| Symbols { loader }).map_err(|e| format!("ELF could not be read: {e}"))
    }

    /// Function and source line for a code address.
    pub fn at(&self, addr: u32) -> Value {
        let addr = u64::from(addr & !1);
        let function = self.loader.find_symbol(addr).map(|s| addr2line::demangle_auto(s.into(), None).into_owned());
        let place = self.loader.find_location(addr).ok().flatten().map(|loc| {
            let file = loc.file.unwrap_or("").replace('\\', "/");
            // Paths from the build machine: from libraries/ or the vehicle directory on.
            let short = ["/libraries/", "/ArduCopter/", "/ArduPlane/", "/Rover/", "/ArduSub/", "/modules/"]
                .iter()
                .find_map(|cut| file.find(cut).map(|i| file[i + 1..].to_string()))
                .unwrap_or(file);
            format!("{short}:{}", loc.line.unwrap_or(0))
        });
        json!({ "function": function, "source": place })
    }
}

fn hex(v: u32) -> String {
    format!("0x{v:08x}")
}

/// The dump read for a person or the assistant: exception, fault bits, registers, stack candidates, and
/// with `symbols` the function and line of each code address.
pub fn describe(dump: &Dump, symbols: Option<&Symbols>) -> Value {
    let r = &dump.regs;
    let exception = r[19] & 0x1ff;
    let (cfsr, hfsr, mmfar, bfar) = dump.fault.map(|f| (f[0], f[1], f[3], f[4])).unwrap_or((0, 0, 0, 0));
    let at = |addr: u32| {
        let mut v = json!({ "addr": hex(addr) });
        if let Some(sym) = symbols {
            if let (Some(obj), Value::Object(found)) = (v.as_object_mut(), sym.at(addr)) {
                obj.extend(found);
            }
        }
        v
    };
    let regs: serde_json::Map<String, Value> = CORE_NAMES.iter().zip(r.iter()).map(|(n, v)| (n.to_string(), json!(hex(*v)))).collect();
    let mut out = json!({
        "exception": exception_name(exception),
        "exception_number": exception,
        "fault": fault_bits(cfsr, hfsr),
        "cfsr": hex(cfsr),
        "hfsr": hex(hfsr),
        "pc": at(r[15]),
        "lr": at(r[14]),
        "registers": regs,
        "fpu_saved": dump.fpu,
        "crash_catcher_stack_overflow": dump.stack_overflow,
        "stack": stack_candidates(dump, 24).into_iter().map(at).collect::<Vec<_>>(),
        "regions": dump.regions.iter().map(|g| json!({ "start": hex(g.start), "bytes": g.data.len() })).collect::<Vec<_>>(),
        "symbols": symbols.is_some(),
    });
    if cfsr & (1 << 7) != 0 {
        out["mmfar"] = json!(hex(mmfar));
    }
    if cfsr & (1 << 15) != 0 {
        out["bfar"] = json!(hex(bfar));
    }
    out
}

/// The ELF saved next to an artifact in the firmware library: `firmware.elf` beside `firmware.apj`.
pub fn elf_beside(apj: &str) -> Option<PathBuf> {
    let path = Path::new(apj).parent()?.join("firmware.elf");
    path.is_file().then_some(path)
}

pub const NOTE: &str = "`exception` is the processor exception that caught the fault. `fault` lists the fault status bits that were set, with their ARMv7-M meaning. `pc` is the instruction that faulted (for an imprecise bus error it is after the faulting store). `lr` is the return address of the function the PC was in, unless that function had already pushed it. `stack` holds words on the stack above SP that look like return addresses, nearest first. Some are left over from earlier calls, so they are candidates, not a verified call chain. With `symbols: true` each address has `function` from the ELF of the running build; `source` (file and line) is present only when that build was made with debug symbols (`--debug-symbols`), which release and custom-server builds are not, so there it is null. With `symbols: false` that ELF is not on this computer: `elf_missing` says why, and the addresses are only numbers. `persistent` is `@SYS/persistent.parm`, the fault record the firmware keeps across the reset (thread name, fault line, fault address).";

/// The assistant's `crash_dump` tool: the bridge reads and decodes the dump on the linked board.
pub fn tool() -> Value {
    match crate::cli::http_get_timeout("/crashdump", 250) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| json!({ "ok": false, "error": "The bridge answered with something other than JSON" })),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}
