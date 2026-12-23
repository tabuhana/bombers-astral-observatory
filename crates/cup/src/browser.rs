use std::time::Duration;

use anyhow::Result;
use shared::Back;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;

const LONGEST: usize = 8 * 1024;
const WAIT: Duration = Duration::from_secs(10);

/// Waits for the browser to come back from signing in.
pub async fn comes_back(door: TcpListener) -> Result<Back> {
    // Browsers open spare connections they never use, so none may hold up the rest.
    let mut visits = JoinSet::new();
    loop {
        tokio::select! {
            visit = door.accept() => {
                visits.spawn(timeout(WAIT, answer(visit?.0)));
            }
            Some(visit) = visits.join_next() => {
                if let Ok(Ok(Ok(Some(back)))) = visit {
                    return Ok(back);
                }
            }
        }
    }
}

async fn answer(mut visit: TcpStream) -> std::io::Result<Option<Back>> {
    let back = asked(&mut visit).await?.and_then(|asked| back(&asked));
    let (status, words) = match back {
        Some(_) => (
            "200 OK",
            "You can close this tab and go back to where you typed cup on.",
        ),
        None => ("404 Not Found", "Nothing here."),
    };
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>Bombers</title>\
         <style>:root{{color-scheme:light dark}}body{{font:18px system-ui;display:grid;\
         place-items:center;min-height:90vh}}</style><p>{words}</p>"
    );
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        page.len()
    );
    visit.write_all((head + &page).as_bytes()).await?;
    visit.shutdown().await?;
    Ok(back)
}

/// The request, up to the blank line that ends it.
async fn asked(visit: &mut TcpStream) -> std::io::Result<Option<String>> {
    let mut asked = Vec::new();
    while !asked.ends_with(b"\r\n\r\n") {
        if asked.len() > LONGEST || visit.read_buf(&mut asked).await? == 0 {
            return Ok(None);
        }
    }
    Ok(String::from_utf8(asked).ok())
}

fn back(asked: &str) -> Option<Back> {
    let address = asked.strip_prefix("GET /?")?.split(' ').next()?;
    serde_urlencoded::from_str(address).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_astrals_answer_counts() {
        let said = |line: &str| back(&format!("{line} HTTP/1.1\r\nHost: x\r\n\r\n"));

        assert_eq!(said("GET /?code=abc").unwrap().code.unwrap(), "abc");
        assert_eq!(said("GET /?"), Some(Back { code: None }));
        for other in ["GET /favicon.ico", "GET /", "POST /?code=abc"] {
            assert_eq!(said(other), None, "{other}");
        }
    }

    #[tokio::test]
    async fn a_silent_connection_holds_nobody_up() {
        let door = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = door.local_addr().unwrap();
        let waiting = tokio::spawn(comes_back(door));
        let _silent = TcpStream::connect(address).await.unwrap();

        let page = reqwest::get(format!("http://{address}/?code=abc")).await;
        let page = page.unwrap().text().await.unwrap();
        assert!(page.contains("close this tab"));
        assert_eq!(waiting.await.unwrap().unwrap().code.unwrap(), "abc");
    }
}
