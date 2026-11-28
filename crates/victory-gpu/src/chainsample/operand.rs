//! The memory operand of an x86-64 instruction: enough of the encoding to
//! say where the instruction a thread stands at reads or writes. Not a
//! disassembler: prefixes, the opcode maps, ModRM, SIB and the displacement
//! are read; which operand is the destination comes from a table of the
//! common instructions, and what the table does not know is said to be
//! unknown rather than guessed.

/// What an instruction does with its memory operand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(super) enum Access {
    Read = 1,
    Write = 2,
    Both = 3,
    /// It has one; what is done with it is not in the table.
    Unknown = 0,
}

/// Where an instruction's memory operand lies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Operand {
    /// It has none (or one that is no access: an address taken, a hint).
    None,
    /// Relative to the instruction itself: the image's own data.
    Image(Access),
    /// Relative to the thread's block (a segment prefix).
    Thread,
    /// At an address.
    At(u64, Access),
    /// A string instruction: what it reads at, what it writes at.
    String(Option<u64>, Option<u64>),
    /// Not decoded.
    Unknown,
}

const RSI: usize = 6;
const RDI: usize = 7;

/// The memory operand of the instruction at the beginning of `code`, with
/// the general registers `regs` (in the encoding's order: rax, rcx, rdx,
/// rbx, rsp, rbp, rsi, rdi, r8..r15) as they are before it runs.
pub(super) fn operand(code: &[u8], regs: &[u64; 16]) -> Operand {
    let mut i = 0;
    let (mut segment, mut narrow, mut repeat) = (false, false, 0u8);
    // Legacy prefixes.
    loop {
        match code.get(i) {
            Some(0x26 | 0x2e | 0x36 | 0x3e | 0x66 | 0xf0) => {}
            Some(0x64 | 0x65) => segment = true,
            Some(0x67) => narrow = true,
            Some(&b @ (0xf2 | 0xf3)) => repeat = b,
            _ => break,
        }
        i += 1;
        if i > 8 {
            return Operand::Unknown;
        }
    }
    // REX, or VEX (whose bits are REX's, inverted).
    let (mut rex_x, mut rex_b) = (0usize, 0usize);
    let mut vex = false;
    let mut map = 0u8;
    let Some(&first) = code.get(i) else {
        return Operand::Unknown;
    };
    let op = match first {
        0x40..=0x4f => {
            (rex_x, rex_b) = (usize::from(first >> 1 & 1), usize::from(first & 1));
            i += 1;
            match code.get(i) {
                Some(&0x0f) => {
                    i += 1;
                    two(code, &mut i, &mut map)
                }
                Some(&b) => {
                    i += 1;
                    Some(b)
                }
                None => None,
            }
        }
        0xc4 => {
            let (Some(&p1), Some(&p2), Some(&b)) = (code.get(i + 1), code.get(i + 2), code.get(i + 3)) else {
                return Operand::Unknown;
            };
            (rex_x, rex_b) = (usize::from(!p1 >> 6 & 1), usize::from(!p1 >> 5 & 1));
            map = match p1 & 31 {
                1 => 1,
                2 => 2,
                3 => 3,
                _ => return Operand::Unknown,
            };
            repeat = [0, 0, 0xf3, 0xf2][usize::from(p2 & 3)];
            vex = true;
            i += 4;
            Some(b)
        }
        0xc5 => {
            let (Some(&p), Some(&b)) = (code.get(i + 1), code.get(i + 2)) else {
                return Operand::Unknown;
            };
            map = 1;
            repeat = [0, 0, 0xf3, 0xf2][usize::from(p & 3)];
            vex = true;
            i += 3;
            Some(b)
        }
        // EVEX: not on the console's processor.
        0x62 => return Operand::Unknown,
        0x0f => {
            i += 1;
            two(code, &mut i, &mut map)
        }
        b => {
            i += 1;
            Some(b)
        }
    };
    let Some(op) = op else {
        return Operand::Unknown;
    };
    // Instructions without ModRM that touch memory all the same.
    if map == 0 {
        match op {
            0xa4 | 0xa5 => return Operand::String(Some(regs[RSI]), Some(regs[RDI])),
            0xa6 | 0xa7 | 0xac | 0xad => return Operand::String(Some(regs[RSI]), None),
            0xaa | 0xab => return Operand::String(None, Some(regs[RDI])),
            0xae | 0xaf => return Operand::String(Some(regs[RDI]), None),
            0xa0..=0xa3 => {
                let len = if narrow { 4 } else { 8 };
                let Some(bytes) = code.get(i..i + len) else {
                    return Operand::Unknown;
                };
                let mut at = [0u8; 8];
                at[..len].copy_from_slice(bytes);
                let access = if op < 0xa2 { Access::Read } else { Access::Write };
                return if segment { Operand::Thread } else { Operand::At(u64::from_le_bytes(at), access) };
            }
            _ => {}
        }
    }
    let modrm = code.get(i).copied();
    let reg = modrm.map_or(0, |m| m >> 3 & 7);
    let access = match map {
        0 => one(op, reg),
        1 => second(op, reg, repeat),
        2 => match op {
            0x2e | 0x2f | 0x8e if vex => Some(Access::Write),
            // Gathers: an index in a vector register.
            0x90..=0x93 if vex => Some(Access::Unknown),
            0xf1 if !vex && repeat != 0xf2 => Some(Access::Write),
            _ => Some(Access::Read),
        },
        _ => match op {
            0x14..=0x17 | 0x19 | 0x39 => Some(Access::Write),
            _ => Some(Access::Read),
        },
    };
    let Some(access) = access else {
        return Operand::None;
    };
    let Some(modrm) = modrm else {
        return Operand::Unknown;
    };
    let (mode, rm) = (modrm >> 6, usize::from(modrm & 7));
    if mode == 3 {
        return Operand::None;
    }
    i += 1;
    let mut at = 0u64;
    let mut wide = mode == 2;
    if rm == 4 {
        let Some(&sib) = code.get(i) else {
            return Operand::Unknown;
        };
        i += 1;
        let (scale, index, base) = (sib >> 6, usize::from(sib >> 3 & 7) | rex_x << 3, usize::from(sib & 7));
        if index != 4 {
            at = at.wrapping_add(regs[index] << scale);
        }
        if base == 5 && mode == 0 {
            wide = true;
        } else {
            at = at.wrapping_add(regs[base | rex_b << 3]);
        }
    } else if rm == 5 && mode == 0 {
        return Operand::Image(access);
    } else {
        at = regs[rm | rex_b << 3];
    }
    if wide {
        let Some(bytes) = code.get(i..i + 4) else {
            return Operand::Unknown;
        };
        at = at.wrapping_add(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as i64 as u64);
    } else if mode == 1 {
        let Some(&byte) = code.get(i) else {
            return Operand::Unknown;
        };
        at = at.wrapping_add(byte as i8 as i64 as u64);
    }
    if narrow {
        at &= 0xffff_ffff;
    }
    if segment {
        return Operand::Thread;
    }
    Operand::At(at, access)
}

