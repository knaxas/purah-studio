//! Kleine Rechenausdrücke für den Debugger: `x0`, `u32[x0 + 0x10] == 5`, `f32[sp+8] > 1.5`
use crate::gdb::Registers;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Real(f64),
}

impl Value {
    pub fn is_true(self) -> bool {
        match self {
            Self::Int(v) => v != 0,
            Self::Real(v) => v != 0.0,
        }
    }

    fn real(self) -> f64 {
        match self {
            Self::Int(v) => v as f64,
            Self::Real(v) => v,
        }
    }

    pub fn int(self) -> i64 {
        match self {
            Self::Int(v) => v,
            Self::Real(v) => v as i64,
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int(v) if (0..10).contains(v) => write!(f, "{v}"),
            Self::Int(v) => write!(f, "{v} ({v:#x})"),
            Self::Real(v) => write!(f, "{v}"),
        }
    }
}

type Result<T> = std::result::Result<T, String>;

/// Zahlenart im Speicher: Name, Bytes
pub const KINDS: [(&str, usize); 10] = [
    ("u8", 1),
    ("s8", 1),
    ("u16", 2),
    ("s16", 2),
    ("u32", 4),
    ("s32", 4),
    ("f32", 4),
    ("f64", 8),
    ("u64", 8),
    ("s64", 8),
];

pub fn decode(kind: &str, bytes: &[u8]) -> Value {
    let mut wide = [0; 8];
    wide[..bytes.len()].copy_from_slice(bytes);
    let raw = u64::from_le_bytes(wide);
    match kind {
        "f32" => Value::Real(f32::from_bits(raw as u32).into()),
        "f64" => Value::Real(f64::from_bits(raw)),
        "s8" => Value::Int((raw as i8).into()),
        "s16" => Value::Int((raw as i16).into()),
        "s32" => Value::Int((raw as i32).into()),
        _ => Value::Int(raw as i64),
    }
}

/// Gegenstück zu `decode`
pub fn encode(kind: &str, value: Value) -> Vec<u8> {
    let size = KINDS.iter().find(|k| k.0 == kind).map_or(8, |k| k.1);
    match kind {
        "f32" => (value.real() as f32).to_le_bytes().to_vec(),
        "f64" => value.real().to_le_bytes().to_vec(),
        _ => value.int().to_le_bytes()[..size].to_vec(),
    }
}

pub trait World {
    fn read(&mut self, address: u64, len: usize) -> Result<Vec<u8>>;
    fn registers(&self) -> &Registers;
    /// Adresse von einem Symbol
    fn name(&self, name: &str) -> Option<u64>;
}

pub fn register(registers: &Registers, name: &str) -> Option<u64> {
    let number = |prefix: &str| -> Option<usize> {
        let digits = name.strip_prefix(prefix)?;
        digits.parse().ok().filter(|n| *n < 31)
    };
    match name {
        "sp" => Some(registers.sp),
        "pc" => Some(registers.pc),
        "lr" => Some(registers.x[30]),
        _ => match number("w") {
            Some(n) => Some(registers.x[n] & 0xffff_ffff),
            None => number("x").map(|n| registers.x[n]),
        },
    }
}

/// Alle Wörter, die ein Symbol sein könnten
pub fn words(text: &str) -> Vec<String> {
    let tokens = tokens(text).unwrap_or_default().into_iter();
    let words = tokens.filter_map(|t| match t {
        Token::Word(w) if register(&Registers::default(), &w).is_none() => Some(w),
        _ => None,
    });
    words.filter(|w| KINDS.iter().all(|k| k.0 != w)).collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(Value),
    Word(String),
    Sign(&'static str),
}

const SIGNS: [&str; 22] = [
    "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "<", ">", "+", "-", "*", "/", "%", "&", "|",
    "^", "(", ")", "[", "]",
];

fn tokens(text: &str) -> Result<Vec<Token>> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        if let Some(sign) = SIGNS.iter().find(|s| rest.starts_with(**s)) {
            out.push(Token::Sign(sign));
            rest = rest[sign.len()..].trim_start();
            continue;
        }
        let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | ':' | '.' | '~');
        let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
        if end == 0 {
            return Err(format!("“{first}” does not work here"));
        }
        let word = &rest[..end];
        out.push(if first.is_ascii_digit() {
            let number = match word.strip_prefix("0x") {
                Some(hex) => u64::from_str_radix(hex, 16)
                    .ok()
                    .map(|v| Value::Int(v as i64)),
                None if word.contains('.') => word.parse().ok().map(Value::Real),
                None => word.parse().ok().map(Value::Int),
            };
            Token::Number(number.ok_or(format!("{word} is not a number"))?)
        } else {
            Token::Word(word.into())
        });
        rest = rest[end..].trim_start();
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    world: &'a mut dyn World,
}

