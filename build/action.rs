use std::{
    collections::{BTreeMap, HashMap},
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Error, Result, Write},
    os::unix::{ffi::{OsStrExt, OsStringExt}, fs::{MetadataExt, symlink}, process::{CommandExt, ExitStatusExt}},
    path::{Component, Path, PathBuf},
    process::{Command, ExitStatus, Stdio, exit},
    time::UNIX_EPOCH,
};

const INHERITED: &[&str] = &[
    "RUSTC_LOG", "RUST_BACKTRACE", "PATH", "PWD", "HOME", "RUSTUP_HOME", "TMPDIR",
    "LOCALAPPDATA", "PROGRAMDATA", "TEMP", "TMP",
    "EXECUTION_ID", "SESSION_ID", "ACTION_DIGEST", "RE_PLATFORM", "BUDGET_ENTITY",
    "CAS_DAEMON_PORT", "CAS_DAEMON_ADDR", "USER", "DOTSLASH_CACHE", "SYSTEMROOT",
    "USERNAME", "CHGDISABLE",
    "NIX_BINTOOLS", "NIX_BINTOOLS_FOR_TARGET", "NIX_CC", "NIX_CC_FOR_TARGET",
    "NIX_CFLAGS_COMPILE", "NIX_CFLAGS_COMPILE_FOR_TARGET", "NIX_COREFOUNDATION_RPATH",
    "NIX_DEBUG", "NIX_DONT_SET_RPATH", "NIX_DONT_SET_RPATH_FOR_BUILD",
    "NIX_ENFORCE_NO_NATIVE", "NIX_HARDENING_ENABLE", "NIX_IGNORE_LD_THROUGH_GCC",
    "NIX_LDFLAGS", "NIX_LDFLAGS_FOR_TARGET", "NIX_NO_SELF_RPATH",
];
const INHERITED_PREFIXES: &[&str] = &[
    "NIX_BINTOOLS_WRAPPER_TARGET_HOST_", "NIX_BINTOOLS_WRAPPER_TARGET_TARGET_",
    "NIX_CC_WRAPPER_TARGET_HOST_", "NIX_CC_WRAPPER_TARGET_TARGET_",
];
const OUT_DIR: &[u8] = b"${__BUILDSCRIPT_OUT_DIR__}";
const SEPARATOR: &[u8] = b"--rustc-action-separator";

type Bytes = Vec<u8>;

fn bad(why: &str) -> Error { Error::other(why.to_string()) }
fn text(bytes: &[u8]) -> OsString { OsString::from_vec(bytes.to_vec()) }
fn path(bytes: &[u8]) -> &Path { Path::new(OsStr::from_bytes(bytes)) }
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> { hay.windows(needle.len()).position(|w| w == needle) }

fn pair(bytes: &[u8]) -> Option<(Bytes, Bytes)> {
    let at = find(bytes, b"=")?;
    Some((bytes[..at].to_vec(), bytes[at + 1..].to_vec()))
}

enum Json {
    Bare(String),
    Text(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    fn parse(bytes: &[u8]) -> Option<Json> {
        let mut p = Parser { text: std::str::from_utf8(bytes).ok()?, at: 0 };
        let value = p.value(0)?;
        p.space();
        (p.at == p.text.len()).then_some(value)
    }

    fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Map(items) => items.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, value: Json) {
        let Json::Map(items) = self else { return };
        match items.iter_mut().find(|(key, _)| key == name) {
            Some(item) => item.1 = value,
            None => items.push((name.into(), value)),
        }
    }

    fn text(&self) -> Option<&str> { if let Json::Text(t) = self { Some(t) } else { None } }
    fn list(&self) -> Option<&[Json]> { if let Json::List(l) = self { Some(l) } else { None } }

