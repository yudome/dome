use crate::{Problem, Rule, code::{File, Fun, funs}};
use proc_macro2::{TokenStream, TokenTree};
use std::collections::HashMap;
use quote::ToTokens;

const LEAST: usize = 60;
const TOO_CLOSE: f64 = 0.75;
const RUN: usize = 4;

fn words(all: TokenStream, out: &mut Vec<String>) {
    let all: Vec<TokenTree> = all.into_iter().collect();
    for (i, t) in all.iter().enumerate() {
        let next = |s: &str| all.get(i + 1).is_some_and(|n| n.to_string() == s);
        let called = matches!(all.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == proc_macro2::Delimiter::Parenthesis);
        let after = i > 0 && matches!(all[i - 1].to_string().as_str(), "." | ":");
        match t {
            TokenTree::Group(g) => { let (a, b) = match g.delimiter() { proc_macro2::Delimiter::Parenthesis => ("(", ")"), proc_macro2::Delimiter::Brace => ("{", "}"), _ => ("[", "]") }; out.push(a.into()); words(g.stream(), out); out.push(b.into()) }
            TokenTree::Literal(_) => out.push("#".into()),
            TokenTree::Punct(p) => out.push(p.to_string()),
            TokenTree::Ident(n) => { let n = n.to_string(); let own = called || after || next(":") || next("!") || n.starts_with(char::is_uppercase) || syn::parse_str::<syn::Ident>(&n).is_err(); out.push(if own { n } else { "_".into() }) }
        }
    }
}

fn runs(words: &[String]) -> HashMap<&[String], usize> {
    let mut all = HashMap::new();
    for w in words.windows(RUN) { *all.entry(w).or_default() += 1 }
    all
}

pub fn share<K: std::hash::Hash + Eq>(a: &HashMap<K, usize>, b: &HashMap<K, usize>) -> f64 {
    let both: usize = a.iter().map(|(k, n)| b.get(k).map_or(0, |m| *n.min(m))).sum();
    2.0 * both as f64 / (a.values().sum::<usize>() + b.values().sum::<usize>()).max(1) as f64
}

pub fn point(a: &Fun) -> String { format!("`{}` in {}:{}", a.name, a.at.split('#').next().unwrap(), a.line) }

pub fn problems(files: &[File]) -> Vec<Problem> {
    let all: Vec<(Fun, Vec<String>)> = funs(files).into_iter().map(|f| { let mut w = vec![]; words(f.block.to_token_stream(), &mut w); (f, w) }).filter(|(_, w)| w.len() >= LEAST).collect();
    let counted: Vec<_> = all.iter().map(|(f, w)| (f, runs(w))).collect();
    counted.iter().enumerate().filter_map(|(i, (f, mine))| {
        let (old, near) = counted[..i].iter().map(|(g, theirs)| (g, share(mine, theirs))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (near >= TOO_CLOSE).then(|| Problem { rule: Rule::Copy, at: f.at.clone(), line: f.line, what: format!("`{}` is {:.0}% the same code as {}", f.name, near * 100.0, point(old)), instead: format!("{}, and give it what differs", point(old)) })
    }).collect()
}
