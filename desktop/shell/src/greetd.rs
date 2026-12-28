use source::{Value, json};
use std::{io::{Read, Write}, os::unix::net::UnixStream, time::Duration};
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(8);
const LONGEST: usize = 1 << 20;
const LOOK: Duration = Duration::from_millis(500);
const SIGN: &str = "/run/dome/sign";
const OUT: &str = "/run/dome/greet.sock";

pub fn watched(say: impl Fn(String) + Send + 'static) {
    std::thread::spawn(move || {
        let mut last = String::new();
        loop {
            let now = std::fs::read_to_string(SIGN).unwrap_or_default();
            if !now.is_empty() || now != last { say(now.clone()); last = now }
            std::thread::sleep(LOOK);
        }
    });
}

pub fn disconnect() { if let Err(why) = UnixStream::connect(OUT) { eprintln!("disconnect: {why}") } }

pub enum Said { Wrong, Trouble(String) }

pub struct Door(UnixStream);

fn trouble(e: impl ToString) -> Said { Said::Trouble(e.to_string()) }

impl Door {
    fn ask(&mut self, what: &Value) -> Result<Value, Said> {
        let text = Zeroizing::new(what.to_string());
        self.0.write_all(&(text.len() as u32).to_ne_bytes()).and_then(|()| self.0.write_all(text.as_bytes())).map_err(trouble)?;
        let mut long = [0; 4];
        self.0.read_exact(&mut long).map_err(trouble)?;
        let long = u32::from_ne_bytes(long) as usize;
        if long > LONGEST { return Err(trouble("greetd said too much")) }
        let mut said = vec![0; long];
        self.0.read_exact(&mut said).map_err(trouble)?;
        String::from_utf8_lossy(&said).parse().map_err(trouble)
    }

    fn talk(&mut self, user: &str, word: &str) -> Result<(), Said> {
        let mut now = self.ask(&json!({ "type": "create_session", "username": user }))?;
        let mut word = Some(word);
        loop {
            now = match now["type"].as_str() {
                Some("success") => return Ok(()),
                Some("auth_message") => {
                    let asks = matches!(now["auth_message_type"].as_str(), Some("secret" | "visible"));
                    let answer = if asks { word.take() } else { None };
                    self.ask(&json!({ "type": "post_auth_message_response", "response": answer }))?
                }
                Some("error") if now["error_type"] == "auth_error" => return Err(Said::Wrong),
                _ => return Err(trouble(now["description"].as_str().unwrap_or("greetd said something else"))),
            }
        }
    }

    pub fn knock(user: &str, word: &str) -> Result<Self, Said> {
        let to = std::env::var_os("GREETD_SOCK").ok_or_else(|| trouble("GREETD_SOCK is not set"))?;
        Self::over(UnixStream::connect(to).map_err(trouble)?, user, word)
    }

    fn over(socket: UnixStream, user: &str, word: &str) -> Result<Self, Said> {
        socket.set_read_timeout(Some(WAIT)).map_err(trouble)?;
        socket.set_write_timeout(Some(WAIT)).map_err(trouble)?;
        let mut door = Self(socket);
        match door.talk(user, word) {
            Ok(()) => Ok(door),
            Err(why) => { let _ = door.ask(&json!({ "type": "cancel_session" })); Err(why) }
        }
    }

    pub fn enter(mut self, command: &[String]) -> Result<(), String> {
        match self.ask(&json!({ "type": "start_session", "cmd": command, "env": ["XDG_SESSION_TYPE=wayland"] })) {
            Ok(v) if v["type"] == "success" => Ok(()),
            Ok(v) => Err(v["description"].as_str().unwrap_or("greetd did not start it").into()),
            Err(Said::Trouble(why)) => Err(why),
            Err(Said::Wrong) => Err("greetd refused it".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::{self, JoinHandle};

    fn greetd(mut at: UnixStream, says: Vec<Value>) -> JoinHandle<Vec<Value>> {
        thread::spawn(move || says.into_iter().map(|say| {
            let mut long = [0; 4];
            at.read_exact(&mut long).unwrap();
            let mut heard = vec![0; u32::from_ne_bytes(long) as usize];
            at.read_exact(&mut heard).unwrap();
            let say = say.to_string();
            at.write_all(&(say.len() as u32).to_ne_bytes()).unwrap();
            at.write_all(say.as_bytes()).unwrap();
            String::from_utf8(heard).unwrap().parse().unwrap()
        }).collect())
    }

    #[test]
    fn the_right_word_opens_a_session() {
        let (here, there) = UnixStream::pair().unwrap();
        let ok = || json!({ "type": "success" });
        let other = greetd(there, vec![json!({ "type": "auth_message", "auth_message_type": "info", "auth_message": "hello" }), json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:" }), ok(), ok()]);
        let door = Door::over(here, "user", "word").ok().unwrap();
        door.enter(&["start".into()]).unwrap();
        let heard = other.join().unwrap();
        assert_eq!((&heard[0]["username"], &heard[1]["response"], &heard[2]["response"], &heard[3]["cmd"][0]), (&json!("user"), &json!(null), &json!("word"), &json!("start")));
    }

    #[test]
    fn a_wrong_word_closes_the_session() {
        let (here, there) = UnixStream::pair().unwrap();
        let other = greetd(there, vec![json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:" }), json!({ "type": "error", "error_type": "auth_error", "description": "no" }), json!({ "type": "success" })]);
        assert!(matches!(Door::over(here, "user", "word"), Err(Said::Wrong)));
        assert_eq!(other.join().unwrap()[2]["type"], "cancel_session");
    }
}
