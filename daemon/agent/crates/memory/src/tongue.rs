pub const STOP: &[&str] = &["no", "not", "never", "nor", "except", "but", "without", "only", "unless", "don't", "don’t",
    "nunca", "ni", "excepto", "pero", "sin", "solo", "sólo", "salvo", "menos", "sino", "tampoco"];
const VERBS: &[(&str, &[&str])] = &[("move", &["mueve", "mover"]), ("copy", &["copia", "copiar"]), ("put", &["pon", "poner"]), ("open", &["abre", "abrir"]),
    ("close", &["cierra", "cerrar"]), ("show", &["muestra", "mostrar"]), ("organize", &["organiza", "organizar"])];
const PLACES: &[(&str, &str)] = &[("downloads", "descargas"), ("documents", "documentos"), ("pictures", "imagenes"), ("music", "musica"), ("videos", "videos"), ("desktop", "escritorio")];
const NOUNS: &[[&str; 4]] = &[["invoice", "invoices", "factura", "facturas"], ["receipt", "receipts", "recibo", "recibos"], ["photo", "photos", "foto", "fotos"],
    ["image", "images", "imagen", "imagenes"], ["video", "videos", "video", "videos"], ["song", "songs", "cancion", "canciones"], ["document", "documents", "documento", "documentos"],
    ["file", "files", "archivo", "archivos"], ["folder", "folders", "carpeta", "carpetas"], ["music", "music", "musica", "musica"], ["pdf", "pdfs", "pdf", "pdfs"],
    ["png", "pngs", "png", "pngs"], ["jpg", "jpgs", "jpg", "jpgs"], ["zip", "zips", "zip", "zips"], ["iso", "isos", "iso", "isos"], ["mp3", "mp3s", "mp3", "mp3s"]];

#[derive(PartialEq)]
struct Gist { verb: &'static str, many: bool, parts: [Vec<String>; 4] }

fn plain(w: &str) -> String { w.chars().map(|c| match c { 'á' => 'a', 'é' => 'e', 'í' => 'i', 'ó' => 'o', 'ú' => 'u', c => c }).collect() }

fn place(w: &str) -> Option<&'static str> { PLACES.iter().find(|p| p.0 == w || p.1 == w).map(|p| p.0) }

fn leaves(rest: &[String]) -> bool {
    rest.iter().map(|w| plain(w)).find(|w| !["el", "la", "los", "las", "mi", "mis"].contains(&w.as_str())).is_some_and(|w| w == "carpeta" || place(&w).is_some())
}

fn gist(ws: &[String]) -> Option<(bool, Gist)> {
    if ws.iter().any(|w| STOP.contains(&w.as_str()) || w.contains(['{', '}'])) { return None }
    let first = plain(ws.first()?);
    let (verb, es) = VERBS.iter().find_map(|(en, es)| if first == *en { Some((*en, false)) } else { es.contains(&first.as_str()).then_some((*en, true)) })?;
    let (mut parts, mut dets, mut at): ([Vec<String>; 4], Vec<String>, usize) = Default::default();
    let (mut one, mut many, mut plural, mut last) = (false, false, false, String::new());
    for (i, said) in ws.iter().enumerate().skip(1) {
        let w = plain(said);
        let before = std::mem::replace(&mut last, w.clone());
        let to = match (es, w.as_str()) {
            (false, "from") | (true, "desde") => 1,
            (true, "de" | "del") if at == 0 && leaves(&ws[i + 1..]) => 1,
            (false, "to" | "into") | (true, "a" | "al") => 2,
            (false, "in" | "on") | (true, "en") => 3,
            _ => 0,
        };
        if to > 0 {
            if parts[0].is_empty() || parts[at].is_empty() || !parts[to].is_empty() { return None }
            at = to;
            continue;
        }
        if es && w == "de" && i + 1 < ws.len() && if at == 0 { !parts[0].is_empty() } else { before == "carpeta" } { continue }
        let det = match (es, w.as_str()) {
            (_, "de" | "del") if es => return None,
            (false, "the") => Some(("", false, false)),
            (true, "el" | "la") => Some(("", true, false)),
            (true, "los" | "las") => Some(("", false, true)),
            (false, "my") => Some(("my", false, false)),
            (true, "mi") => Some(("my", true, false)),
            (true, "mis") => Some(("my", false, true)),
            (false, "all" | "every") | (true, "todo" | "toda" | "todos" | "todas") => Some(("all", false, true)),
            (false, "a" | "an") | (true, "un" | "una") => Some(("a", true, false)),
            _ => None,
        };
        match det {
            Some((name, single, several)) if at == 0 => {
                if !parts[0].is_empty() { if name.is_empty() && several { continue } return None }
                (one, many) = (one || single, many || several);
                if !name.is_empty() { dets.push(name.into()) }
            }
            Some(("", ..)) => {}
            Some(("my", ..)) => parts[at].push("my".into()),
            Some(_) => return None,
            None if at == 0 => {
                let known = NOUNS.iter().find(|n| n.contains(&w.as_str()));
                if !es || parts[0].is_empty() { plural = known.map_or(w.ends_with('s'), |n| w != n[0] && w != n[2]) }
                parts[0].push(known.map_or(said.clone(), |n| n[0].into()));
            }
            None if ["folder", "carpeta"].contains(&w.as_str()) => {}
            None => parts[at].push(place(&w).map_or(said.clone(), String::from)),
        }
    }
    if parts[0].is_empty() || parts[at].is_empty() { return None }
    if es { parts[0].reverse() }
    parts[0].extend(dets);
    Some((es, Gist { verb, many: !one && (many || plural), parts }))
}

pub fn alike(a: &[String], b: &[String]) -> bool { gist(a).zip(gist(b)).is_some_and(|(a, b)| a.0 != b.0 && a.1 == b.1) }

pub fn known(ws: &[String]) -> bool { gist(ws).is_some() }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learn::words;
    fn meet(a: &str, b: &str) -> bool { alike(&words(a), &words(b)) }

