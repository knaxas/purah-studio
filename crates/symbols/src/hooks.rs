#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookKind {
    Trampoline,
    Replace,
    Inline,
}

/// Rückgabetyp und Parameter, wie sie im Callback stehen
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub returns: String,
    pub parameters: Vec<String>,
}

impl Default for Signature {
    fn default() -> Self {
        Self {
            returns: "void".into(),
            parameters: vec!["void*".into()],
        }
    }
}

fn cpp_type(ghidra: &str) -> &'static str {
    if ghidra.contains('*') {
        return "void*";
    }
    match ghidra.trim() {
        "void" => "void",
        "bool" => "bool",
        "float" => "float",
        "double" => "double",
        "int" => "s32",
        "uint" | "undefined4" => "u32",
        "short" => "s16",
        "ushort" | "undefined2" => "u16",
        "char" | "byte" | "uchar" | "undefined" | "undefined1" => "u8",
        "long" => "s64",
        _ => "u64",
    }
}

impl Signature {
    /// Liest die Kopfzeile aus dem dekompilierten Code. Ghidra rät die Typen selbst nur.
    pub fn from_code(code: &str) -> Option<Self> {
        let start = code.lines().position(|l| {
            !l.starts_with("//") && !l.starts_with("/*") && !l.is_empty() && l.contains('(')
        })?;
        let head: String = code.lines().skip(start).collect::<Vec<_>>().join(" ");
        let (before, rest) = head.split_once('(')?;
        let inside = rest.split_once(')')?.0;
        let (returns, _) = before.trim().rsplit_once([' ', '*'])?;
        let pointer = before.contains('*');
        let parameters = inside.split(',').map(str::trim);
        let parameters = parameters.filter(|p| !p.is_empty() && *p != "void" && *p != "...");
        Some(Self {
            returns: if pointer { "void*" } else { cpp_type(returns) }.into(),
            parameters: parameters
                .map(|p| {
                    let kind = p.rsplit_once([' ', '*']).map_or(p, |(k, _)| k);
                    if p.contains('*') {
                        "void*"
                    } else {
                        cpp_type(kind)
                    }
                    .into()
                })
                .collect(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Hook {
    pub kind: HookKind,
    pub name: String,
    pub offset: u32,
    pub signature: Signature,
    /// Steht als Kommentar an der Install-Zeile
    pub note: String,
}

impl Hook {
    pub fn definition(&self) -> String {
        let macro_name = match self.kind {
            HookKind::Trampoline => "TRAMPOLINE",
            HookKind::Replace => "REPLACE",
            HookKind::Inline => "INLINE",
        };
        let name = &self.name;
        if self.kind == HookKind::Inline {
            return format!(
                "    HOOK_DEFINE_{macro_name}({name}) {{\n        static void Callback(exl::hook::InlineCtx* ctx) {{\n            // registers: ctx->X[0] and ctx->W[0]\n        }}\n    }};\n"
            );
        }
        let returns = &self.signature.returns;
        let names: Vec<String> = (0..self.signature.parameters.len())
            .map(|i| {
                if i == 0 {
                    "self".into()
                } else {
                    format!("a{i}")
                }
            })
            .collect();
        let parameters = self.signature.parameters.iter().zip(&names);
        let parameters: Vec<String> = parameters.map(|(t, n)| format!("{t} {n}")).collect();
        let give = if returns == "void" { "" } else { "return " };
        let body = match self.kind {
            HookKind::Trampoline => format!("{give}Orig({});", names.join(", ")),
            _ if returns == "void" => String::new(),
            _ => "return {};".into(),
        };
        format!(
            "    HOOK_DEFINE_{macro_name}({name}) {{\n        static {returns} Callback({}) {{\n            {body}\n        }}\n    }};\n",
            parameters.join(", ")
        )
    }

    pub fn install(&self) -> String {
        let note = if self.note.is_empty() {
            String::new()
        } else {
            format!(" // {}", self.note)
        };
        format!(
            "    {}::InstallAtOffset({:#010x});{note}\n",
            self.name, self.offset
        )
    }

    /// Fügt Definition und Installation in eine main.cpp ein, die wie die Vorlage aufgebaut ist.
    pub fn insert(&self, text: &str) -> Result<String, String> {
        let valid = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if self.name.is_empty()
            || !self.name.chars().all(valid)
            || self.name.starts_with(|c: char| c.is_ascii_digit())
        {
            return Err("The name may only contain letters, digits and _.".into());
        }
        let known = |l: &str| l.contains("HOOK_DEFINE_") && l.contains(&format!("({})", self.name));
        if text.lines().any(known) {
            return Err(format!(
                "There is already a hook called {} here.",
                self.name
            ));
        }
        let crlf = text.contains("\r\n");
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let main = lines
            .iter()
            .position(|l| l.contains("void exl_main(") && !l.trim_end().ends_with(';'))
            .ok_or("This file has no exl_main.")?;
        let end = lines[main..]
            .iter()
            .position(|l| l.trim_end() == "}")
            .ok_or("The end of exl_main is missing.")?
            + main;
        let last = |what: &str| lines[main..end].iter().rposition(|l| l.contains(what));
        let after = last("::Install").or_else(|| last("hook::Initialize"));
        let at = after.map_or(end, |i| main + i + 1);
        lines.insert(at, self.install().trim_end().to_owned());

        // steht direkt drüber ein namespace-ende, gehört der hook da noch mit rein
        let above = lines[..main].iter().rposition(|l| !l.trim().is_empty());
        let in_namespace = above.filter(|i| lines[*i].starts_with('}'));
        let mut block: Vec<String> = self.definition().lines().map(str::to_owned).collect();
        match in_namespace {
            Some(i) => {
                block.insert(0, String::new());
                lines.splice(i..i, block);
            }
            None => {
                block.insert(0, "namespace {".into());
                block.extend(["}".into(), String::new()]);
                lines.splice(main..main, block);
            }
        }
        let mut out = lines.join(if crlf { "\r\n" } else { "\n" });
        if text.ends_with('\n') {
            out += if crlf { "\r\n" } else { "\n" };
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_are_guessed() {
        let code = "//// FUNC 1 2 x\n\nundefined8 FUN_1(long *param_1,float param_2,\n   uint param_3)\n\n{";
        let s = Signature::from_code(code).unwrap();
        assert_eq!(s.returns, "u64");
        assert_eq!(s.parameters, ["void*", "float", "u32"]);
        let s = Signature::from_code("long * f(void)\n{").unwrap();
        assert_eq!((s.returns.as_str(), s.parameters.len()), ("void*", 0));
    }

    #[test]
    fn hooks_land_in_namespace_and_main() {
        let text = "namespace {\n    int a;\n}\n\nextern \"C\" void exl_main(void* x0, void* x1) {\n    exl::hook::Initialize();\n    A::InstallAtOffset(1);\n    b();\n}\n";
        let hook = Hook {
            kind: HookKind::Trampoline,
            name: "Neu".into(),
            offset: 0x9dcda4,
            signature: Signature::default(),
            note: String::new(),
        };
        let out = hook.insert(text).unwrap();
        assert!(out.find("HOOK_DEFINE_TRAMPOLINE(Neu)").unwrap() < out.find("\n}\n").unwrap());
        assert!(
            out.contains("A::InstallAtOffset(1);\n    Neu::InstallAtOffset(0x009dcda4);\n    b();")
        );
        assert!(hook.insert(&out).is_err());
        assert!(hook.insert("int x;").is_err());
    }
}
