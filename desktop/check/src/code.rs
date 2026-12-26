use std::{collections::BTreeSet, fs, path::{Path, PathBuf}};
use syn::{Attribute, Block, ImplItem, Item, Type, spanned::Spanned};

pub struct File { pub path: String, pub kit: bool, pub tests: bool, pub ast: syn::File }

pub struct Fun<'a> { pub at: String, pub name: String, pub line: usize, pub kit: bool, pub block: &'a Block }

pub fn short(root: &Path, p: &Path) -> String { p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/") }

pub fn in_kit(path: &str) -> bool { path.starts_with("kit/") }

pub fn read(root: &Path, paths: &[PathBuf]) -> Result<Vec<File>, String> {
    paths.iter().filter(|p| p.extension().is_some_and(|e| e == "rs")).map(|p| {
        let path = short(root, p);
        let text = fs::read_to_string(p).map_err(|e| format!("{path}: {e}"))?;
        let ast = syn::parse_file(&text).map_err(|e| format!("{path}:{}: {e}", e.span().start().line))?;
        Ok(File { kit: in_kit(&path), tests: path.split('/').any(|s| s == "tests"), path, ast })
    }).collect()
}

pub fn is_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") || a.path().is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|i| i == "test"))
}

fn type_name(t: &Type) -> String {
    match t { Type::Path(p) => p.path.segments.last().map_or(String::new(), |s| s.ident.to_string()), Type::Reference(r) => type_name(&r.elem), _ => String::new() }
}

fn gather<'a>(items: &'a [Item], file: &File, out: &mut Vec<Fun<'a>>) {
    let mut add = |name: String, line: usize, block: &'a Block| out.push(Fun { at: format!("{}#{name}", file.path), name, line, kit: file.kit, block });
    for item in items {
        match item {
            Item::Fn(f) if !is_test(&f.attrs) => add(f.sig.ident.to_string(), f.sig.span().start().line, &f.block),
            Item::Impl(i) if !is_test(&i.attrs) => {
                let owner = i.trait_.as_ref().and_then(|(_, path, _)| path.segments.last()).and_then(|s| match &s.arguments {
                    syn::PathArguments::AngleBracketed(a) if s.ident == "From" => a.args.first().and_then(|a| if let syn::GenericArgument::Type(t) = a { Some(type_name(t)) } else { None }),
                    _ => None,
                }).unwrap_or_else(|| type_name(&i.self_ty));
                for m in &i.items { if let ImplItem::Fn(f) = m && !is_test(&f.attrs) { add(format!("{owner}::{}", f.sig.ident), f.sig.span().start().line, &f.block) } }
            }
            _ => {}
        }
    }
    for item in items { if let Item::Mod(m) = item && !is_test(&m.attrs) && let Some((_, inner)) = &m.content { gather(inner, file, out) } }
}

pub fn funs(files: &[File]) -> Vec<Fun<'_>> {
    let mut out = vec![];
    for f in files.iter().filter(|f| !f.tests) { gather(&f.ast.items, f, &mut out) }
    out.sort_by_key(|f| !f.kit);
    out
}

pub fn parts(files: &[File]) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for item in files.iter().filter(|f| !f.tests).flat_map(|f| &f.ast.items) {
        if let Item::Macro(m) = item && m.mac.path.is_ident("part") && let Some(proc_macro2::TokenTree::Ident(i)) = m.mac.tokens.clone().into_iter().next() { all.insert(i.to_string()); }
    }
    all
}
