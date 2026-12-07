//! gzip for text responses (JSON, HTML, JS, CSS) when the browser accepts it.
//! The address and customer layers are mostly repeated keys and digits: a
//! zoomed-out town view is 1.2 MB of JSON and 151 KB gzipped, which is the
//! difference that matters over Tailscale. PNG tiles are already compressed
//! and pass through untouched, as does anything under 1 KB.
use flate2::{write::GzEncoder, Compression};
use rocket::fairing::{Fairing, Info, Kind};
use rocket::http::Header;
use rocket::{Request, Response};
use std::io::{Cursor, Write};

const MIN_BYTES: usize = 1024;

pub struct Gzip;

fn accepts_gzip(req: &Request<'_>) -> bool {
    req.headers().get("Accept-Encoding")
        .any(|v| v.split(',').any(|e| e.split(';').next().map(str::trim) == Some("gzip")))
}

fn gzip(body: &[u8]) -> Option<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::with_capacity(body.len() / 4), Compression::default());
    enc.write_all(body).ok()?;
    enc.finish().ok()
}

#[rocket::async_trait]
impl Fairing for Gzip {
    fn info(&self) -> Info { Info { name: "gzip", kind: Kind::Response } }

    async fn on_response<'r>(&self, req: &'r Request<'_>, res: &mut Response<'r>) {
        if !accepts_gzip(req) || res.headers().contains("Content-Encoding") { return; }
        let text = res.content_type().map_or(false, |ct| ct.is_json() || ct.is_html() || ct.is_javascript() || ct.is_css() || ct.is_plain());
        if !text { return; }
        let Ok(body) = res.body_mut().to_bytes().await else { return };
        match (body.len() >= MIN_BYTES).then(|| gzip(&body)).flatten() {
            Some(gz) => {
                res.set_header(Header::new("Content-Encoding", "gzip"));
                res.set_header(Header::new("Vary", "Accept-Encoding"));
                res.set_sized_body(gz.len(), Cursor::new(gz));
            }
            None => res.set_sized_body(body.len(), Cursor::new(body)),   // to_bytes consumed it
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    #[test]
    fn round_trips() {
        let body = br#"{"rows":[[41.3,-105.6,"clear"],[41.3,-105.6,"clear"]]}"#.repeat(100);
        let gz = gzip(&body).unwrap();
        assert!(gz.len() < body.len() / 5);
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut out).unwrap();
        assert_eq!(out, body);
    }
}