    fn write(&self, out: &mut String) {
        match self {
            Json::Bare(word) => out.push_str(word),
            Json::Text(t) => quote(t, out),
            Json::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 { out.push(',') }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Map(items) => {
                out.push('{');
                for (i, (key, value)) in items.iter().enumerate() {
                    if i > 0 { out.push(',') }
                    quote(key, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

fn quote(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => for unit in c.encode_utf16(&mut [0; 2]) { out.push_str(&format!("\\u{unit:04x}")) },
        }
    }
    out.push('"');
}

struct Parser<'a> { text: &'a str, at: usize }

impl Parser<'_> {
    fn peek(&self) -> Option<u8> { self.text.as_bytes().get(self.at).copied() }
    fn space(&mut self) { while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) { self.at += 1 } }

    fn take(&mut self, byte: u8) -> Option<()> {
        self.space();
        (self.peek()? == byte).then(|| self.at += 1)
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > 500 { return None }
        self.space();
        match self.peek()? {
            b'"' => self.string().map(Json::Text),
            b'[' => {
                self.at += 1;
                let mut items = vec![];
                if self.take(b']').is_some() { return Some(Json::List(items)) }
                loop {
                    items.push(self.value(depth + 1)?);
                    if self.take(b']').is_some() { return Some(Json::List(items)) }
                    self.take(b',')?;
                }
            }
            b'{' => {
                self.at += 1;
                let mut map = Json::Map(vec![]);
                if self.take(b'}').is_some() { return Some(map) }
                loop {
                    self.space();
                    let key = self.string()?;
                    self.take(b':')?;
                    let value = self.value(depth + 1)?;
                    map.set(&key, value);
                    if self.take(b'}').is_some() { return Some(map) }
                    self.take(b',')?;
                }
            }
            _ => {
                let rest = &self.text[self.at..];
                let word = &rest[..rest.find(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c)).unwrap_or(rest.len())];
                let number = word.trim_start_matches('-').starts_with(|c: char| c.is_ascii_digit()) && word.parse::<f64>().is_ok();
                if !number && !["true", "false", "null"].contains(&word) { return None }
                self.at += word.len();
                Some(Json::Bare(word.into()))
            }
        }
    }

    fn hex(&mut self) -> Option<u16> {
        let digits = self.text.get(self.at..self.at + 4)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) { return None }
        self.at += 4;
        u16::from_str_radix(digits, 16).ok()
    }

    fn string(&mut self) -> Option<String> {
        if self.peek()? != b'"' { return None }
        self.at += 1;
        let mut out = String::new();
        loop {
            let c = self.text[self.at..].chars().next()?;
            self.at += c.len_utf8();
            match c {
                '"' => return Some(out),
                '\\' => {
                    let escape = self.peek()?;
                    self.at += 1;
                    out.push(match escape {
                        b'"' | b'\\' | b'/' => escape as char,
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let mut units = vec![self.hex()?];
                            if (0xd800..0xdc00).contains(&units[0]) {
                                if !self.text[self.at..].starts_with("\\u") { return None }
                                self.at += 2;
                                units.push(self.hex()?);
                            }
                            let mut found = char::decode_utf16(units);
                            let c = found.next()?.ok()?;
                            if found.next().is_some() { return None }
                            c
                        }
                        _ => return None,
                    });
                }
                c if c < ' ' => return None,
                c => out.push(c),
            }
        }
    }
}

fn absolute(given: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in env::current_dir()?.join(given).components() {
        match part {
            Component::ParentDir => { out.pop(); }
            Component::CurDir => {}
            part => out.push(part),
        }
    }
    Ok(out)
}

fn relative(target: &Path, start: &Path) -> Result<PathBuf> {
    let (target, start) = (absolute(target)?, absolute(start)?);
    let shared = target.components().zip(start.components()).take_while(|(a, b)| a == b).count();
    let up = start.components().skip(shared).map(|_| Component::ParentDir);
    Ok(up.chain(target.components().skip(shared)).collect())
}

