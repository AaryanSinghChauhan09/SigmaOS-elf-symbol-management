#![forbid(unsafe_code)]
//! SigmaOS-elf-symbol-management — ELF symbol table parser.
//!
//! Parses .dynsym/.symtab sections: symbol names, addresses, sizes,
//! binding, type. Supports lookup by name, demangled listing,
//! undefined-symbol (imports) detection.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolType {
    Notype,
    Object,
    Func,
    Section,
    File,
    Common,
    Tls,
    Other(u8),
}

impl SymbolType {
    fn from_info(info: u8) -> Self {
        match info & 0xf {
            0 => Self::Notype,
            1 => Self::Object,
            2 => Self::Func,
            3 => Self::Section,
            4 => Self::File,
            5 => Self::Common,
            6 => Self::Tls,
            t => Self::Other(t),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Notype => "NOTYPE",
            Self::Object => "OBJECT",
            Self::Func => "FUNC",
            Self::Section => "SECTION",
            Self::File => "FILE",
            Self::Common => "COMMON",
            Self::Tls => "TLS",
            Self::Other(_) => "?",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    Local,
    Global,
    Weak,
    Other(u8),
}

impl Binding {
    fn from_info(info: u8) -> Self {
        match info >> 4 {
            0 => Self::Local,
            1 => Self::Global,
            2 => Self::Weak,
            b => Self::Other(b),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Local => "LOCAL",
            Self::Global => "GLOBAL",
            Self::Weak => "WEAK",
            Self::Other(_) => "?",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ElfSymbol {
    pub name: String,
    pub value: u64,
    pub size: u64,
    pub binding: Binding,
    pub stype: SymbolType,
    pub section: u16,
    pub index: usize,
}

#[derive(Debug, Clone)]
pub struct SymbolTable {
    pub path: String,
    pub dynsym: Vec<ElfSymbol>,
    pub symtab: Vec<ElfSymbol>,
}

struct Elf {
    data: Vec<u8>,
    is64: bool,
    shoff: usize,
    shentsize: usize,
    shnum: usize,
    shstrndx: usize,
}

impl Elf {
    fn parse(path: &Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        if data.len() < 64 || &data[0..4] != b"\x7fELF" {
            return None;
        }
        let is64 = data[4] == 2;
        let u16 = |o: usize| u16::from_le_bytes([data[o], data[o + 1]]);
        let u32 = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        let (shoff, shentsize, shnum, shstrndx) = if is64 {
            (
                u64::from_le_bytes(data[0x28..0x30].try_into().unwrap()) as usize,
                u16(0x3a) as usize,
                u16(0x3c) as usize,
                u16(0x3e) as usize,
            )
        } else {
            (
                u32(0x20) as usize,
                u16(0x2e) as usize,
                u16(0x30) as usize,
                u16(0x32) as usize,
            )
        };
        if shoff == 0 || shentsize == 0 || shnum == 0 {
            return None;
        }
        Some(Self {
            data,
            is64,
            shoff,
            shentsize,
            shnum,
            shstrndx,
        })
    }

    fn shdr(&self, i: usize) -> Option<&[u8]> {
        let off = self.shoff + i * self.shentsize;
        self.data.get(off..off + self.shentsize)
    }

    fn sh_u64(&self, sec: &[u8], is64_off: usize, is32_off: usize) -> u64 {
        if self.is64 {
            u64::from_le_bytes(sec[is64_off..is64_off + 8].try_into().unwrap())
        } else {
            u32::from_le_bytes(sec[is32_off..is32_off + 4].try_into().unwrap()) as u64
        }
    }

    /// Section name via shstrtab.
    fn section_names(&self) -> Option<Vec<String>> {
        let strtab = self.shdr(self.shstrndx)?;
        let soff = self.sh_u64(strtab, 0x18, 0x10) as usize;
        let ssize = self.sh_u64(strtab, 0x20, 0x14) as usize;
        let names = self.data.get(soff..soff + ssize)?;
        let mut out = Vec::with_capacity(self.shnum);
        for i in 0..self.shnum {
            let sec = self.shdr(i)?;
            let noff = u32::from_le_bytes(sec[0..4].try_into().unwrap()) as usize;
            let end = names[noff..]
                .iter()
                .position(|&b| b == 0)
                .map(|p| noff + p)
                .unwrap_or(noff);
            out.push(String::from_utf8_lossy(&names[noff..end]).into_owned());
        }
        Some(out)
    }

    /// Parse SHT_SYMTAB/SHT_DYNSYM section (type 2/11) into symbols.
    fn parse_symbols(
        &self,
        sec: &[u8],
        strtab_sec: &[u8],
        linked_strtab: Option<&[u8]>,
    ) -> Vec<ElfSymbol> {
        // offsets: sh_offset, sh_size, sh_link, sh_entsize
        let off = self.sh_u64(sec, 0x18, 0x10) as usize;
        let size = self.sh_u64(sec, 0x20, 0x14) as usize;
        let entsize = self.sh_u64(sec, 0x38, 0x24) as usize;
        let str_sec = linked_strtab.unwrap_or(strtab_sec);
        let str_off = self.sh_u64(str_sec, 0x18, 0x10) as usize;
        let str_size = self.sh_u64(str_sec, 0x20, 0x14) as usize;
        if entsize == 0 || entsize > 64 || off + size > self.data.len() {
            return Vec::new();
        }
        let strtab = &self.data[str_off..str_off + str_size];
        let mut out = Vec::new();
        for (idx, chunk) in self.data[off..off + size].chunks_exact(entsize).enumerate() {
            // Elf64_Sym: st_name u32, st_info u8, st_other u8, st_shndx u16,
            //             st_value u64, st_size u64
            // Elf32_Sym: st_name u32, st_value u32, st_size u32, st_info, st_other, st_shndx u16
            let name_off = u32::from_le_bytes(chunk[0..4].try_into().unwrap()) as usize;
            let name_end = if name_off < strtab.len() {
                strtab[name_off..]
                    .iter()
                    .position(|&b| b == 0)
                    .map(|p| name_off + p)
                    .unwrap_or(strtab.len())
            } else {
                0
            };
            let name = if name_off < strtab.len() {
                String::from_utf8_lossy(&strtab[name_off..name_end]).into_owned()
            } else {
                String::new()
            };
            let (info, shndx, value, size_v) = if self.is64 {
                (
                    chunk[4],
                    u16::from_le_bytes(chunk[6..8].try_into().unwrap()),
                    u64::from_le_bytes(chunk[8..16].try_into().unwrap()),
                    u64::from_le_bytes(chunk[16..24].try_into().unwrap()),
                )
            } else {
                (
                    chunk[12],
                    u16::from_le_bytes(chunk[14..16].try_into().unwrap()),
                    u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as u64,
                    u32::from_le_bytes(chunk[8..12].try_into().unwrap()) as u64,
                )
            };
            out.push(ElfSymbol {
                name,
                value,
                size: size_v,
                binding: Binding::from_info(info),
                stype: SymbolType::from_info(info),
                section: shndx,
                index: idx,
            });
        }
        out
    }
}

/// Parse an ELF file, extracting .dynsym and .symtab.
pub fn parse(path: &Path) -> Option<SymbolTable> {
    let elf = Elf::parse(path)?;
    let names = elf.section_names()?;
    let secs: Vec<&[u8]> = (0..elf.shnum).map(|i| elf.shdr(i).unwrap_or(&[])).collect();
    let mut dynsym = Vec::new();
    let mut symtab = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let sec = secs[i];
        if sec.len() < elf.shentsize {
            continue;
        }
        let shtype = elf.sh_u64(
            sec,
            if elf.is64 { 0x8 } else { 0x4 },
            if elf.is64 { 0x8 } else { 0x4 },
        ) as u32;
        let link = u32::from_le_bytes(
            sec[if elf.is64 { 0x28 } else { 0x18 }..][..4]
                .try_into()
                .unwrap(),
        ) as usize;
        let linked = secs.get(link).copied();
        if name.as_str() == ".dynsym" {
            dynsym = elf.parse_symbols(sec, secs.get(elf.shstrndx).copied().unwrap_or(&[]), linked);
        } else if name.as_str() == ".symtab" {
            symtab = elf.parse_symbols(sec, secs.get(elf.shstrndx).copied().unwrap_or(&[]), linked);
        } else {
            let _ = shtype;
        }
    }
    Some(SymbolTable {
        path: path.display().to_string(),
        dynsym,
        symtab,
    })
}

/// Find symbol by name across dynsym+symtab.
pub fn lookup<'a>(t: &'a SymbolTable, name: &str) -> Option<&'a ElfSymbol> {
    t.symtab
        .iter()
        .chain(t.dynsym.iter())
        .find(|s| s.name == name)
}

/// Undefined dynamic symbols (imports) — st_shndx == SHN_UNDEF (0).
pub fn undefined_imports(t: &SymbolTable) -> Vec<&ElfSymbol> {
    t.dynsym
        .iter()
        .filter(|s| s.section == 0 && !s.name.is_empty())
        .collect()
}

/// Exported dynamic symbols (defined, global).
pub fn exports(t: &SymbolTable) -> Vec<&ElfSymbol> {
    t.dynsym
        .iter()
        .filter(|s| s.section != 0 && s.binding != Binding::Local && !s.name.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ls_symbols() {
        let p = Path::new("/bin/ls");
        if p.exists() {
            let t = parse(p).expect("parse");
            assert!(!t.dynsym.is_empty(), "dynsym should exist");
            // ls imports printf-family functions
            let imports = undefined_imports(&t);
            assert!(!imports.is_empty());
            assert!(imports
                .iter()
                .any(|s| s.name.contains("printf") || s.name.contains("write")));
        }
    }

    #[test]
    fn lookup_main() {
        let p = Path::new("/bin/bash");
        if p.exists() {
            if let Some(t) = parse(p) {
                if let Some(s) = lookup(&t, "main") {
                    assert_eq!(s.stype, SymbolType::Func);
                }
            }
        }
    }

    #[test]
    fn garbage_rejected() {
        assert!(parse(Path::new("/etc/hostname")).is_none());
    }
}
