//! Kleiner ARM64-Assembler für Patches. Kann nur, was man dafür ständig braucht.

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    W,
    X,
    S,
    D,
}

#[derive(Clone, Copy)]
struct Register {
    kind: Kind,
    number: u32,
    is_sp: bool,
}

const CONDITIONS: [&str; 15] = [
    "eq", "ne", "hs", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "al",
];

fn register(text: &str) -> Option<Register> {
    let zero = |kind| Register {
        kind,
        number: 31,
        is_sp: false,
    };
    match text {
        "sp" => {
            return Some(Register {
                is_sp: true,
                ..zero(Kind::X)
            });
        }
        "wsp" => {
            return Some(Register {
                is_sp: true,
                ..zero(Kind::W)
            });
        }
        "xzr" => return Some(zero(Kind::X)),
        "wzr" => return Some(zero(Kind::W)),
        "lr" => {
            return Some(Register {
                number: 30,
                ..zero(Kind::X)
            });
        }
        _ => {}
    }
    let (kind, most) = match text.chars().next()? {
        'w' => (Kind::W, 30),
        'x' => (Kind::X, 30),
        's' => (Kind::S, 31),
        'd' => (Kind::D, 31),
        _ => return None,
    };
    let digits = &text[1..];
    let number: u32 = digits.parse().ok().filter(|n| *n <= most)?;
    (number.to_string() == digits).then_some(Register {
        kind,
        number,
        is_sp: false,
    })
}

fn number(text: &str) -> Option<i64> {
    let text = text.trim().trim_start_matches('#');
    let (minus, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let value = match digits.strip_prefix("0x") {
        Some(hex) => i64::try_from(u64::from_str_radix(hex, 16).ok()?).ok(),
        None => digits.parse().ok(),
    }?;
    Some(if minus { -value } else { value })
}

fn condition(text: &str) -> Option<u32> {
    let text = match text {
        "cs" => "hs",
        "cc" => "lo",
        other => other,
    };
    CONDITIONS.iter().position(|c| *c == text).map(|i| i as u32)
}

/// Die 8 Bit, aus denen FMOV seine Kommazahl macht
fn small_float(value: f32) -> Option<u32> {
    let bits = value.to_bits();
    let (sign, power, rest) = (bits >> 31, bits >> 23 & 0xff, bits & 0x7f_ffff);
    let near = (124..=131).contains(&power);
    (near && rest & 0x7_ffff == 0).then(|| {
        let power = if power < 128 {
            0b100 | (power - 124)
        } else {
            power - 128
        };
        sign << 7 | power << 4 | rest >> 19
    })
}

/// Teilt an Kommas, aber nicht in eckigen Klammern.
fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut part = String::new();
    for c in text.chars() {
        depth += i32::from(c == '[') - i32::from(c == ']');
        if c == ',' && depth == 0 {
            out.push(std::mem::take(&mut part));
        } else {
            part.push(c);
        }
    }
    out.push(part);
    let out = out.into_iter().map(|p| p.trim().to_owned());
    out.filter(|p| !p.is_empty()).collect()
}

struct Line<'a> {
    name: &'a str,
    parts: Vec<String>,
    at: u32,
}

type Result<T> = std::result::Result<T, String>;

