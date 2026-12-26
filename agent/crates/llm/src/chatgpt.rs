use aws_lc_rs::{digest, rand, signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents}};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use dome_core::{Fault, Kind, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::Write, os::unix::fs::{DirBuilderExt, OpenOptionsExt}, path::{Path, PathBuf}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const OAUTH: &str = "https://auth.openai.com/api/accounts/oauth";
const KEYS: &str = "https://auth.openai.com/.well-known/jwks.json";
const API: &str = "https://api.openai.com/v1";
const SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const PLAN: &str = "chatgpt.tokens.use.direct";
pub const MODEL: &str = "gpt-6-luna";
const PORT: u16 = 1455;
const EARLY: u64 = 300;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Login { host: String, client: String, sub: String, id_token: String, access: String, refresh: String, until: u64, scopes: String }

fn path() -> PathBuf { dome_core::data_dir().join("credentials/chatgpt.json") }
fn now() -> u64 { std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() }
fn unsigned(why: &str) -> anyhow::Error { Fault::new(Kind::Key, format!("{why}: run `agentd login`")).into() }

fn random() -> Result<String> {
    let mut b = [0u8; 32];
    rand::fill(&mut b).map_err(|_| anyhow::anyhow!("no random numbers"))?;
    Ok(B64.encode(b))
}

fn host_id() -> Result<String> {
    let mut b = [0u8; 16];
    rand::fill(&mut b).map_err(|_| anyhow::anyhow!("no random numbers"))?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("urn:uuid:{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

fn read(p: &Path) -> Login { std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

fn save(p: &Path, l: &Login) -> Result<()> {
    let p = p.canonicalize().unwrap_or_else(|_| p.into());
    let new = p.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
    f.write_all(&serde_json::to_vec(l)?)?;
    f.sync_all()?;
    Ok(std::fs::rename(new, p)?)
}

async fn lock(p: &Path) -> Result<std::fs::File> {
    let p = p.canonicalize().unwrap_or_else(|_| p.into());
    if let Some(d) = p.parent() { std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d)? }
    let f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(p.with_extension("lock"))?;
    tokio::task::spawn_blocking(move || f.lock().map(|_| f)).await?.map_err(Into::into)
}

fn encoded(pairs: &[(&str, &str)]) -> Result<String> { Ok(reqwest::Url::parse_with_params("http://x/", pairs)?.query().unwrap_or("").into()) }

async fn post(web: &reqwest::Client, to: &str, pairs: &[(&str, &str)]) -> Result<Value> {
    let r = web.post(format!("{OAUTH}/{to}")).header("content-type", "application/x-www-form-urlencoded").body(encoded(pairs)?)
        .timeout(Duration::from_secs(30)).send().await.map_err(|_| Fault::new(Kind::Offline, "ChatGPT sign-in cannot be reached"))?;
    let status = r.status();
    let v: Value = serde_json::from_str(&r.text().await.unwrap_or_default()).unwrap_or(Value::Null);
    if status.is_success() { return Ok(v) }
    let code = v["error"].as_str().or_else(|| v["error"]["code"].as_str()).unwrap_or("").to_string();
    if status.is_client_error() && status.as_u16() != 429 { return Err(unsigned(&format!("ChatGPT refused the sign-in ({} {code})", status.as_u16()))) }
    Err(Fault::new(Kind::Outage, format!("ChatGPT sign-in: HTTP {}", status.as_u16())).into())
}

fn take(l: &mut Login, v: &Value) -> Result<()> {
    let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    l.access = get("access_token").ok_or_else(|| unsigned("ChatGPT gave no access"))?;
    if let Some(r) = get("refresh_token") { l.refresh = r }
    if let Some(s) = get("scope") { l.scopes = s }
    l.until = now() + v["expires_in"].as_u64().unwrap_or(3600);
    Ok(())
}

fn claims(token: &str, keys: &Value, client: &str, nonce: &str, now: u64) -> Result<Value> {
    let bad = |why: &str| anyhow::anyhow!("the ChatGPT identity could not be checked: {why}");
    let (signed, sig) = token.rsplit_once('.').ok_or_else(|| bad("format"))?;
    let (head, body) = signed.split_once('.').ok_or_else(|| bad("format"))?;
    let json = |s: &str| -> Result<Value> { Ok(serde_json::from_slice(&B64.decode(s)?)?) };
    let head = json(head)?;
    anyhow::ensure!(head["alg"] == "RS256", bad("algorithm"));
    let key = keys["keys"].as_array().into_iter().flatten().find(|k| k["kid"] == head["kid"] && k["kty"] == "RSA").ok_or_else(|| bad("unknown key"))?;
    let part = |k: &str| B64.decode(key[k].as_str().unwrap_or("")).map_err(|_| bad("key"));
    RsaPublicKeyComponents { n: part("n")?, e: part("e")? }.verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &B64.decode(sig)?).map_err(|_| bad("signature"))?;
    let c = json(body)?;
    anyhow::ensure!(c["iss"] == ISSUER, bad("issuer"));
    anyhow::ensure!(c["aud"] == client || c["aud"].as_array().is_some_and(|a| a.iter().any(|x| x == client)), bad("audience"));
    anyhow::ensure!(c["exp"].as_u64().is_some_and(|e| e + 60 > now), bad("expired"));
    anyhow::ensure!(c["nonce"] == nonce, bad("nonce"));
    anyhow::ensure!(c["sub"].as_str().is_some_and(|s| !s.is_empty()), bad("subject"));
    Ok(c)
}

fn answer(target: &str, state: &str) -> Option<std::result::Result<(String, Option<String>), String>> {
    let u = reqwest::Url::parse("http://127.0.0.1").ok()?.join(target).ok()?;
    if u.path() != "/auth/callback" { return None }
    let get = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if get("state").as_deref() != Some(state) || get("iss").is_some_and(|i| i != ISSUER) { return None }
    if let Some(e) = get("error") { return Some(Err(e)) }
    Some(Ok((get("code")?, get("client_id"))))
}

async fn callback(l: TcpListener, state: &str) -> Result<(String, Option<String>)> {
    loop {
        let (mut c, _) = l.accept().await?;
        let mut buf = vec![0u8; 16384];
        let mut n = 0;
        let read = async { while n < buf.len() && !buf[..n].windows(2).any(|w| w == b"\r\n") { match c.read(&mut buf[n..]).await { Ok(k) if k > 0 => n += k, _ => break } } };
        let _ = tokio::time::timeout(Duration::from_secs(5), read).await;
        let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
        let got = line.strip_prefix("GET ").and_then(|l| l.split(' ').next()).and_then(|t| answer(t, state));
        let (code, page) = if got.is_some() { ("200 OK", "Lupa has the answer. You can close this tab.") } else { ("404 Not Found", "Nothing here.") };
        let _ = c.write_all(format!("HTTP/1.1 {code}\r\ncontent-type: text/plain\r\nreferrer-policy: no-referrer\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len()).as_bytes()).await;
        match got { Some(Ok(x)) => return Ok(x), Some(Err(e)) => anyhow::bail!("ChatGPT said no: {e}"), None => {} }
    }
}

pub fn signed() -> bool { !read(&path()).refresh.is_empty() }

pub async fn login(show: impl Fn(&str)) -> Result<()> {
    let (web, file) = (reqwest::Client::builder().timeout(Duration::from_secs(30)).build()?, path());
    let mut l = read(&file);
    if l.host.is_empty() { l.host = host_id()?; let _held = lock(&file).await?; save(&file, &l)? }
    let listener = match TcpListener::bind(("127.0.0.1", PORT)).await { Ok(x) => x, Err(_) => TcpListener::bind("127.0.0.1:0").await? };
    let back = format!("http://127.0.0.1:{}/auth/callback", listener.local_addr()?.port());
    let (state, nonce, verifier) = (random()?, random()?, random()?);
    let proof = B64.encode(digest::digest(&digest::SHA256, verifier.as_bytes()));
    let mut ask = vec![("client_id", if l.client.is_empty() { "dynamic_agent_client" } else { &l.client }), ("ext_agent_host_id", &l.host), ("response_type", "code"), ("redirect_uri", &back),
        ("scope", SCOPES), ("resource", API), ("state", &state), ("nonce", &nonce), ("code_challenge_method", "S256"), ("code_challenge", &proof)];
    if l.client.is_empty() { ask.push(("agent_name_hint", "Lupa")) }
    show(reqwest::Url::parse_with_params(AUTHORIZE, &ask)?.as_str());
    let (code, issued) = tokio::time::timeout(Duration::from_secs(3 * 3600), callback(listener, &state)).await.map_err(|_| anyhow::anyhow!("nobody signed in within three hours"))??;
    match issued {
        Some(c) if l.client.is_empty() && c != "dynamic_agent_client" => l.client = c,
        Some(c) => anyhow::ensure!(c == l.client, "ChatGPT answered for another registration"),
        None => anyhow::ensure!(!l.client.is_empty(), "ChatGPT did not finish the registration"),
    }
    let _held = lock(&file).await?;
    save(&file, &l)?;
    let v = post(&web, "token", &[("grant_type", "authorization_code"), ("client_id", &l.client), ("code", &code), ("code_verifier", &verifier), ("redirect_uri", &back), ("resource", API)]).await?;
    let keys: Value = serde_json::from_str(&web.get(KEYS).send().await?.error_for_status()?.text().await?)?;
    let id = v["id_token"].as_str().unwrap_or("").to_string();
    let c = claims(&id, &keys, &l.client, &nonce, now())?;
    let sub = c["sub"].as_str().unwrap_or("");
    anyhow::ensure!(l.sub.is_empty() || l.sub == sub, "that is another ChatGPT account: run `agentd logout` first");
    (l.sub, l.id_token) = (sub.into(), id);
    take(&mut l, &v)?;
    anyhow::ensure!(l.scopes.split_whitespace().any(|s| s == PLAN), "signed in, but the use of the ChatGPT plan was not allowed");
    save(&file, &l)
}

pub async fn logout() -> Result<()> {
    let file = path();
    let _held = lock(&file).await?;
    let l = read(&file);
    save(&file, &Login { host: l.host, ..Default::default() })?;
    if l.refresh.is_empty() { return Ok(()) }
    post(&reqwest::Client::new(), "revoke", &[("token", &l.refresh), ("token_type_hint", "refresh_token"), ("client_id", &l.client)]).await
        .map_err(|_| anyhow::anyhow!("signed out here, but ChatGPT did not confirm it: disconnect Lupa in the ChatGPT settings"))?;
    Ok(())
}

pub async fn token(web: &reqwest::Client) -> Result<String> {
    let file = path();
    let fresh = |l: &Login| !l.access.is_empty() && l.until > now() + EARLY;
    let l = read(&file);
    if fresh(&l) { return Ok(l.access) }
    if l.refresh.is_empty() { return Err(unsigned("nobody is signed in to ChatGPT")) }
    let _held = lock(&file).await?;
    let mut l = read(&file);
    if fresh(&l) { return Ok(l.access) }
    match post(web, "token", &[("grant_type", "refresh_token"), ("client_id", &l.client), ("refresh_token", &l.refresh), ("resource", API)]).await {
        Ok(v) => { take(&mut l, &v)?; save(&file, &l)?; Ok(l.access) }
        Err(e) if Fault::of(&e).is_some_and(|f| f.kind != Kind::Key) && l.until > now() + 30 => { eprintln!("chatgpt: {e:#}"); Ok(l.access) }
        Err(e) => Err(e),
    }
}

pub async fn models(web: &reqwest::Client) -> Result<Vec<String>> {
    let v: Value = serde_json::from_str(&web.get(format!("{API}/models")).bearer_auth(token(web).await?).send().await?.error_for_status()?.text().await?)?;
    Ok(v["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list").filter_map(|m| m["slug"].as_str().map(String::from)).collect())
}

pub fn body(tools: Vec<Value>, reasoning: Option<&str>) -> Value {
    let mut b = json!({"store": false, "reasoning": reasoning.map_or(json!({}), |r| json!({"effort": if r == "zero" { "none" } else { r }}))});
    if !tools.is_empty() { b["tools"] = json!([{"type": "namespace", "name": "desktop", "description": "Everything that can be done on this computer.", "tools": tools}]) }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::{rsa::{KeyPair, KeySize}, signature::{KeyPair as _, RSA_PKCS1_SHA256}};

    #[test]
    fn only_a_signed_identity_for_this_sign_in_is_taken() {
        let pair = KeyPair::generate(KeySize::Rsa2048).unwrap();
        let der = pair.public_key().as_ref();
        let (n, e) = (&der[der.len() - 261..der.len() - 5], &der[der.len() - 3..]);
        let keys = json!({"keys": [{"kid": "k", "kty": "RSA", "n": B64.encode(n), "e": B64.encode(e)}]});
        let make = |c: Value| {
            let signed = format!("{}.{}", B64.encode(json!({"alg": "RS256", "kid": "k"}).to_string()), B64.encode(c.to_string()));
            let mut sig = vec![0; pair.public_modulus_len()];
            pair.sign(&RSA_PKCS1_SHA256, &aws_lc_rs::rand::SystemRandom::new(), signed.as_bytes(), &mut sig).unwrap();
            format!("{signed}.{}", B64.encode(sig))
        };
        let good = json!({"iss": ISSUER, "aud": "app", "exp": 1000, "nonce": "n", "sub": "me"});
        let with = |k: &str, v: Value| { let mut c = good.clone(); c[k] = v; make(c) };
        assert_eq!(claims(&make(good.clone()), &keys, "app", "n", 900).unwrap()["sub"], "me");
        for t in [with("iss", json!("https://other")), with("aud", json!("else")), with("exp", json!(10)), with("nonce", json!("old")), with("sub", json!(""))] {
            assert!(claims(&t, &keys, "app", "n", 900).is_err());
        }
        let real = make(good);
        let (head, sig) = (real.split('.').next().unwrap(), real.rsplit('.').next().unwrap());
        let forged = format!("{head}.{}.{sig}", B64.encode(json!({"iss": ISSUER, "aud": "app", "exp": 1000, "nonce": "n", "sub": "you"}).to_string()));
        assert!(claims(&forged, &keys, "app", "n", 900).is_err());
    }

    #[test]
    fn a_callback_for_another_sign_in_is_ignored() {
        assert_eq!(answer("/auth/callback?code=c&state=s&client_id=oaiapp_1", "s"), Some(Ok(("c".into(), Some("oaiapp_1".into())))));
        assert_eq!(answer("/auth/callback?error=access_denied&state=s", "s"), Some(Err("access_denied".into())));
        for t in ["/auth/callback?code=c&state=x", "/auth/callback?code=c", "/favicon.ico", "/auth/callback?state=s", "/auth/callback?code=c&state=s&iss=https://other"] { assert_eq!(answer(t, "s"), None, "{t}") }
    }

    #[test]
    fn the_sign_in_is_kept_private_and_a_new_token_replaces_the_old() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("chatgpt.json");
        let mut l = Login { host: host_id().unwrap(), refresh: "r1".into(), scopes: PLAN.into(), ..Default::default() };
        assert!(l.host.starts_with("urn:uuid:") && l.host.len() == 45 && &l.host[23..24] == "4", "{}", l.host);
        take(&mut l, &json!({"access_token": "a2", "refresh_token": "r2", "expires_in": 3600})).unwrap();
        save(&p, &l).unwrap();
        save(&p, &l).unwrap();
        let k = read(&p);
        assert_eq!((k.access.as_str(), k.refresh.as_str(), k.scopes.as_str()), ("a2", "r2", PLAN));
        assert!(k.until > now() + 3500);
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(take(&mut l, &json!({})).is_err());
    }
}