fn links(args: &[Bytes]) -> Option<Result<()>> {
    let (mut out, mut artifacts, mut flat) = (None, None, false);
    for arg in args {
        if arg == b"--flat" { flat = true; continue }
        let (name, value) = pair(arg)?;
        match name.as_slice() {
            b"--out-dir" => out = Some(value),
            b"--artifacts" => artifacts = Some(value),
            b"--name" => {}
            _ => return None,
        }
    }
    if !flat { return None }
    Some(link(path(&out?), path(&artifacts?)))
}

fn link(out: &Path, artifacts: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    let data = Json::parse(&fs::read(artifacts)?).ok_or_else(|| bad("the list of crates is not JSON"))?;
    let wrong = || bad("the list of crates has another form");
    let mut names = BTreeMap::new();
    for list in ["crates", "proc_macros"] {
        for entry in data.get(list).and_then(Json::list).ok_or_else(wrong)? {
            if matches!(entry, Json::Bare(word) if word == "null") { continue }
            let [artifact, crate_name] = entry.list().ok_or_else(wrong)? else { return Err(wrong()) };
            let artifact = artifact.text().ok_or_else(wrong)?;
            let mut name = artifact.rsplit('/').next().unwrap_or(artifact).to_string();
            if let Some(file) = crate_name.text() {
                let suffix = name.rsplit_once('-').ok_or_else(wrong)?.1;
                name = format!("lib{}-{suffix}", fs::read_to_string(file)?.trim());
            }
            let hidden = name.len() - name.trim_start_matches('.').len();
            let dot = name[hidden..].rfind('.').map_or(name.len(), |at| at + hidden);
            let (stem, extension) = (name[..dot].to_string(), name[dot..].to_string());
            let mut counter = 0;
            while names.contains_key(&name) {
                counter += 1;
                name = format!("{stem}-{counter}{extension}");
            }
            names.insert(name, artifact.to_string());
        }
    }
    for (name, artifact) in names { symlink(relative(Path::new(&artifact), out)?, out.join(name))? }
    Ok(())
}

fn spread(args: &[Bytes], out: &mut Vec<Bytes>) -> Result<()> {
    for arg in args {
        let Some(file) = arg.strip_prefix(b"@") else { out.push(arg.clone()); continue };
        let found = fs::read(path(file))?;
        let lines: Vec<Bytes> = found.strip_suffix(b"\n").unwrap_or(&found).split(|b| *b == b'\n').map(<[u8]>::to_vec).collect();
        if !found.is_empty() { spread(&lines, out)? }
    }
    Ok(())
}

fn evaluate(arg: &[u8]) -> Result<Bytes> {
    let (mut out, mut rest) = (vec![], arg);
    while let Some(at) = find(rest, b"$(") {
        out.extend(&rest[..at]);
        rest = &rest[at..];
        let cat = rest.strip_prefix(b"$(cat ");
        let Some(inside) = cat.or(rest.strip_prefix(b"$(abspath ")) else {
            out.extend(b"$(");
            rest = &rest[2..];
            continue;
        };
        let end = find(inside, b")").ok_or_else(|| bad("a $( is not closed"))?;
        let file = path(&inside[..end]);
        if cat.is_some() { out.extend(fs::read_to_string(file)?.trim().as_bytes()) } else { out.extend(absolute(file)?.as_os_str().as_bytes()) }
        rest = &inside[end + 1..];
    }
    out.extend(rest);
    Ok(out)
}

fn unescape(value: &[u8]) -> Result<Bytes> {
    let (mut out, mut at) = (vec![], 0);
    while at < value.len() {
        let next = value.get(at + 1).copied().unwrap_or(0);
        if value[at] != b'\\' { out.push(value[at]); at += 1; continue }
        let plain = match next { b'\\' => b'\\', b'n' => b'\n', b'r' => b'\r', b'v' => 0x0b, b'f' => 0x0c, _ => 0 };
        if plain != 0 { out.push(plain); at += 2; continue }
        let size = match next { b'x' => 2, b'u' => 4, _ => 0 };
        let digits = value.get(at + 2..at + 2 + size).filter(|d| size > 0 && d.iter().all(u8::is_ascii_hexdigit));
        let Some(digits) = digits else { out.push(b'\\'); at += 1; continue };
        let code = digits.iter().fold(0, |sum, d| sum * 16 + (*d as char).to_digit(16).unwrap_or(0));
        let c = char::from_u32(code).ok_or_else(|| bad("half of a character"))?;
        out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
        at += 2 + size;
    }
    Ok(out)
}