impl Line<'_> {
    fn any(&self, i: usize) -> Result<Register> {
        let text = self.parts.get(i).ok_or("something is missing at the end")?;
        register(text).ok_or(format!("{text} is not a register"))
    }

    /// w oder x, je nach `sp` auch der Stackzeiger
    fn general(&self, i: usize, sp: bool) -> Result<Register> {
        let found = self.any(i)?;
        let fits = matches!(found.kind, Kind::W | Kind::X);
        // im befehl ist beides die 31, da muss man aufpassen
        if !fits || found.is_sp && !sp {
            return Err(format!("{} does not work here", self.parts[i]));
        }
        Ok(found)
    }

    fn value(&self, i: usize) -> Result<i64> {
        let text = self.parts.get(i).ok_or("something is missing at the end")?;
        number(text).ok_or(format!("{text} is not a number"))
    }

    fn within(&self, i: usize, low: i64, high: i64) -> Result<u32> {
        let value = self.value(i)?;
        if (low..=high).contains(&value) {
            return Ok(value as u32);
        }
        Err(format!(
            "{value} does not fit, it has to be {low} to {high}"
        ))
    }

    /// Wie weit es bis zu einer Adresse ist, passt in `bits` Stellen
    fn way(&self, i: usize, bits: u32) -> Result<u32> {
        let target = self.value(i)?;
        let way = target - i64::from(self.at);
        let most = 1i64 << (bits + 1);
        if way % 4 != 0 || !(-most..most).contains(&way) {
            return Err(format!(
                "{target:#x} is too far away or not a multiple of 4"
            ));
        }
        Ok((way / 4) as u32 & ((1 << bits) - 1))
    }

    fn ends(&self, count: usize) -> Result<()> {
        match self.parts.get(count) {
            Some(text) => Err(format!("{text} is too much")),
            None if self.parts.len() < count => Err("something is missing at the end".into()),
            None => Ok(()),
        }
    }

    fn mov(&self) -> Result<u32> {
        self.ends(2)?;
        let to = self.general(0, true)?;
        let wide = u32::from(to.kind == Kind::X) << 31;
        if let Some(from) = register(&self.parts[1]) {
            if from.kind != to.kind {
                return Err("both registers need the same size".into());
            }
            if from.is_sp || to.is_sp {
                if !(from.is_sp || from.number != 31) {
                    return Err("zero cannot be moved into sp".into());
                }
                return Ok(wide | 0x1100_0000 | from.number << 5 | to.number);
            }
            return Ok(wide | 0x2a00_03e0 | from.number << 16 | to.number);
        }
        if to.is_sp {
            return Err("sp needs another register as its value".into());
        }
        let value = self.value(1)?;
        let bits = if to.kind == Kind::X { 64 } else { 32 };
        if bits == 32 && !(i64::from(i32::MIN)..=i64::from(u32::MAX)).contains(&value) {
            return Err(format!("{value} does not fit into 32 bits"));
        }
        let mask = u64::MAX >> (64 - bits);
        for (code, value) in [
            (0x5280_0000, value as u64 & mask),
            (0x1280_0000, !(value as u64) & mask),
        ] {
            for shift in 0..bits / 16 {
                let piece = value >> (shift * 16) & 0xffff;
                if piece << (shift * 16) == value {
                    let piece = piece as u32;
                    return Ok(wide | code | shift << 21 | piece << 5 | to.number);
                }
            }
        }
        Err(format!("{value:#x} needs two steps, use movz and movk"))
    }

    /// movz, movn, movk
    fn wide_move(&self, code: u32) -> Result<u32> {
        let to = self.general(0, false)?;
        let value = self.within(1, 0, 0xffff)?;
        let shift = match self.parts.get(2) {
            None => 0,
            Some(text) => {
                let shift = text.strip_prefix("lsl").and_then(number);
                let most = if to.kind == Kind::X { 48 } else { 16 };
                shift
                    .filter(|s| (0..=most).contains(s) && s % 16 == 0)
                    .ok_or(format!("{text} does not work here"))? as u32
                    / 16
            }
        };
        self.ends(2 + usize::from(self.parts.len() > 2))?;
        let wide = u32::from(to.kind == Kind::X) << 31;
        Ok(wide | code | shift << 21 | value << 5 | to.number)
    }

    /// add, sub und die Varianten, die nur vergleichen
    fn sum(&self, minus: bool, flags: bool, compare: bool) -> Result<u32> {
        let (to, first) = if compare {
            (None, 0)
        } else {
            (Some(self.general(0, !flags)?), 1)
        };
        let a = self.general(first, true)?;
        self.ends(first + 2)?;
        let wide = u32::from(a.kind == Kind::X) << 31;
        if to.is_some_and(|t| t.kind != a.kind) {
            return Err("all registers need the same size".into());
        }
        let number = to.map_or(31, |t| t.number);
        let code = |minus: bool| wide | u32::from(minus) << 30 | u32::from(flags) << 29;
        if register(&self.parts[first + 1]).is_some() {
            let b = self.general(first + 1, false)?;
            if b.kind != a.kind || a.is_sp || to.is_some_and(|t| t.is_sp) {
                return Err("these registers do not work together".into());
            }
            return Ok(code(minus) | 0x0b00_0000 | b.number << 16 | a.number << 5 | number);
        }
        if a.number == 31 && !a.is_sp || to.is_some_and(|t| t.number == 31 && !t.is_sp && !flags) {
            return Err("the zero register does not work here".into());
        }
        let value = self.value(first + 1)?;
        let (minus, value) = (minus != (value < 0), value.unsigned_abs());
        let (high, value) = match value {
            0..=0xfff => (0, value),
            _ if value & 0xfff == 0 && value >> 12 <= 0xfff => (1, value >> 12),
            _ => return Err(format!("{value:#x} does not fit, at most 0xfff")),
        };
        Ok(code(minus) | 0x1100_0000 | high << 22 | (value as u32) << 10 | a.number << 5 | number)
    }

    /// Register in den Speicher oder zurück, `[x0]` oder `[x0, #8]`
    fn memory(&self, load: bool, narrow: Option<u32>) -> Result<u32> {
        self.ends(2)?;
        let value = self.any(0)?;
        if value.is_sp {
            return Err("sp does not work here".into());
        }
        let (size, vector) = match (narrow, value.kind) {
            (Some(size), Kind::W) => (size, 0),
            (Some(_), _) => return Err("this needs a w register".into()),
            (None, Kind::W) => (2, 0),
            (None, Kind::X) => (3, 0),
            (None, Kind::S) => (2, 1),
            (None, Kind::D) => (3, 1),
        };
        let place = &self.parts[1];
        let inner = place.strip_prefix('[').and_then(|p| p.strip_suffix(']'));
        let inner = split(inner.ok_or(format!("{place} should look like [x0, #8]"))?);
        let base = inner.first().and_then(|b| register(b));
        let base = base.filter(|b| b.kind == Kind::X && (b.number != 31 || b.is_sp));
        let base = base.ok_or(format!("{place} needs an x register first"))?;
        let offset = match &inner[1..] {
            [] => 0,
            [text] => number(text).ok_or(format!("{text} is not a number"))?,
            _ => return Err(format!("{place} should look like [x0, #8]")),
        };
        let code = size << 30 | 0x3800_0000 | vector << 26 | u32::from(load) << 22;
        let code = code | base.number << 5 | value.number;
        if offset >= 0 && offset % (1 << size) == 0 && offset >> size <= 0xfff {
            return Ok(code | 1 << 24 | ((offset >> size) as u32) << 10);
        }
        if (-256..256).contains(&offset) {
            return Ok(code | (offset as u32 & 0x1ff) << 12);
        }
        Err(format!("{offset:#x} does not fit here"))
    }

    fn fmov(&self) -> Result<u32> {
        self.ends(2)?;
        let to = self.any(0)?;
        if let Some(from) = register(&self.parts[1]) {
            let code = match (to.kind, from.kind) {
                (Kind::S, Kind::S) => 0x1e20_4000,
                (Kind::D, Kind::D) => 0x1e60_4000,
                (Kind::S, Kind::W) => 0x1e27_0000,
                (Kind::W, Kind::S) => 0x1e26_0000,
                (Kind::D, Kind::X) => 0x9e67_0000,
                (Kind::X, Kind::D) => 0x9e66_0000,
                _ => return Err("these registers do not work together".into()),
            };
            if from.is_sp || to.is_sp {
                return Err("sp does not work here".into());
            }
            return Ok(code | from.number << 5 | to.number);
        }
        let text = self.parts[1].trim_start_matches('#');
        let value: f32 = text
            .parse()
            .map_err(|_| format!("{text} is not a number"))?;
        let value = small_float(value).ok_or(format!(
            "{text} does not fit into fmov. Use mov w9 with the bits of the number and then fmov"
        ))?;
        let code = match to.kind {
            Kind::S => 0x1e20_1000,
            Kind::D => 0x1e60_1000,
            _ => return Err("this needs an s or d register".into()),
        };
        Ok(code | value << 13 | to.number)
    }

    fn encode(&self) -> Result<u32> {
        let wide = |r: Register| u32::from(r.kind == Kind::X) << 31;
        Ok(match self.name {
            "nop" => {
                self.ends(0)?;
                0xd503_201f
            }
            "ret" if self.parts.is_empty() => 0xd65f_03c0,
            "ret" | "br" | "blr" => {
                self.ends(1)?;
                let to = self.general(0, false)?;
                if to.kind != Kind::X {
                    return Err("this needs an x register".into());
                }
                let code = match self.name {
                    "ret" => 0xd65f_0000,
                    "br" => 0xd61f_0000,
                    _ => 0xd63f_0000,
                };
                code | to.number << 5
            }
            "brk" | "svc" => {
                self.ends(1)?;
                let base = if self.name == "brk" {
                    0xd420_0000
                } else {
                    0xd400_0001
                };
                base | self.within(0, 0, 0xffff)? << 5
            }
            "mov" => self.mov()?,
            "movz" => self.wide_move(0x5280_0000)?,
            "movn" => self.wide_move(0x1280_0000)?,
            "movk" => self.wide_move(0x7280_0000)?,
            "add" => self.sum(false, false, false)?,
            "adds" => self.sum(false, true, false)?,
            "sub" => self.sum(true, false, false)?,
            "subs" => self.sum(true, true, false)?,
            "cmp" => self.sum(true, true, true)?,
            "cmn" => self.sum(false, true, true)?,
            "b" | "bl" => {
                self.ends(1)?;
                u32::from(self.name == "bl") << 31 | 0x1400_0000 | self.way(0, 26)?
            }
            "cbz" | "cbnz" => {
                self.ends(2)?;
                let test = self.general(0, false)?;
                let not = u32::from(self.name == "cbnz") << 24;
                wide(test) | 0x3400_0000 | not | self.way(1, 19)? << 5 | test.number
            }
            "tbz" | "tbnz" => {
                self.ends(3)?;
                let test = self.general(0, false)?;
                let most = if test.kind == Kind::X { 63 } else { 31 };
                let bit = self.within(1, 0, most)?;
                let not = u32::from(self.name == "tbnz") << 24;
                (bit >> 5) << 31
                    | 0x3600_0000
                    | not
                    | (bit & 31) << 19
                    | self.way(2, 14)? << 5
                    | test.number
            }
            "cset" => {
                self.ends(2)?;
                let to = self.general(0, false)?;
                let text = &self.parts[1];
                let test = condition(text).filter(|c| *c < 14);
                let test = test.ok_or(format!("{text} is not a condition"))?;
                wide(to) | 0x1a9f_07e0 | (test ^ 1) << 12 | to.number
            }
            "csel" => {
                self.ends(4)?;
                let to = self.general(0, false)?;
                let (a, b) = (self.general(1, false)?, self.general(2, false)?);
                if a.kind != to.kind || b.kind != to.kind {
                    return Err("all registers need the same size".into());
                }
                let text = &self.parts[3];
                let test = condition(text).ok_or(format!("{text} is not a condition"))?;
                wide(to) | 0x1a80_0000 | b.number << 16 | test << 12 | a.number << 5 | to.number
            }
            "mul" => {
                self.ends(3)?;
                let to = self.general(0, false)?;
                let (a, b) = (self.general(1, false)?, self.general(2, false)?);
                if a.kind != to.kind || b.kind != to.kind {
                    return Err("all registers need the same size".into());
                }
                wide(to) | 0x1b00_7c00 | b.number << 16 | a.number << 5 | to.number
            }
            "ldr" => self.memory(true, None)?,
            "str" => self.memory(false, None)?,
            "ldrb" => self.memory(true, Some(0))?,
            "strb" => self.memory(false, Some(0))?,
            "ldrh" => self.memory(true, Some(1))?,
            "strh" => self.memory(false, Some(1))?,
            "fmov" => self.fmov()?,
            "fadd" | "fsub" | "fmul" | "fdiv" => {
                self.ends(3)?;
                let all = [self.any(0)?, self.any(1)?, self.any(2)?];
                let kind = all[0].kind;
                if !matches!(kind, Kind::S | Kind::D) || all.iter().any(|r| r.kind != kind) {
                    return Err("all registers have to be s or all d".into());
                }
                let code = match self.name {
                    "fadd" => 0x1e20_2800,
                    "fsub" => 0x1e20_3800,
                    "fmul" => 0x1e20_0800,
                    _ => 0x1e20_1800,
                };
                let double = u32::from(kind == Kind::D) << 22;
                code | double | all[2].number << 16 | all[1].number << 5 | all[0].number
            }
            other => match other.strip_prefix("b.").and_then(condition) {
                Some(test) => {
                    self.ends(1)?;
                    0x5400_0000 | self.way(0, 19)? << 5 | test
                }
                None => return Err(format!("the instruction {other} is unknown")),
            },
        })
    }
}