/// The opcode behind `0f`: the map it lies in and the byte.
fn two(code: &[u8], i: &mut usize, map: &mut u8) -> Option<u8> {
    let b = *code.get(*i)?;
    *i += 1;
    match b {
        0x38 | 0x3a => {
            *map = if b == 0x38 { 2 } else { 3 };
            let b = *code.get(*i)?;
            *i += 1;
            Some(b)
        }
        _ => {
            *map = 1;
            Some(b)
        }
    }
}

/// What a one-byte opcode does with its memory operand (`None`: it has no
/// ModRM, or takes an address without touching it). `reg`: ModRM's middle.
fn one(op: u8, reg: u8) -> Option<Access> {
    Some(match op {
        0x00..=0x3f if op & 7 < 2 => {
            if op >> 3 == 7 {
                Access::Read
            } else {
                Access::Both
            }
        }
        0x00..=0x3f if op & 7 < 4 => Access::Read,
        0x63 | 0x69 | 0x6b => Access::Read,
        0x80..=0x83 => {
            if reg == 7 {
                Access::Read
            } else {
                Access::Both
            }
        }
        0x84 | 0x85 | 0x8a | 0x8b | 0x8e => Access::Read,
        0x86 | 0x87 => Access::Both,
        0x88 | 0x89 | 0x8c | 0x8f => Access::Write,
        0xc0 | 0xc1 | 0xd0..=0xd3 => Access::Both,
        0xc6 | 0xc7 => Access::Write,
        0xd8..=0xdf => Access::Unknown,
        0xf6 | 0xf7 => match reg {
            2 | 3 => Access::Both,
            _ => Access::Read,
        },
        0xfe => Access::Both,
        0xff => match reg {
            0 | 1 => Access::Both,
            _ => Access::Read,
        },
        _ => return None,
    })
}