#[derive(Default)]
struct Compile {
    diag_json: Option<Bytes>,
    diag_txt: Option<Bytes>,
    target: Option<String>,
    crates: BTreeMap<String, String>,
    env: BTreeMap<Bytes, Bytes>,
    rustc: Vec<Bytes>,
    args: Vec<Bytes>,
}

fn read(argv: &[Bytes]) -> Result<Compile> {
    let mut args = vec![];
    spread(argv, &mut args)?;
    let mut c = Compile::default();
    for (key, value) in env::vars_os() {
        let (key, value) = (key.into_vec(), value.into_vec());
        if INHERITED.iter().any(|name| name.as_bytes() == key) || INHERITED_PREFIXES.iter().any(|p| key.starts_with(p.as_bytes())) { c.env.insert(key, value); }
    }
    let form = || bad("expected key=value");
    let utf8 = |bytes: Bytes| String::from_utf8(bytes).map_err(|_| bad("not UTF-8"));
    let (mut remap, mut paths) = (None, vec![]);
    let first = args.iter().position(|arg| !arg.starts_with(b"--")).unwrap_or(args.len());
    for arg in &args[..first] {
        let (name, value) = pair(arg).ok_or_else(form)?;
        match name.as_slice() {
            b"--diag-json" => c.diag_json = Some(value),
            b"--diag-txt" => c.diag_txt = Some(value),
            b"--remap-cwd-prefix" => remap = Some(value),
            b"--buck-target" => c.target = Some(utf8(value)?),
            b"--env" => {
                let (key, value) = pair(&value).ok_or_else(form)?;
                c.env.insert(key, evaluate(&unescape(&value)?)?);
            }
            b"--path-env" => {
                let (key, value) = pair(&evaluate(&value)?).ok_or_else(form)?;
                paths.push((key, absolute(path(&value))?.into_os_string().into_vec()));
            }
            b"--crate-map" => {
                let (key, value) = pair(&evaluate(&value)?).ok_or_else(form)?;
                c.crates.insert(utf8(key)?, utf8(value)?);
            }
            _ => return Err(bad("a rare flag")),
        }
    }
    c.env.extend(paths);
    let mut rest = args[first..].iter().map(|arg| evaluate(arg)).collect::<Result<Vec<_>>>()?;
    let at = rest.iter().position(|arg| arg == SEPARATOR).filter(|at| *at > 0).ok_or_else(|| bad("no separator"))?;
    let given = rest.split_off(at + 1);
    rest.pop();
    c.rustc = rest;
    let out_dir = c.env.get(&b"OUT_DIR"[..]).cloned();
    for mut arg in given {
        if let Some(out_dir) = &out_dir {
            let mut from = 0;
            while let Some(at) = find(&arg[from..], OUT_DIR) {
                arg.splice(from + at..from + at + OUT_DIR.len(), out_dir.iter().copied());
                from += at + out_dir.len();
            }
        }
        if let Some(value) = arg.strip_prefix(b"--remap-path-prefix=") {
            let (from, to) = pair(value).ok_or_else(form)?;
            arg = [b"--remap-path-prefix=", &from[..], b"=", to.strip_prefix(b"./").unwrap_or(&to)].concat();
        }
        if let Some(value) = arg.strip_prefix(b"--env-set=") {
            let (key, value) = pair(value).ok_or_else(form)?;
            c.env.insert(key, value);
            continue;
        }
        c.args.push(arg);
    }
    if let Some(to) = remap {
        let here = env::current_dir()?;
        for place in [here.clone(), here.canonicalize()?] {
            c.args.push([b"--remap-path-prefix=", place.as_os_str().as_bytes(), b"=", &to].concat());
        }
    }
    Ok(c)
}

