use crate::{Problem, Rule, code::{File, in_kit, short}};
use proc_macro2::{TokenStream, TokenTree};
use std::{collections::HashSet, fs, path::{Path, PathBuf}};
use syn::{Expr, Lit, Macro, spanned::Spanned, visit::{self, Visit}};

const TOKENS: [&str; 11] = ["Color", "Size", "Space", "Radius", "Line", "Alpha", "Style", "Motion", "Shadow", "Glyph", "Effect"];
const PARTS: &str = "a part from `kit`; if none fits, add one there";

fn hex(s: &str) -> bool { s.strip_prefix('#').map(|h| (h, 3)).or_else(|| s.strip_prefix("0x").map(|h| (h, 6))).is_some_and(|(h, least)| h.len() >= least && matches!(h.len(), 3 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit())) }
fn shader(s: &str) -> bool { [concat!("@", "fragment"), concat!("@", "vertex"), concat!("vec4", "<f32>")].iter().any(|w| s.contains(w)) }
fn rune(name: &str) -> bool { name == "rune" || name.starts_with("rune_") || name.starts_with("rune-") }

struct Look<'a> { path: &'a str, found: Vec<Problem> }

impl Look<'_> {
    fn say(&mut self, rule: Rule, line: usize, what: String, instead: &str) {
        if !self.found.iter().any(|p| p.rule == rule && p.line == line) { self.found.push(Problem { rule, at: self.path.into(), line, what, instead: instead.into() }) }
    }
    fn text(&mut self, s: &str, line: usize) {
        if hex(s) { self.say(Rule::Raw, line, format!("the raw color {s}"), "a name from `kit::color`, or a new one in the theme's [new.color]") }
        if shader(s) { self.say(Rule::Raw, line, "a raw shader".into(), "`kit::Shader` with a name from `kit::effect`, or a new one in the theme's [new.effect]") }
    }
    fn name(&mut self, first: &str, line: usize) { if rune(first) { self.say(Rule::Rune, line, format!("`{first}` used outside `kit`"), PARTS) } }
    fn tokens(&mut self, all: TokenStream) {
        let mut old = String::new();
        for t in all {
            let line = t.span().start().line;
            match &t {
                TokenTree::Group(g) => self.tokens(g.stream()),
                TokenTree::Literal(l) => match syn::parse_str::<Lit>(&l.to_string()) { Ok(Lit::Str(s)) => self.text(&s.value(), line), Ok(Lit::Int(n)) if old != "." && hex(&n.to_string()) => self.text(&n.to_string(), line), _ => {} },
                TokenTree::Ident(i) if old != "." && rune(&i.to_string()) => self.name(&i.to_string(), line),
                _ => {}
            }
            old = t.to_string();
        }
    }
}

impl<'a> Visit<'a> for Look<'_> {
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) { if !crate::code::is_test(&m.attrs) { visit::visit_item_mod(self, m) } }
    fn visit_path(&mut self, p: &'a syn::Path) {
        if (p.segments.len() > 1 || p.leading_colon.is_some()) && let Some(s) = p.segments.first() { self.name(&s.ident.to_string(), s.ident.span().start().line) }
        visit::visit_path(self, p);
    }
    fn visit_use_tree(&mut self, t: &'a syn::UseTree) {
        fn firsts(t: &syn::UseTree, out: &mut Vec<(String, usize)>) {
            let mut add = |i: &syn::Ident| out.push((i.to_string(), i.span().start().line));
            match t { syn::UseTree::Path(p) => add(&p.ident), syn::UseTree::Name(n) => add(&n.ident), syn::UseTree::Rename(r) => add(&r.ident), syn::UseTree::Group(g) => g.items.iter().for_each(|t| firsts(t, out)), syn::UseTree::Glob(_) => {} }
        }
        let mut all = vec![];
        firsts(t, &mut all);
        for (name, line) in all { self.name(&name, line) }
    }
    fn visit_item_extern_crate(&mut self, e: &'a syn::ItemExternCrate) { self.name(&e.ident.to_string(), e.span().start().line) }
    fn visit_lit(&mut self, l: &'a Lit) {
        let line = l.span().start().line;
        match l { Lit::Str(s) => self.text(&s.value(), line), Lit::Int(n) => { let s = n.to_string(); if hex(&s) { self.text(&s, line) } } _ => {} }
    }
    fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
        if let Expr::Path(p) = &*c.func {
            let names: Vec<String> = p.path.segments.iter().rev().take(2).map(|s| s.ident.to_string()).collect();
            if let [f, owner] = &names[..] && f == "named" && TOKENS.contains(&owner.as_str()) {
                self.say(Rule::Raw, c.span().start().line, format!("a raw {}", owner.to_lowercase()), &format!("a name from `kit::{}`, or a new one in the theme", section(owner)));
            }
        }
        visit::visit_expr_call(self, c);
    }
    fn visit_macro(&mut self, m: &'a Macro) {
        self.visit_path(&m.path);
        self.tokens(m.tokens.clone());
    }
}

fn section(owner: &str) -> String { match owner { "Style" => "text".into(), "Glyph" => "icon".into(), o => o.to_lowercase() } }

pub fn problems(root: &Path, paths: &[PathBuf], files: &[File]) -> Result<Vec<Problem>, String> {
    let mut out = vec![];
    for f in files.iter().filter(|f| !f.kit) {
        let mut look = Look { path: &f.path, found: vec![] };
        look.visit_file(&f.ast);
        out.extend(look.found);
    }
    let mut named: HashSet<PathBuf> = HashSet::new();
    for p in paths.iter().filter(|p| p.extension().is_some_and(|e| e == "toml") && !in_kit(&short(root, p))) {
        let at = short(root, p);
        let table: toml::Table = fs::read_to_string(p).map_err(|e| format!("{at}: {e}"))?.parse().map_err(|e| format!("{at}: {e}"))?;
        for effects in [table.get("effect"), table.get("new").and_then(|n| n.get("effect"))].into_iter().flatten().filter_map(|e| e.as_table()) {
            named.extend(effects.values().filter_map(|v| v.as_str()).map(|v| p.parent().unwrap_or(root).join(v)));
        }
        if p.file_name().is_some_and(|n| n == "Cargo.toml") {
            for deps in ["dependencies", "dev-dependencies", "build-dependencies"].iter().filter_map(|d| table.get(*d)?.as_table()) {
                for d in deps.keys().filter(|d| rune(d)) { out.push(Problem { rule: Rule::Rune, at: at.clone(), line: 0, what: format!("`{d}` is a dependency outside `kit`"), instead: PARTS.into() }) }
            }
        }
    }
    for p in paths.iter().filter(|p| p.extension().is_some_and(|e| e == "wgsl") && !in_kit(&short(root, p)) && !named.contains(*p)) {
        out.push(Problem { rule: Rule::Raw, at: short(root, p), line: 0, what: "a raw shader that no theme names".into(), instead: "`kit::Shader`, with this file named in the theme's [new.effect]".into() });
    }
    Ok(out)
}