/// Weiter unten bindet stärker
const LEVELS: [&[&str]; 9] = [
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!=", "<=", ">=", "<", ">"],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

fn apply(sign: &str, a: Value, b: Value) -> Result<Value> {
    let truth = |v: bool| Value::Int(v.into());
    if matches!(a, Value::Real(_)) || matches!(b, Value::Real(_)) {
        let (a, b) = (a.real(), b.real());
        return Ok(match sign {
            "+" => Value::Real(a + b),
            "-" => Value::Real(a - b),
            "*" => Value::Real(a * b),
            "/" => Value::Real(a / b),
            "==" => truth(a == b),
            "!=" => truth(a != b),
            "<" => truth(a < b),
            ">" => truth(a > b),
            "<=" => truth(a <= b),
            ">=" => truth(a >= b),
            "&&" => truth(a != 0.0 && b != 0.0),
            "||" => truth(a != 0.0 || b != 0.0),
            _ => return Err(format!("{sign} only works with whole numbers")),
        });
    }
    let (a, b) = (a.int(), b.int());
    Ok(match sign {
        "+" => Value::Int(a.wrapping_add(b)),
        "-" => Value::Int(a.wrapping_sub(b)),
        "*" => Value::Int(a.wrapping_mul(b)),
        "/" => Value::Int(a.checked_div(b).ok_or("Division by zero")?),
        "%" => Value::Int(a.checked_rem(b).ok_or("Division by zero")?),
        "&" => Value::Int(a & b),
        "|" => Value::Int(a | b),
        "^" => Value::Int(a ^ b),
        "<<" => Value::Int(a.wrapping_shl(b as u32)),
        ">>" => Value::Int((a as u64).wrapping_shr(b as u32) as i64),
        "==" => truth(a == b),
        "!=" => truth(a != b),
        "<" => truth(a < b),
        ">" => truth(a > b),
        "<=" => truth(a <= b),
        ">=" => truth(a >= b),
        "&&" => truth(a != 0 && b != 0),
        _ => truth(a != 0 || b != 0),
    })
}

impl Parser<'_> {
    fn take(&mut self, signs: &[&str]) -> Option<&'static str> {
        match self.tokens.get(self.at) {
            Some(Token::Sign(sign)) if signs.contains(sign) => {
                self.at += 1;
                Some(sign)
            }
            _ => None,
        }
    }

    fn expect(&mut self, sign: &str) -> Result<()> {
        match self.take(&[sign]) {
            Some(_) => Ok(()),
            None => Err(format!("{sign} is missing")),
        }
    }

    fn level(&mut self, level: usize) -> Result<Value> {
        let Some(signs) = LEVELS.get(level) else {
            return self.single();
        };
        let mut left = self.level(level + 1)?;
        while let Some(sign) = self.take(signs) {
            left = apply(sign, left, self.level(level + 1)?)?;
        }
        Ok(left)
    }

    fn load(&mut self, kind: &str, size: usize) -> Result<Value> {
        let address = self.level(0)?.int() as u64;
        self.expect("]")?;
        Ok(decode(kind, &self.world.read(address, size)?))
    }

    fn single(&mut self) -> Result<Value> {
        if self.take(&["-"]).is_some() {
            return apply("-", Value::Int(0), self.single()?);
        }
        if self.take(&["("]).is_some() {
            let value = self.level(0)?;
            self.expect(")")?;
            return Ok(value);
        }
        if self.take(&["["]).is_some() {
            return self.load("u64", 8);
        }
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        match token {
            Some(Token::Number(v)) => Ok(v),
            Some(Token::Word(word)) => {
                if let Some((kind, size)) = KINDS.iter().find(|k| k.0 == word) {
                    self.expect("[")?;
                    return self.load(kind, *size);
                }
                let found = register(self.world.registers(), &word);
                let found = found.or_else(|| self.world.name(&word));
                let found = found.ok_or(format!("{word} is unknown"))?;
                Ok(Value::Int(found as i64))
            }
            _ => Err("Something is missing here".into()),
        }
    }
}

pub fn evaluate(text: &str, world: &mut dyn World) -> Result<Value> {
    let mut parser = Parser {
        tokens: tokens(text)?,
        at: 0,
        world,
    };
    // zu viele klammern würden sonst den stack sprengen
    if parser.tokens.len() > 200 {
        return Err("This is too long".into());
    }
    let value = parser.level(0)?;
    if parser.at < parser.tokens.len() {
        return Err("There is something left at the end".into());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Registers);

    impl World for Fake {
        fn read(&mut self, address: u64, len: usize) -> Result<Vec<u8>> {
            match address {
                0x1010 => Ok(1.5f32.to_le_bytes()[..len].to_vec()),
                0x1000 => Ok([0xff; 8][..len].to_vec()),
                _ => Err("nope".into()),
            }
        }

        fn registers(&self) -> &Registers {
            &self.0
        }

        fn name(&self, name: &str) -> Option<u64> {
            (name == "sead::Heap").then_some(0x1000)
        }
    }

    #[test]
    fn calculates_like_a_programmer_expects() {
        let mut fake = Fake(Registers::default());
        fake.0.x[0] = 0x1000;
        fake.0.x[1] = 0x1_0000_0002;
        let mut run = |text: &str| evaluate(text, &mut fake);
        let int = |v| Ok(Value::Int(v));
        assert_eq!(run("1 + 2 * 3 == 7 && 2 > 1"), int(1));
        assert_eq!(run("w1 << 4 | 1"), int(33));
        assert_eq!(run("f32[x0 + 0x10]"), Ok(Value::Real(1.5)));
        assert_eq!(run("f32[x0+16] > 1.4"), int(1));
        assert_eq!(run("s16[sead::Heap]"), int(-1));
        assert_eq!(run("u8[x0] - (3 - 1)"), int(253));
        for bad in [
            "", "1 +", "u32 x0", "u32[x0", "foo", "[5]", "1 2", "1/0", "€",
        ] {
            assert!(run(bad).is_err(), "{bad}");
        }
        assert_eq!(words("u32[sead::Heap + x0]"), ["sead::Heap"]);
        assert_eq!(encode("s16", Value::Int(-2)), [0xfe, 0xff]);
        assert_eq!(encode("f32", Value::Int(1)), 1f32.to_le_bytes());
    }
}