struct Reader<'a> { c: &'a Compile, json: Option<File>, txt: Option<File>, failed: bool }

impl Reader<'_> {
    fn unused(&mut self, diag: &mut Json, names: Vec<String>) {
        if matches!(diag.get("lint_level").and_then(Json::text), Some("deny" | "forbid")) { self.failed = true }
        if let Some(target) = &self.c.target {
            let mut lines: Vec<String> = names.iter().map(|name| self.c.crates.get(name).map_or(name.clone(), |at| format!("{at}: {name}"))).collect();
            lines.sort();
            diag.set("buck_target", Json::Text(target.clone()));
            diag.set("rendered", Json::Text(format!("Target `{target}` has unused dependencies:\n    {}", lines.join("\n    "))));
        }
        let known = names.into_iter().filter_map(|name| self.c.crates.get(&name).map(|at| (name.clone(), Json::Text(at.clone()))));
        diag.set("unused_deps", Json::Map(known.collect()));
    }

    fn line(&mut self, line: &[u8]) -> Result<()> {
        let mut screen = io::stderr().lock();
        let Some(mut diag @ Json::Map(_)) = Json::parse(line) else { return screen.write_all(&[line, b"\n"].concat()) };
        if let Some(names) = diag.get("unused_extern_names") {
            let names: Vec<String> = names.list().unwrap_or(&[]).iter().filter_map(|name| name.text().map(String::from)).collect();
            if names.is_empty() { return Ok(()) }
            self.unused(&mut diag, names);
        } else if diag.get("level").and_then(Json::text) == Some("error") {
            self.failed = true;
        }
        if let Some(file) = &mut self.json {
            let mut out = String::new();
            diag.write(&mut out);
            file.write_all((out + "\n").as_bytes())?;
        }
        let Some(rendered) = diag.get("rendered").and_then(Json::text) else { return Ok(()) };
        let rendered = format!("{rendered}\n");
        if let Some(file) = &mut self.txt { file.write_all(rendered.as_bytes())? }
        screen.write_all(rendered.as_bytes())
    }
}

fn run(c: &Compile, list: &Path) -> Result<i32> {
    let create = |name: &Option<Bytes>| name.as_ref().map(|name| File::create(path(name))).transpose();
    let mut reader = Reader { c, json: create(&c.diag_json)?, txt: create(&c.diag_txt)?, failed: false };
    OpenOptions::new().write(true).create_new(true).open(list)?.write_all(&[c.args.join(&b'\n'), b"\n".to_vec()].concat())?;
    let mut child = Command::new(text(&c.rustc[0]))
        .args(c.rustc[1..].iter().map(|arg| text(arg)))
        .arg(text(&[b"@", list.as_os_str().as_bytes()].concat()))
        .env_clear()
        .envs(c.env.iter().map(|(key, value)| (text(key), text(value))))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut errors = BufReader::new(child.stderr.take().ok_or_else(|| bad("no stderr"))?);
    let mut line = vec![];
    while errors.read_until(b'\n', &mut line)? > 0 {
        reader.line(&line)?;
        line.clear();
    }
    let status = child.wait()?;
    if let Some(signal) = status.signal() {
        eprintln!("Command exited with signal {signal}");
        return Ok(1);
    }
    Ok(status.code().filter(|code| *code != 0).unwrap_or(reader.failed as i32))
}

fn compile(c: &Compile) -> Result<i32> {
    let scratch = ["BUCK_SCRATCH_PATH", "TMPDIR"].iter().find_map(|name| env::var_os(name).filter(|v| !v.is_empty())).unwrap_or("/tmp".into());
    let list = Path::new(&scratch).join(format!("rustc-args-{}-{}.txt", std::process::id(), std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos())));
    let done = run(c, &list);
    let _ = fs::remove_file(&list);
    done
}