/// The same for the map behind `0f`; `repeat`: the `f2`/`f3` prefix.
fn second(op: u8, reg: u8, repeat: u8) -> Option<Access> {
    Some(match op {
        // No ModRM.
        0x05..=0x09 | 0x0b | 0x0e | 0x30..=0x37 | 0x77 | 0x80..=0x8f | 0xa0..=0xa2 | 0xa8..=0xaa | 0xc8..=0xcf => return None,
        // Hints and long no-ops: no access.
        0x0d | 0x18..=0x1f => return None,
        0x00 | 0x01 => Access::Unknown,
        0x11 | 0x13 | 0x17 | 0x29 | 0x2b | 0x7f | 0xe7 | 0xc3 | 0x90..=0x9f | 0xd6 => Access::Write,
        0x7e => {
            if repeat == 0xf3 {
                Access::Read
            } else {
                Access::Write
            }
        }
        0xab | 0xb3 | 0xbb | 0xa4 | 0xa5 | 0xac | 0xad | 0xb0 | 0xb1 | 0xc0 | 0xc1 => Access::Both,
        0xc7 => {
            if reg == 1 {
                Access::Both
            } else {
                Access::Unknown
            }
        }
        0xba => {
            if reg == 4 {
                Access::Read
            } else {
                Access::Both
            }
        }
        0xae => match reg {
            0 | 3 | 4 | 6 => Access::Write,
            1 | 2 | 5 => Access::Read,
            _ => return None,
        },
        _ => Access::Read,
    })
}

#[cfg(test)]
mod tests {
    use super::{Access, Operand, operand};

    fn regs() -> [u64; 16] {
        // rax..rdi, r8..r15: each its number times 0x1000.
        std::array::from_fn(|i| (i as u64 + 1) * 0x1000)
    }

    #[test]
    fn loads_and_stores_say_where() {
        let r = regs();
        // mov rax, [rdi+0x10]
        assert_eq!(operand(&[0x48, 0x8b, 0x47, 0x10], &r), Operand::At(0x8010, Access::Read));
        // mov [r14], rax
        assert_eq!(operand(&[0x49, 0x89, 0x06], &r), Operand::At(0xf000, Access::Write));
        // mov byte ptr [rcx], 0
        assert_eq!(operand(&[0xc6, 0x01, 0x00], &r), Operand::At(0x2000, Access::Write));
        // add [rax], rcx; cmp [rax], rcx
        assert_eq!(operand(&[0x48, 0x01, 0x08], &r), Operand::At(0x1000, Access::Both));
        assert_eq!(operand(&[0x48, 0x39, 0x08], &r), Operand::At(0x1000, Access::Read));
        // movzx eax, byte ptr [rax+rcx]
        assert_eq!(operand(&[0x0f, 0xb6, 0x04, 0x08], &r), Operand::At(0x3000, Access::Read));
        // movups [rsp+0x20], xmm0
        assert_eq!(operand(&[0x0f, 0x11, 0x44, 0x24, 0x20], &r), Operand::At(0x5020, Access::Write));
        // movups xmm0, [r8+rax*8]
        assert_eq!(operand(&[0x41, 0x0f, 0x10, 0x04, 0xc0], &r), Operand::At(0x9000 + 0x8000, Access::Read));
        // mov eax, [0x1000] (no base, no index)
        assert_eq!(operand(&[0x8b, 0x04, 0x25, 0x00, 0x10, 0x00, 0x00], &r), Operand::At(0x1000, Access::Read));
        // mov rax, [rbx-8]; mov rax, [r13+0x100]
        assert_eq!(operand(&[0x48, 0x8b, 0x43, 0xf8], &r), Operand::At(0x3ff8, Access::Read));
        assert_eq!(operand(&[0x49, 0x8b, 0x85, 0x00, 0x01, 0x00, 0x00], &r), Operand::At(0xe100, Access::Read));
    }

