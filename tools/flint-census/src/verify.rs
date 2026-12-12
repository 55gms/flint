//! `flint-census verify --game <id>|--file F`: links every class and
//! compiles every method of a game's ABCs without running anything, and
//! lists what fails to verify.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::rc::Rc;

use flint_avm2::{Avm2, MethodId, Scope};
use flint_swf::{StreamDecoder, Tag, parse_tag};

pub fn verify(bytes: &[u8]) -> Result<String, String> {
    let mut d = StreamDecoder::new();
    d.push(bytes).map_err(|e| e.to_string())?;
    let _ = d.finish();
    let version = d.header().map(|h| h.version).unwrap_or(10);
    let mut avm = Avm2::new(&[flint_core::avm2::DECLS]);
    avm.swf_version = version;
    let dom = avm.new_domain(Some(flint_avm2::domain::PLAYER));
    let mut out = String::new();
    let mut abcs = 0;
    while let Some(rec) = d.next_tag() {
        if let Ok((Tag::DoAbc { data, .. }, _)) = parse_tag(&rec, version) {
            let first = avm.scripts.len();
            match avm.load_abc(Rc::from(data), dom) {
                Ok(_) => abcs += 1,
                Err(e) => {
                    let _ = writeln!(out, "parse: {e}");
                    continue;
                }
            }
            if let Some(abc) = avm.scripts.get(first).and_then(|s| s.abc.clone()) {
                for i in 0..abc.file.classes.len() as u32 {
                    if avm.link_class(&abc, i).is_none() {
                        let _ = writeln!(out, "class {i} does not link");
                    }
                }
            }
        }
    }
    let (mut ok, mut bad) = (0, 0);
    let mut kinds: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for i in 0..avm.methods.len() as u32 {
        if avm.methods[i as usize].body.is_none() {
            continue;
        }
        match flint_avm2::verify::compile(&mut avm, MethodId(i), &Scope::default(), true) {
            Ok(_) => ok += 1,
            Err((id, msg)) => {
                bad += 1;
                let n = avm.method_name(MethodId(i));
                let x = &avm.methods[i as usize];
                let b = &x.abc.file.bodies[x.body.unwrap_or(0) as usize];
                let hex: Vec<String> = b.code.iter().take(24).map(|c| format!("{c:02x}")).collect();
                let n = format!("{n} method {} of {} bytes: {}", x.idx, b.code.len(), hex.join(" "));
                let e = kinds.entry(format!("#{id} {msg}")).or_insert((0, n));
                e.0 += 1;
            }
        }
    }
    let _ = writeln!(out, "{abcs} abc, {} classes, {ok} methods ok, {bad} bad", avm.classes.len());
    for (k, (n, m)) in kinds {
        let _ = writeln!(out, "  {n} x {k} (first {m})");
    }
    Ok(out)
}