fn ended(status: ExitStatus) -> i32 { status.code().unwrap_or_else(|| 256 - status.signal().unwrap_or(1)) }

fn swap(bytes: &[u8], from: &[u8], to: &[u8]) -> Bytes {
    let (mut out, mut rest) = (vec![], bytes);
    while let Some(at) = find(rest, from) {
        out.extend([&rest[..at], to].concat());
        rest = &rest[at + from.len()..];
    }
    out.extend(rest);
    out
}

struct Script { program: Bytes, cfg: Bytes, tuple: Option<Bytes>, manifest: Bytes, cwd: Bytes, out: Bytes, libs: bool, search: bool }

fn script(args: &[Bytes]) -> Option<Script> {
    let (mut given, mut libs, mut search) = (HashMap::new(), false, false);
    for arg in args {
        match arg.as_slice() {
            b"--rustc-link-lib" => libs = true,
            b"--rustc-link-search" => search = true,
            _ => { let (name, value) = pair(arg)?; given.insert(name, value); }
        }
    }
    let mut take = |name: &[u8]| given.remove(name);
    let found = Script {
        program: take(b"--buildscript")?, cfg: take(b"--rustc-cfg")?, tuple: take(b"--rustc-host-tuple"),
        manifest: take(b"--manifest-dir")?, cwd: take(b"--create-cwd")?, out: take(b"--outfile")?, libs, search,
    };
    (given.is_empty() && env::var_os("OUT_DIR").is_some() && (found.tuple.is_some() || env::var_os("TARGET").is_some())).then_some(found)
}

fn cfg(text: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::<String, Vec<&str>>::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (name, value) = line.split_once('=').map_or((line, None), |(name, value)| (name, Some(value)));
        if name.is_empty() { continue }
        found.entry(format!("CARGO_CFG_{}", name.to_uppercase().replace('-', "_"))).or_default().extend(value.map(|v| v.trim_matches('"')));
    }
    found.into_iter().map(|(name, values)| (name, values.join(","))).collect()
}

