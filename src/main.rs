#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-el-symbols — ELF symbol CLI.
//!
//! Usage:
//!   sigmaos-el-symbols <file>            # summary
//!   sigmaos-el-symbols <file> imports    # undefined dynsym
//!   sigmaos-el-symbols <file> exports    # defined dynsym
//!   sigmaos-el-symbols <file> lookup <name>
//!   sigmaos-el-symbols <file> all        # full symtab

use elf_symbol_management as lib;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: sigmaos-el-symbols <file> [imports|exports|lookup <name>|all]");
        return ExitCode::from(2);
    }
    let path = Path::new(&args[1]);
    let Some(t) = lib::parse(path) else {
        eprintln!("{}: not an ELF file or unreadable", args[1]);
        return ExitCode::FAILURE;
    };
    match args.get(2).map(String::as_str).unwrap_or("summary") {
        "summary" | "info" => {
            println!("{}", args[1]);
            println!("  dynsym: {} symbol(s)", t.dynsym.len());
            println!("  symtab: {} symbol(s)", t.symtab.len());
            println!("  imports: {}", lib::undefined_imports(&t).len());
            println!("  exports: {}", lib::exports(&t).len());
            ExitCode::SUCCESS
        }
        "imports" => {
            for s in lib::undefined_imports(&t) {
                println!("{:6} {}", s.binding.label(), s.name);
            }
            ExitCode::SUCCESS
        }
        "exports" => {
            for s in lib::exports(&t) {
                println!(
                    "{:6} {:6} {:>8} {}",
                    s.binding.label(),
                    s.stype.label(),
                    s.size,
                    s.name
                );
            }
            ExitCode::SUCCESS
        }
        "lookup" => {
            let Some(name) = args.get(3) else {
                eprintln!("usage: sigmaos-el-symbols <file> lookup <name>");
                return ExitCode::from(2);
            };
            match lib::lookup(&t, name) {
                Some(s) => {
                    println!(
                        "{}: value=0x{:x} size={} {} {}",
                        s.name,
                        s.value,
                        s.size,
                        s.binding.label(),
                        s.stype.label()
                    );
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("{name}: not found");
                    ExitCode::FAILURE
                }
            }
        }
        "all" => {
            for s in t.symtab.iter().chain(t.dynsym.iter()) {
                println!(
                    "{:>4} {:6} {:6} {:>8} {:>4} {}",
                    s.index,
                    s.binding.label(),
                    s.stype.label(),
                    s.size,
                    s.section,
                    s.name
                );
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: sigmaos-el-symbols <file> [imports|exports|lookup <name>|all]");
            ExitCode::from(2)
        }
    }
}