    #[test]
    fn the_same_request_is_known_in_both_languages() {
        for (en, es) in [
            ("move the invoice pdfs from downloads to bills", "mueve los pdf de facturas de descargas a bills"),
            ("Move the invoice PDFs from my downloads folder to the bills folder, please", "Por favor, mueve los pdf de facturas de mi carpeta de descargas a la carpeta bills"),
            ("move the invoice pdfs from the downloads folder to bills", "¿Puedes mover los pdf de las facturas desde la carpeta de descargas a la carpeta de bills?"),
            ("copy all the photos from the desktop to pictures", "copia todas las fotos del escritorio a imágenes"),
            ("copy every pdf to documents", "copia todos los pdf a la carpeta de documentos"),
            ("move my songs to music", "mueve mis canciones a música"),
            ("move the pdf files from inbox to bills", "mueve los archivos pdf de la carpeta inbox a bills"),
            ("put the receipts in taxes", "pon los recibos en taxes"),
            ("move the invoice pdf to bills", "mueve el pdf de facturas a bills"),
            ("move the reports to archive", "mueve los reports a archive"),
        ] { assert!(meet(en, es) && meet(es, en), "{en} / {es}") }
    }

    #[test]
    fn anything_not_accounted_for_is_no_match() {
        let en = "move the invoice pdfs from downloads to bills";
        for es in [
            "no muevas los pdf de facturas de descargas a bills", "no mueve los pdf de facturas de descargas a bills", "mueve los pdf de facturas de descargas a bills no",
            "mueve los pdf de facturas excepto enero de descargas a bills", "mueve los pdf de facturas de descargas a bills excepto enero", "mueve los pdf de facturas de descargas a bills except enero",
            "mueve los pdf de facturas de descargas a bills pero no enero", "mueve los pdf de facturas de descargas a bills menos enero", "mueve los pdf sin facturas de descargas a bills",
            "mueve solo los pdf de facturas de descargas a bills", "mueve los pdf de facturas viejos de descargas a bills", "mueve los pdf de facturas de enero de descargas a bills",
            "mueve los pdf de facturas de descargas a bills mañana", "mueve los pdf de facturas de descargas a bills y abre bills", "mueve los pdf y facturas de descargas a bills",
            "mueve los pdf de recibos de descargas a bills", "mueve los pdf de informes de descargas a bills", "mueve los pdf de descargas a bills", "mueve las facturas de descargas a bills",
            "mueve los pdf de facturas a bills", "mueve los pdf de facturas de descargas", "mueve los pdf de facturas de descargas a taxes", "mueve los pdf de facturas de descargas a facturas",
            "mueve los pdf de facturas de documentos a bills", "mueve los pdf de facturas de bills a descargas", "mueve los pdf de facturas de descargas en bills",
            "mueve el pdf de facturas de descargas a bills", "mueve los pdf de la factura de descargas a bills", "mueve mis pdf de facturas de descargas a bills", "mueve todos los pdf de facturas de descargas a bills",
            "mueve las facturas de pdf de descargas a bills", "mueve los pdf de facturas a la carpeta bills de descargas", "mueve los pdf de facturas de descargas a bills a",
            "copia los pdf de facturas de descargas a bills", "borra los pdf de facturas de descargas a bills", "los pdf de facturas de descargas a bills", "mueve", "",
        ] { assert!(!meet(en, es) && !meet(es, en), "{es}") }
        for (en, es) in [
            ("move the invoice pdfs except january to bills", "mueve los pdf de facturas a bills"),
            ("move the invoice pdfs but not january to bills", "mueve los pdf de facturas a bills"),
            ("don't move the invoice pdfs to bills", "mueve los pdf de facturas a bills"),
            ("move no pdfs to bills", "mueve no pdfs a bills"),
            ("move the pdfs to bills except january", "mueve los pdf a bills except january"),
            ("move the pdfs to bills from documents", "mueve los pdf a la carpeta bills de documentos"),
            ("move the pdfs to {0}", "mueve los pdf a {0}"),
            ("delete the pdfs from downloads", "elimina los pdf de descargas"),
            ("move the pdfs to bills", "move the pdfs to bills"),
            ("move the pdfs from downloads to bills", "move the pdfs to bills from downloads"),
        ] { assert!(!meet(en, es) && !meet(es, en), "{en} / {es}") }
    }
}