fn build_script(s: &Script) -> Result<i32> {
    let mut out = File::create(path(&s.out))?;
    let out_dir = absolute(Path::new(&env::var_os("OUT_DIR").unwrap_or_default()))?;
    fs::create_dir_all(&out_dir)?;
    let cwd = path(&s.cwd);
    if !cwd.is_dir() { fs::create_dir(cwd)? }
    for entry in fs::read_dir(path(&s.manifest))? {
        let name = entry?.file_name();
        if name == "rust-toolchain" || name == "rust-toolchain.toml" { continue }
        let link = cwd.join(&name);
        if link.symlink_metadata().is_ok() { fs::remove_file(&link)? }
        symlink(relative(&path(&s.manifest).join(&name), cwd)?, link)?;
    }
    let mut command = Command::new(absolute(path(&s.program))?);
    command.envs(cfg(&fs::read_to_string(path(&s.cfg))?)).env("OUT_DIR", &out_dir).env("CARGO_MANIFEST_DIR", absolute(cwd)?).current_dir(cwd);
    if let (None, Some(tuple)) = (env::var_os("TARGET"), &s.tuple) { command.env("TARGET", fs::read_to_string(path(tuple))?.trim()); }
    for name in ["LD", "CC", "CXX", "AR", "TARGET_CC"] {
        if let Some(tool) = env::var_os(name).filter(|tool| tool.as_bytes().contains(&b'/')) { command.env(name, absolute(Path::new(&tool))?); }
    }
    let done = command.stdin(Stdio::inherit()).stderr(Stdio::inherit()).output()?;
    let mut screen = io::stdout().lock();
    if !done.status.success() {
        screen.write_all(&done.stdout)?;
        return Ok(ended(done.status));
    }
    let (made, here) = (out_dir.to_string_lossy().into_owned(), format!("{}/", env::current_dir()?.display()));
    let inside = |value: &str| value.strip_prefix(&made).filter(|rest| rest.is_empty() || rest.starts_with('/')).map(|rest| format!("${{__BUILDSCRIPT_OUT_DIR__}}{rest}"))
        .or_else(|| value.strip_prefix(&here).map(|rest| format!("$(abspath {rest})")));
    let mut flags = String::new();
    for line in done.stdout.split(|b| *b == b'\n') {
        let known = std::str::from_utf8(line).ok().and_then(|line| {
            let line = line.trim().strip_prefix("cargo:")?;
            let (name, value) = line.strip_prefix(':').unwrap_or(line).split_once('=')?;
            Some(match name {
                "rustc-cfg" => format!("--cfg={value}\n"),
                "rustc-env" => {
                    let at = value.char_indices().skip(1).find(|(_, c)| *c == '=')?.0;
                    let (key, value) = (&value[..at], &value[at + 1..]);
                    format!("--env-set={key}={}\n", inside(value).unwrap_or_else(|| value.into()))
                }
                "rustc-link-lib" if s.libs => format!("-l{value}\n"),
                "rustc-link-search" if s.search && !value.is_empty() => {
                    let at = value.find(|c: char| !c.is_ascii_lowercase()).filter(|at| *at > 0 && value[*at..].starts_with('=') && at + 1 < value.len()).map_or(0, |at| at + 1);
                    inside(&value[at..]).map(|place| format!("-L{}{place}\n", &value[..at])).unwrap_or_default()
                }
                _ => return None,
            })
        });
        match known {
            Some(flag) => flags.push_str(&flag),
            None => writeln!(screen, "{}", String::from_utf8_lossy(line))?,
        }
    }
    out.write_all(flags.as_bytes())?;
    Ok(0)
}

unsafe extern "C" { fn kill(pid: i32, signal: i32) -> i32; }

fn began(state: &Path, here: &Path) -> Result<f64> {
    let mut first = UNIX_EPOCH.elapsed().map_err(Error::other)?.as_secs_f64();
    for record in fs::read_dir(state.parent().unwrap_or(state).join("builds"))? {
        let record = record?;
        let Some(pid) = record.file_name().to_str().and_then(|name| name.parse::<i32>().ok()) else { continue };
        if unsafe { kill(pid, 0) } != 0 { continue }
        let Some(build) = fs::read(record.path()).ok().and_then(|bytes| Json::parse(&bytes)) else { continue };
        if build.get("workspace").and_then(Json::text) != here.to_str() { continue }
        if let Some(Json::Bare(started)) = build.get("started") { first = first.min(started.parse().map_err(Error::other)?) }
    }
    Ok(first)
}

fn changed(folder: &Path, built: &Path, start: f64) -> Result<Option<OsString>> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let place = entry.path();
        if entry.file_type()?.is_dir() {
            if let Some(name) = changed(&place, built, start)? { return Ok(Some(name)) }
            continue;
        }
        let real = place.canonicalize()?;
        let info = real.metadata()?;
        if !info.is_dir() && !real.starts_with(built) && info.ctime() as f64 + info.ctime_nsec() as f64 / 1e9 >= start { return Ok(Some(entry.file_name())) }
    }
    Ok(None)
}

