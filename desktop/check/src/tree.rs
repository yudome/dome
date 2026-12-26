use crate::{Problem, Rule, alike::point, code::{File, funs}};
use std::collections::{BTreeSet, HashMap};
use syn::{Block, Expr, Pat, Stmt};

const LEAST: usize = 6;
const TOO_CLOSE: f64 = 0.85;

#[derive(Clone, Debug, PartialEq)]
pub struct Leaf { name: String, inside: Vec<Leaf> }

struct Reader<'a> { parts: &'a BTreeSet<String>, known: HashMap<String, Vec<Leaf>> }

impl Reader<'_> {
    fn block(&mut self, b: &Block) -> Vec<Leaf> {
        let mut last = vec![];
        for s in &b.stmts {
            match s {
                Stmt::Local(l) => if let (Some(init), Pat::Ident(p)) = (&l.init, match &l.pat { Pat::Type(t) => &*t.pat, p => p }) { let made = self.read(&init.expr); self.known.insert(p.ident.to_string(), made); }
                Stmt::Expr(Expr::Assign(a), _) => if let Expr::Path(p) = &*a.left && let Some(i) = p.path.get_ident() { let made = self.read(&a.right); self.known.insert(i.to_string(), made); }
                Stmt::Expr(e, None) => last = self.read(e),
                Stmt::Expr(Expr::Return(r), _) => if let Some(e) = &r.expr { last = self.read(e) }
                _ => {}
            }
        }
        last
    }

    fn read(&mut self, e: &Expr) -> Vec<Leaf> {
        match e {
            Expr::Call(c) => {
                let inside: Vec<Leaf> = c.args.iter().flat_map(|a| self.read(a)).collect();
                let Expr::Path(p) = &*c.func else { return inside };
                let names: Vec<String> = p.path.segments.iter().rev().take(2).map(|s| s.ident.to_string()).collect();
                match &names[..] {
                    [make, owner] if self.parts.contains(owner) => vec![Leaf { name: format!("{owner}::{make}"), inside }],
                    _ => inside,
                }
            }
            Expr::MethodCall(m) => {
                let mut made = self.read(&m.receiver);
                if m.method.to_string().starts_with("on_") { return made }
                let inside: Vec<Leaf> = m.args.iter().flat_map(|a| self.read(a)).collect();
                match made.last_mut() { Some(l) => l.inside.extend(inside), None => made = inside }
                made
            }
            Expr::Path(p) => p.path.get_ident().and_then(|i| self.known.get(&i.to_string()).cloned()).unwrap_or_default(),
            Expr::Closure(c) => self.read(&c.body),
            Expr::Block(b) => self.block(&b.block),
            Expr::If(i) => { let mut a = self.block(&i.then_branch); if let Some((_, e)) = &i.else_branch { a.extend(self.read(e)) } a }
            Expr::Match(m) => m.arms.iter().flat_map(|a| self.read(&a.body)).collect(),
            Expr::Array(a) => a.elems.iter().flat_map(|e| self.read(e)).collect(),
            Expr::Tuple(t) => t.elems.iter().flat_map(|e| self.read(e)).collect(),
            Expr::Paren(p) => self.read(&p.expr),
            Expr::Reference(r) => self.read(&r.expr),
            Expr::Try(t) => self.read(&t.expr),
            _ => vec![],
        }
    }
}

fn flat(all: &[Leaf], out: &mut Vec<String>) { for l in all { out.push(l.name.clone()); flat(&l.inside, out); out.push(")".into()) } }

fn same(a: &[String], b: &[String]) -> f64 {
    let mut row = vec![0usize; b.len() + 1];
    for x in a {
        let mut corner = 0;
        for (j, y) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = if x == y { corner + 1 } else { up.max(row[j]) };
            corner = up;
        }
    }
    2.0 * row[b.len()] as f64 / (a.len() + b.len()) as f64
}

pub fn problems(files: &[File], parts: &BTreeSet<String>) -> Vec<Problem> {
    let trees: Vec<_> = funs(files).into_iter().filter_map(|f| {
        let mut reader = Reader { parts, known: HashMap::new() };
        let mut line = vec![];
        flat(&reader.block(f.block), &mut line);
        (line.len() >= 2 * LEAST).then_some((f, line))
    }).collect();
    trees.iter().enumerate().filter_map(|(i, (f, mine))| {
        let (old, near) = trees[..i].iter().map(|(g, theirs)| (g, same(mine, theirs))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (near >= TOO_CLOSE).then(|| Problem { rule: Rule::SameTree, at: f.at.clone(), line: f.line, what: format!("`{}` draws {:.0}% the same tree as {}", f.name, near * 100.0, point(old)), instead: format!("{}, and give it what differs", point(old)) })
    }).collect()
}
