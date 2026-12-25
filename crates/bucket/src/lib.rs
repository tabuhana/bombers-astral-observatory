//! Where files are kept, spoken to the way S3 is.

use std::time::Duration;

use anyhow::{Context, Result};
use hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use reqwest::{Client, Method, Response, StatusCode};
use sha2::{Digest, Sha256};
use url::Url;

const REGION: &str = "auto";
const CONNECT: Duration = Duration::from_secs(10);
const SILENT: Duration = Duration::from_secs(30);
const HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";

pub struct Bucket {
    http: Client,
    /// With the bucket's name at the end.
    place: Url,
    key: Key,
}

struct Key {
    id: String,
    secret: String,
}

impl Bucket {
    pub fn new(place: Url, id: String, secret: String) -> Result<Self> {
        let http = Client::builder()
            .connect_timeout(CONNECT)
            .read_timeout(SILENT)
            .build()?;
        let key = Key { id, secret };
        Ok(Self { http, place, key })
    }

    pub async fn put(&self, file: &str, bytes: Vec<u8>) -> Result<()> {
        self.ask(Method::PUT, file, bytes)
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// None when there's no such file.
    pub async fn get(&self, file: &str) -> Result<Option<Response>> {
        let got = self.ask(Method::GET, file, Vec::new()).await?;
        if got.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(got.error_for_status()?))
    }

    /// A file that's already gone is fine.
    pub async fn delete(&self, file: &str) -> Result<()> {
        let gone = self.ask(Method::DELETE, file, Vec::new()).await?;
        if gone.status() != StatusCode::NOT_FOUND {
            gone.error_for_status()?;
        }
        Ok(())
    }

    /// An address anyone can get the file at, for this long.
    pub fn link(&self, file: &str, lasts: Duration) -> Result<Url> {
        let url = self.address(file)?;
        self.key.link(url, lasts, Timestamp::now(), REGION)
    }

    fn address(&self, file: &str) -> Result<Url> {
        let place = self.place.as_str().trim_end_matches('/');
        Ok(Url::parse(&format!("{place}/{file}"))?)
    }

    async fn ask(&self, method: Method, file: &str, bytes: Vec<u8>) -> Result<Response> {
        let url = self.address(file)?;
        let hash = hex(&Sha256::digest(&bytes));
        let now = Timestamp::now();
        let signed = self.key.sign(&method, &url, &hash, now, REGION)?;
        let asked = self
            .http
            .request(method, url)
            .header("x-amz-date", date(now))
            .header("x-amz-content-sha256", hash)
            .header("authorization", signed)
            .body(bytes);
        asked.send().await.context("the bucket can't be reached")
    }
}

impl Key {
    /// AWS Signature Version 4, which every bucket that speaks S3 wants.
    fn sign(
        &self,
        method: &Method,
        url: &Url,
        hash: &str,
        now: Timestamp,
        region: &str,
    ) -> Result<String> {
        let date = date(now);
        let host = host(url)?;
        let (path, query) = (url.path(), url.query().unwrap_or_default());
        let request = format!(
            "{method}\n{path}\n{query}\n\
             host:{host}\nx-amz-content-sha256:{hash}\nx-amz-date:{date}\n\n\
             {HEADERS}\n{hash}"
        );
        let (scope, signature) = self.seal(&request, &date, region)?;
        let id = &self.id;
        Ok(format!(
            "AWS4-HMAC-SHA256 Credential={id}/{scope}, \
             SignedHeaders={HEADERS}, Signature={signature}"
        ))
    }

    /// The same, with all of it in the address.
    fn link(&self, mut url: Url, lasts: Duration, now: Timestamp, region: &str) -> Result<Url> {
        let date = date(now);
        let (id, seconds) = (&self.id, lasts.as_secs());
        let scope = scope(&date, region).replace('/', "%2F");
        let query = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={id}%2F{scope}\
             &X-Amz-Date={date}&X-Amz-Expires={seconds}&X-Amz-SignedHeaders=host"
        );
        let (host, path) = (host(&url)?, url.path());
        let request = format!("GET\n{path}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
        let (_, signature) = self.seal(&request, &date, region)?;
        url.set_query(Some(&format!("{query}&X-Amz-Signature={signature}")));
        Ok(url)
    }

    fn seal(&self, request: &str, date: &str, region: &str) -> Result<(String, String)> {
        let scope = scope(date, region);
        let request = hex(&Sha256::digest(request));
        let words = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{request}");
        let mut key = format!("AWS4{}", self.secret).into_bytes();
        for part in [&date[..8], region, "s3", "aws4_request", &words] {
            key = mac(&key, part)?;
        }
        Ok((scope, hex(&key)))
    }
}

fn scope(date: &str, region: &str) -> String {
    format!("{}/{region}/s3/aws4_request", &date[..8])
}

fn host(url: &Url) -> Result<String> {
    let host = url.host_str().context("the bucket has no address")?;
    Ok(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

fn mac(key: &[u8], part: &str) -> Result<Vec<u8>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key)?;
    mac.update(part.as_bytes());
    Ok(mac.finalize().into_bytes().to_vec())
}

fn date(now: Timestamp) -> String {
    now.strftime("%Y%m%dT%H%M%SZ").to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Amazon's own examples, and its own made-up key.
    fn example() -> (Key, Timestamp) {
        let key = Key {
            id: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
        };
        (key, "2013-05-24T00:00:00Z".parse().unwrap())
    }

    #[test]
    fn links_the_way_amazon_shows_it() {
        let (key, now) = example();
        let url = Url::parse("https://examplebucket.s3.amazonaws.com/test.txt").unwrap();
        let link = key.link(url, Duration::from_secs(86400), now, "us-east-1");
        let signature = "aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404";
        assert!(link.unwrap().as_str().ends_with(signature));
    }

    // The two examples that sign only these headers.
    #[test]
    fn signs_the_way_amazon_shows_it() {
        let (key, now) = example();
        let nothing = hex(&Sha256::digest(""));
        for (query, signature) in [
            (
                "lifecycle=",
                "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543",
            ),
            (
                "max-keys=2&prefix=J",
                "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7",
            ),
        ] {
            let url = format!("https://examplebucket.s3.amazonaws.com/?{query}");
            let url = Url::parse(&url).unwrap();
            let signed = key.sign(&Method::GET, &url, &nothing, now, "us-east-1");
            assert!(signed.unwrap().ends_with(signature), "{query}");
        }
    }
}