/// Sprungziele sind Adressen im Spiel, `at` ist die Adresse von diesem Befehl.
pub fn assemble(text: &str, at: u32) -> Result<u32> {
    let text = text.trim().to_lowercase();
    let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((&text, ""));
    let line = Line {
        name,
        parts: split(rest),
        at,
    };
    line.encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &str = "nop|ret|ret x3|br x16|blr x8|brk #0x3e8|svc #0x1f|mov w0, #1|mov x0, #0|\
mov w0, #-1|mov x1, #-5|mov w9, #0x10000|mov x2, #0xffff0000|mov x2, #0x700000000|mov w3, #0xffff1234|\
mov x0, x19|mov w1, w20|mov w1, wzr|mov x29, sp|mov sp, x29|movz w0, #0x1234|movz x0, #0x12, lsl #32|\
movk w0, #0x3f80, lsl #16|movn w4, #3|add w0, w0, #1|add x0, x1, x2|add x0, sp, #0x20|sub sp, sp, #0x30|\
add w3, w4, #0x5000|add w3, w4, #-2|subs w1, w2, #4|adds x1, x2, x3|sub w5, w6, w7|cmp w0, #3|cmp x1, x2|\
cmp w8, #0x8000|cmn w1, #1|cmp w1, #-1|cmp w1, wzr|b 0x2000|b 0x10|bl 0x7000000|cbz x0, 0x1100|\
cbnz w3, 0xf00|tbz w0, #3, 0x1010|tbnz x1, #40, 0x1000|b.eq 0x1040|b.lt 0xfc0|b.hs 0x1004|b.cc 0x1004|\
b.al 0x1040|cset w0, eq|cset x3, gt|csel w0, w1, w2, ne|mul x0, x1, x2|mul w0, w1, w2|ldr x0, [x1]|\
ldr w0, [x1, #0x10]|ldr x0, [sp, #8]|str wzr, [x0, #4]|str x1, [x2, #0x7ff8]|ldr w0, [x1, #-4]|\
ldr x3, [x4, #3]|ldr s0, [x1, #0x2ac]|str d3, [x1, #16]|ldrb w0, [x1, #0xfff]|strb wzr, [x0]|\
ldrh w0, [x1, #2]|strh w1, [x2, #-6]|fmov s0, #1.0|fmov s1, #-0.5|fmov d2, #31.0|fmov s3, #0.125|\
fmov s0, w9|fmov w9, s0|fmov d1, x1|fmov x1, d1|fmov s4, s5|fmov d4, d5|fadd s0, s1, s2|fsub d0, d1, d2|\
fmul s0, s0, s1|fdiv s3, s4, s5|ldr lr, [sp, #0x18]";

    /// Beim Assembler von devkitPro muss das Gleiche rauskommen.
    #[test]
    fn everything_matches_the_real_assembler() {
        let tools = std::path::Path::new("C:/devkitPro/devkitA64/bin");
        if !tools.is_dir() {
            eprintln!("übersprungen: devkitPro fehlt");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let all: Vec<&str> = ALL.split('|').collect();
        let (source, object, raw) = (
            dir.path().join("a.s"),
            dir.path().join("a.o"),
            dir.path().join("a.bin"),
        );
        // jeder befehl bekommt seinen eigenen abschnitt, damit alle bei 0x1000 stehen
        for (i, line) in all.iter().enumerate() {
            let jumps = ["b ", "bl ", "b.", "cb", "tb"];
            let mut line = (*line).to_owned();
            if jumps.iter().any(|j| line.starts_with(j)) {
                let (head, target) = line.rsplit_once("0x").unwrap();
                let way = i64::from_str_radix(target, 16).unwrap() - 0x1000;
                line = format!("{head}. + {way}");
            }
            std::fs::write(&source, format!("{line}\n")).unwrap();
            let run = |tool: &str, args: &[&std::path::Path]| {
                let tool = tools.join(format!("aarch64-none-elf-{tool}.exe"));
                let out = std::process::Command::new(tool).args(args).output();
                let out = out.unwrap();
                assert!(
                    out.status.success(),
                    "{line}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            };
            run("as", &[&source, "-o".as_ref(), &object]);
            run(
                "objcopy",
                &["-O".as_ref(), "binary".as_ref(), &object, &raw],
            );
            let raw = std::fs::read(&raw).unwrap();
            let wanted = u32::from_le_bytes(raw[..4].try_into().unwrap());
            let own = assemble(all[i], 0x1000).map(|c| format!("{c:08x}"));
            assert_eq!(own, Ok(format!("{wanted:08x}")), "{line}");
        }
    }

    #[test]
    fn nonsense_is_rejected() {
        for line in [
            "",
            "hello",
            "mov",
            "mov w0",
            "mov w0, x1",
            "mov w0, #0x12345678",
            "mov sp, #1",
            "mov sp, xzr",
            "nop x0",
            "b 0x1002",
            "b 0x90000000",
            "b.eq 0x900000",
            "tbz w0, #32, 0x1000",
            "add x0, x1, #0x1001",
            "add x0, w1, #1",
            "add xzr, x1, #1",
            "ldr x0, x1",
            "ldr x0, [w1]",
            "ldr x0, [x1, #0x8000]",
            "ldr x0, [xzr]",
            "ldrb x0, [x1]",
            "fmov s0, #0.1",
            "fmov s0, x1",
            "mov x31, #1",
            "mov x00, #1",
            "cset w0, al",
            "ldr x0, [x1, #1, #2]",
            "brk #0x10000",
        ] {
            assert!(assemble(line, 0x1000).is_err(), "{line}");
        }
    }
}