    #[test]
    fn vector_forms_are_read_through_their_prefix() {
        let r = regs();
        // vmovdqu ymm0, [rcx+rdx]; vmovdqu [rcx+rdx], ymm0
        assert_eq!(operand(&[0xc5, 0xfe, 0x6f, 0x04, 0x11], &r), Operand::At(0x5000, Access::Read));
        assert_eq!(operand(&[0xc5, 0xfe, 0x7f, 0x04, 0x11], &r), Operand::At(0x5000, Access::Write));
        // vmovdqu ymm0, [r8+r9] (three bytes of prefix: both extension bits)
        assert_eq!(operand(&[0xc4, 0x81, 0x7e, 0x6f, 0x04, 0x08], &r), Operand::At(0x9000 + 0xa000, Access::Read));
        // vextracti128 [rax], ymm0, 1
        assert_eq!(operand(&[0xc4, 0xe3, 0x7d, 0x39, 0x00, 0x01], &r), Operand::At(0x1000, Access::Write));
        // movq xmm0, [rax] (f3 0f 7e) reads; movd [rax], xmm0 (66 0f 7e) writes
        assert_eq!(operand(&[0xf3, 0x0f, 0x7e, 0x00], &r), Operand::At(0x1000, Access::Read));
        assert_eq!(operand(&[0x66, 0x0f, 0x7e, 0x00], &r), Operand::At(0x1000, Access::Write));
        // pshufb xmm0, [rax]
        assert_eq!(operand(&[0x66, 0x0f, 0x38, 0x00, 0x00], &r), Operand::At(0x1000, Access::Read));
    }

    #[test]
    fn what_is_no_access_is_none() {
        let r = regs();
        // lea rax, [rdx+rcx]; mov rax, rcx; push rbx; ret; jne; nop dword ptr [rax]; prefetcht0 [rax]
        assert_eq!(operand(&[0x48, 0x8d, 0x04, 0x0a], &r), Operand::None);
        assert_eq!(operand(&[0x48, 0x89, 0xc8], &r), Operand::None);
        assert_eq!(operand(&[0x53], &r), Operand::None);
        assert_eq!(operand(&[0xc3], &r), Operand::None);
        assert_eq!(operand(&[0x75, 0x10], &r), Operand::None);
        assert_eq!(operand(&[0x0f, 0x1f, 0x00], &r), Operand::None);
        assert_eq!(operand(&[0x0f, 0x18, 0x08], &r), Operand::None);
        assert_eq!(operand(&[0xc5, 0xf8, 0x77], &r), Operand::None);
    }

    #[test]
    fn the_image_the_thread_block_and_strings() {
        let r = regs();
        // mov r15d, [rip+0x2743cfa]; call [rip+..]
        assert_eq!(operand(&[0x44, 0x8b, 0x3d, 0xfa, 0x3c, 0x74, 0x02], &r), Operand::Image(Access::Read));
        assert_eq!(operand(&[0xff, 0x15, 0, 0, 0, 0], &r), Operand::Image(Access::Read));
        // mov rdx, gs:[0x58]
        assert_eq!(operand(&[0x65, 0x48, 0x8b, 0x14, 0x25, 0x58, 0, 0, 0], &r), Operand::Thread);
        // rep movsb; rep stosq; lodsb
        assert_eq!(operand(&[0xf3, 0xa4], &r), Operand::String(Some(0x7000), Some(0x8000)));
        assert_eq!(operand(&[0xf3, 0x48, 0xab], &r), Operand::String(None, Some(0x8000)));
        assert_eq!(operand(&[0xac], &r), Operand::String(Some(0x7000), None));
        // Too short, and what is not decoded.
        assert_eq!(operand(&[0x48, 0x8b], &r), Operand::Unknown);
        assert_eq!(operand(&[0x62, 0xf1, 0x7c, 0x48, 0x10, 0x00], &r), Operand::Unknown);
        assert_eq!(operand(&[], &r), Operand::Unknown);
    }
}
