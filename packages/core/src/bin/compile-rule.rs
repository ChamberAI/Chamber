use std::io::{stdin, Read};
use wasmparser::{ExternalKind, Parser, Payload, ValType};

// Accept a standalone leaf from a compiler-produced library. Validate the
// original first. Never instantiate its runtime or copy its other sections.
fn extract(bytes: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    wasmi::Module::new(&wasmi::Engine::default(), bytes)?;
    let (mut types, mut functions, mut bodies) = (Vec::new(), Vec::new(), Vec::new());
    let mut step = None;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload? {
            Payload::TypeSection(s) => {
                for ty in s.into_iter_err_on_gc_types() {
                    types.push(ty?);
                }
            }
            Payload::FunctionSection(s) => {
                for id in s {
                    functions.push(id? as usize);
                }
            }
            Payload::ExportSection(s) => {
                for item in s {
                    let e = item?;
                    if e.name == "step" && e.kind == ExternalKind::Func {
                        step = Some(e.index as usize);
                    }
                }
            }
            Payload::ImportSection(_) | Payload::StartSection { .. } => {
                return Err("imports and start are unsupported".into())
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            _ => {}
        }
    }
    let id = step.ok_or("missing step export")?;
    let ty = &types[functions[id]];
    if ty.params() != [ValType::I32; 5] || ty.results() != [ValType::I64] {
        return Err("expected step(i32,i32,i32,i32,i32) -> i64".into());
    }
    // Preserve the original function body. Chamber validates the isolated
    // module, so memory, globals and tables cannot be referenced. A call to
    // index 0 would be rebound to step; reject all calls before relocation.
    let body = &bodies[id];
    for op in body.get_operators_reader()? {
        use wasmparser::Operator::*;
        match op? {
            LocalGet { .. }
            | LocalSet { .. }
            | LocalTee { .. }
            | I32Const { .. }
            | I64Const { .. }
            | I32Add
            | I32Sub
            | I32Mul
            | I32And
            | I32Or
            | I32Xor
            | I32Shl
            | I32ShrU
            | I32ShrS
            | I64Add
            | I64Sub
            | I64Mul
            | I64And
            | I64Or
            | I64Xor
            | I64Shl
            | I64ShrU
            | I64ShrS
            | I64ExtendI32U
            | I64ExtendI32S
            | I32WrapI64
            | End
            | Return => {}
            _ => return Err("step must use only standalone integer arithmetic and locals".into()),
        }
    }
    use wasm_encoder::{
        CodeSection, ExportKind, ExportSection, FunctionSection, Module, TypeSection, ValType as Ty,
    };
    let mut module = Module::new();
    let mut signatures = TypeSection::new();
    signatures.ty().function([Ty::I32; 5], [Ty::I64]);
    module.section(&signatures);
    module.section(FunctionSection::new().function(0));
    module.section(ExportSection::new().export("step", ExportKind::Func, 0));
    module.section(CodeSection::new().raw(&bytes[body.range()]));
    Ok(module.finish())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = Vec::new();
    stdin().take(32769).read_to_end(&mut source)?;
    if source.len() > 32768 {
        return Err("rule source exceeds 32 KiB".into());
    }
    let bytes = match std::env::args().nth(1).as_deref() {
        None => wat::parse_str(std::str::from_utf8(&source)?)?,
        Some("--wasm-step") => extract(&source)?,
        _ => return Err("usage: compile-rule [--wasm-step]".into()),
    };
    let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    chamber_core::extension::run(&hex, (0, 0, 0, 0, 0))
        .ok_or("invalid or over-budget SDK 4 program")?;
    println!("{hex}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn library(extra: &str, body: &str) -> Vec<u8> {
        wat::parse_str(format!("(module {extra} (func (export \"step\") (param i32 i32 i32 i32 i32) (result i64) {body}))")).unwrap()
    }
    #[test]
    fn picks_export_and_preserves_its_body() {
        let bytes = library(
            "(func (export \"other\")) (memory (export \"memory\") 1)",
            "local.get 1 i64.extend_i32_u i64.const 32 i64.shl local.get 2 i64.extend_i32_u i64.or",
        );
        let compact = extract(&bytes).unwrap();
        let hex = compact
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            chamber_core::extension::run(&hex, (1, 2, 3, 4, 5)),
            Some(2 << 32 | 3)
        );
    }
    #[test]
    fn rejects_dependencies_and_wrong_abi() {
        for (extra, body) in [
            ("(memory 1)", "i32.const 0 i64.load"),
            ("(global i64 (i64.const 0))", "global.get 0"),
            ("(func (result i64) i64.const 1)", "call 0"),
            ("(import \"x\" \"y\" (func))", "i64.const 1"),
            ("(func) (start 0)", "i64.const 1"),
            ("", "f32.const 1 i64.trunc_f32_u"),
        ] {
            assert!(extract(&library(extra, body)).is_err());
        }
        assert!(extract(&wat::parse_str("(module (func (export \"step\")))").unwrap()).is_err());
        assert!(extract(b"junk").is_err());
    }
}