fn ours(rustc: &Bytes, state: &Path, given: &[Bytes]) -> Result<i32> {
    let mut args = vec![];
    spread(given, &mut args)?;
    let marker = b"/__srcs/";
    let sources = args.iter().filter(|arg| arg.ends_with(b".rs")).find_map(|arg| arg.windows(marker.len()).rposition(|w| w == marker).map(|at| arg[..at + marker.len() - 1].to_vec()));
    let Some(sources) = sources else { return Err(Command::new(text(rustc)).args(args.iter().map(|arg| text(arg))).exec()) };
    let here = env::current_dir()?;
    let sources = relative(path(&sources), &here)?;
    let place = args.iter().find_map(|arg| arg.strip_prefix(b"-Cmetadata=")).ok_or_else(|| bad("no -Cmetadata"))?;
    let place: Bytes = place.iter().map(|b| match b { b'/' => b'_', b':' => b'-', b => *b }).collect();
    let folder = sources.parent().and_then(Path::parent).ok_or_else(|| bad("the sources have no folder"))?.join("0");
    let fixed = folder.join("__srcs");
    let start = began(state, &here)?;
    fs::create_dir_all(&folder)?;
    let fresh = folder.join(format!("__srcs.{}", std::process::id()));
    symlink(absolute(&sources)?, &fresh)?;
    fs::rename(&fresh, &fixed)?;
    let settle = |bytes: &[u8]| text(&swap(bytes, sources.as_os_str().as_bytes(), fixed.as_os_str().as_bytes()));
    let mut command = Command::new(text(rustc));
    command.args(args.iter().map(|arg| settle(arg))).envs(env::vars_os().map(|(name, value)| (name, settle(value.as_bytes()))));
    if !args.iter().any(|arg| arg == b"-Copt-level=3") { command.arg(text(&[b"-Cincremental=", state.join(path(&place)).as_os_str().as_bytes()].concat())); }
    let status = command.status()?;
    if let Some(name) = changed(&sources, &here.join("buck-out"), start)? {
        OpenOptions::new().append(true).create(true).open("buck-out/changed")?;
        eprintln!("{} changed during the build", name.to_string_lossy());
        return Ok(1);
    }
    Ok(ended(status))
}

fn wrapped(rustc: &Bytes, state: &Bytes, tool: &Bytes, args: &[Bytes]) -> i32 {
    let ours_too = env::var_os("DOME_DIR").is_some_and(|folder| !folder.is_empty()) && !state.is_empty();
    let why = if ours_too && cfg!(target_os = "macos") {
        match ours(rustc, path(state), args) { Ok(code) => return code, Err(why) => why }
    } else {
        let mut command = if ours_too { Command::new("python3") } else { Command::new(text(rustc)) };
        if ours_too { command.args([text(tool), text(rustc), text(state)]); }
        command.args(args.iter().map(|arg| text(arg))).exec()
    };
    eprintln!("rustc: {why}");
    1
}

fn main() {
    let args: Vec<Bytes> = env::args_os().skip(1).map(OsString::into_vec).collect();
    if let [mode, rustc, state, tool, rest @ ..] = args.as_slice() && mode == b"rustc" { exit(wrapped(rustc, state, tool, rest)) }
    let [python, shim, filter, tool, rest @ ..] = args.as_slice() else {
        eprintln!("usage: action PYTHON SHIM FILTER SCRIPT [ARGS]");
        exit(2);
    };
    let name = path(tool).file_name().map(OsStr::as_bytes).unwrap_or_default();
    let done = match name {
        b"rustc_action.py" => read(rest).ok().map(|c| compile(&c)),
        b"transitive_dependency_symlinks.py" => links(rest).map(|done| done.map(|()| 0)),
        b"buildscript_run.py" => script(rest).map(|s| build_script(&s)),
        _ => None,
    };
    if let Some(done) = done {
        exit(done.unwrap_or_else(|why| {
            eprintln!("{}: {why}", String::from_utf8_lossy(name));
            1
        }));
    }
    let mut original = Command::new(text(python));
    if name == b"rustc_action.py" { original.env("PYTHONPATH", path(shim).parent().unwrap_or(Path::new("."))); }
    let tool = if name == b"failure_filter_action.py" { filter } else { tool };
    let why = original.arg("-S").arg(text(tool)).args(rest.iter().map(|arg| text(arg))).exec();
    eprintln!("{}: {why}", String::from_utf8_lossy(python));
    exit(127);
}
