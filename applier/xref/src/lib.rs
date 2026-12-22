//! Finds functions and variables of libil2cpp that it does not export, by
//! following branches and addresses from a place that is known. xref_gen makes
//! the traces.

use anyhow::{Context, Result, anyhow, bail};
use bad64::{Imm, Instruction, Op, Operand};
use dlopen::raw::Library;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{LazyLock, OnceLock};

use tracing::debug;

#[cfg(feature = "metadata-roots")]
mod roots;

#[cfg(feature = "macros")]
pub use merge_xref_macros::proxy_codegen_api;
#[cfg(feature = "metadata-roots")]
pub use roots::initialize_roots;

static LIBIL2CPP: LazyLock<Library> = LazyLock::new(|| Library::open("libil2cpp.so").unwrap());

static DATA_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Where the traces are: `xref_gen.json`. It is read when the first symbol is
/// looked up.
pub fn set_data_path(path: PathBuf) {
    DATA_PATH.set(path).expect("the path is already set");
}

static XREF_DATA: LazyLock<XRefData> = LazyLock::new(|| {
    let path = DATA_PATH.get().expect("xref::set_data_path was not called");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
});
static XREF_ROOTS: OnceLock<HashMap<(String, String, String), Il2CppRoot>> = OnceLock::new();

#[derive(Debug)]
struct Il2CppRoot {
    method_pointer: Option<*const u32>,
    invoker: Option<*const u32>,
}

unsafe impl Send for Il2CppRoot {}
unsafe impl Sync for Il2CppRoot {}

#[derive(Deserialize, Debug)]
struct SymbolTrace {
    symbol: String,
    start: String,
    trace: String,
}

#[derive(Deserialize)]
struct XRefData {
    traces: Vec<SymbolTrace>,
}

unsafe fn load_ins(addr: *const u32) -> Result<Instruction> {
    unsafe {
        let data = addr.read();
        bad64::decode(data, addr as u64)
            .map_err(|err| anyhow!("decode error during xref walk: {}", err))
    }
}

pub fn get_data_symbol<T>(name: &str) -> Result<*mut T> {
    let symbol = get_symbol(name);
    unsafe { std::mem::transmute(symbol) }
}

fn get_root(namespace: &str, class: &str, method_name: &str) -> Result<&'static Il2CppRoot> {
    XREF_ROOTS
        .get()
        .context("il2cpp xref roots has not been initialized yet")?
        .get(&(
            namespace.to_string(),
            class.to_string(),
            method_name.to_string(),
        ))
        .context("could not find root")
}

pub fn get_symbol(name: &str) -> Result<*const ()> {
    let symbol_trace = XREF_DATA
        .traces
        .iter()
        .find(|st| st.symbol == name)
        .unwrap();

    let start: *const u32 = if symbol_trace.start.starts_with("il2cpp:") {
        let parts: Vec<&str> = symbol_trace.start.split(':').collect();
        let root = get_root(parts[1], parts[2], parts[3])?;
        root.method_pointer
            .context("root does not have method pointer")?
    } else if symbol_trace.start.starts_with("invoker:") {
        let parts: Vec<&str> = symbol_trace.start.split(':').collect();
        let root = get_root(parts[1], parts[2], parts[3])?;
        root.invoker.context("root does not have invoker pointer")?
    } else {
        unsafe { LIBIL2CPP.symbol(&symbol_trace.start)? }
    };

    let nums = symbol_trace
        .trace
        .split(|c| ('A'..='Z').contains(&c))
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<usize>());
    let ops = symbol_trace
        .trace
        .chars()
        .filter(|&c| char::is_alphabetic(c));

    let mut addr = start;
    for (op, num) in ops.zip(nums) {
        let num = num?;
        let mut count = 0;
        loop {
            let ins = unsafe { load_ins(addr)? };
            match ins.op() {
                Op::BL if op == 'L' => {
                    if count == num {
                        let to = match ins.operands()[0] {
                            Operand::Label(Imm::Unsigned(to)) => to,
                            _ => bail!("bl had wrong operand"),
                        };
                        addr = to as _;
                        break;
                    }
                    count += 1;
                }
                Op::B if op == 'B' => {
                    if count == num {
                        let to = match ins.operands()[0] {
                            Operand::Label(Imm::Unsigned(to)) => to,
                            _ => bail!("b had wrong operand"),
                        };
                        addr = to as _;
                        break;
                    }
                    count += 1;
                }
                Op::ADRP if op == 'P' => {
                    if count == num {
                        let (base, reg) = match ins.operands() {
                            [Operand::Reg { reg, .. }, Operand::Label(Imm::Unsigned(imm))] => {
                                (*imm, *reg)
                            }
                            _ => bail!("adrp had wrong operands"),
                        };
                        loop {
                            addr = unsafe { addr.offset(1) };
                            let ins = unsafe { load_ins(addr)? };
                            match (ins.op(), ins.operands()) {
                                (
                                    Op::LDR,
                                    [
                                        Operand::Reg { .. },
                                        Operand::MemOffset {
                                            reg: a,
                                            offset: Imm::Signed(imm),
                                            ..
                                        },
                                    ],
                                ) if reg == *a => {
                                    addr = ((base as i64) + imm) as _;
                                    break;
                                }
                                (
                                    Op::ADD,
                                    [
                                        Operand::Reg { .. },
                                        Operand::Reg { reg: a, .. },
                                        Operand::Imm64 {
                                            imm: Imm::Unsigned(imm),
                                            ..
                                        },
                                    ],
                                ) if reg == *a => {
                                    addr = (base + imm) as _;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        break;
                    }
                    count += 1;
                }
                _ => {}
            }
            addr = unsafe { addr.offset(1) };
        }
    }

    debug!("Found symbol {} at address {:?}", name, addr);

    Ok(addr as _)
}
