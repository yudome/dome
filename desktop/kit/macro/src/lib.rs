use kit_theme::Theme;
use proc_macro::{Delimiter, Span, TokenStream, TokenTree};
use std::path::{Path, PathBuf};

fn fail(why: &str) -> TokenStream { format!("::core::compile_error!({why:?});").parse().unwrap() }

fn strings(input: TokenStream) -> Result<Vec<String>, String> {
    let mut out = vec![];
    for t in input {
        match t {
            TokenTree::Literal(l) => {
                let text = l.to_string();
                out.push(text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).ok_or("a theme is a file name in quotes")?.to_string());
            }
            TokenTree::Punct(p) if p.as_char() == ',' => {}
            TokenTree::Group(g) if g.delimiter() == Delimiter::None => out.extend(strings(g.stream())?),
            t => return Err(format!("expected a file name in quotes, found `{t}`")),
        }
    }
    if out.is_empty() { Err("name at least one theme file".into()) } else { Ok(out) }
}

fn find(name: &str) -> Result<PathBuf, String> {
    let beside = Span::call_site().local_file().and_then(|f| f.parent().map(|d| d.join(name))).filter(|p| p.is_file());
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?).join(name);
    let found = if root.is_file() { root } else { beside.ok_or_else(|| format!("no theme file at {}", root.display()))? };
    found.canonicalize().map_err(|e| format!("{}: {e}", found.display()))
}

fn shown(path: &Path) -> &Path {
    let shared = std::env::var_os("DOME_SHARED_BUILD").and_then(|_| std::env::current_dir().ok()?.canonicalize().ok());
    shared.and_then(|here| path.strip_prefix(here).ok()).unwrap_or(path)
}

fn source(path: &Path, theme: &Theme, root: &str) -> String {
    let dir = path.parent().unwrap();
    let name = shown(path);
    let files: String = theme.files().into_iter().filter(|f| dir.join(f).is_file()).map(|f| format!("({f:?}, ::core::include_str!({:?})),", dir.join(f))).collect();
    format!("{root}::Source::new({name:?}, ::core::include_str!({path:?}), &[{files}])")
}

fn names(theme: &Theme, skip: Option<&Theme>, root: &str) -> String {
    theme.names().filter(|(s, _)| *s != "font").map(|(section, all)| {
        let old = skip.map_or(0, |b| b.names().find(|(s, _)| *s == section).unwrap().1.len());
        let kind = match section { "text" => "Style".into(), "icon" => "Glyph".into(), s => s[..1].to_uppercase() + &s[1..] };
        let consts: String = all.iter().enumerate().skip(old).map(|(i, n)| format!("pub const {}: {root}::{kind} = {root}::{kind}::named({i});", n.to_uppercase().replace('-', "_"))).collect();
        let known = if skip.is_some() { format!("pub use {root}::{section}::*;") } else { String::new() };
        format!("#[allow(unused_imports, dead_code)] pub mod {section} {{ {known} {consts} }}")
    }).collect()
}

#[proc_macro]
pub fn base(input: TokenStream) -> TokenStream {
    let made = strings(input).and_then(|f| find(&f[0])).and_then(|path| {
        let theme = Theme::open(&path, None)?;
        Ok(format!("{} pub static BASE: crate::Source = {};", names(&theme, None, "crate"), source(&path, &theme, "crate")))
    });
    made.map_or_else(|e| fail(&e), |s| s.parse().unwrap())
}

#[proc_macro]
pub fn theme(input: TokenStream) -> TokenStream {
    let made = strings(input).and_then(|files| {
        let base_path = match std::env::var("DOME_KIT_THEME") {
            Ok(path) if !path.is_empty() => PathBuf::from(path),
            _ => PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?).join("../kit/theme.toml"),
        };
        let base = Theme::open(&base_path, None)?;
        let mut all = vec![];
        for f in files {
            let path = find(&f)?;
            let theme = Theme::open(&path, Some(&base))?;
            if let Some((_, first)) = all.first() { theme.same_names(first).map_err(|e| format!("{}: {e}", path.display()))? }
            all.push((path, theme));
        }
        let sources: String = all.iter().map(|(p, t)| source(p, t, "::kit") + ",").collect();
        Ok(format!("{} pub static THEMES: &[::kit::Source] = &[{sources}];", names(&all[0].1, Some(&base), "::kit")))
    });
    made.map_or_else(|e| fail(&e), |s| s.parse().unwrap())
}
