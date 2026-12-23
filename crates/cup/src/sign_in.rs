use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::Client;
use shared::{CLAIM, Claim, Claimed, SIGN_IN, Start, fingerprint, new_secret};
use tokio::net::TcpListener;
use tokio::time::timeout;

use crate::browser::comes_back;
use crate::{Cup, device};

const PATIENCE: Duration = Duration::from_secs(10 * 60);
const WAIT: Duration = Duration::from_secs(30);

impl Cup {
    /// Through Discord, in the browser. The first time also makes the account. Gives the key, and
    /// whether they are new here.
    pub(crate) async fn sign_in(&self) -> Result<(String, bool)> {
        let door = TcpListener::bind("127.0.0.1:0").await?;
        let secret = new_secret()?;
        let start = Start {
            port: door.local_addr()?.port(),
            proof: fingerprint(&secret),
        };
        let mut page = self.home.astral.join(SIGN_IN)?;
        page.set_query(Some(&serde_urlencoded::to_string(start)?));
        println!("Sign in with Discord in your browser. If it didn't open, go to:\n{page}");
        (self.show)(page.as_str());

        let back = timeout(PATIENCE, comes_back(door))
            .await
            .context("Nobody signed in. Type cup on to try again.")??;
        let code = back
            .code
            .context("Signing in didn't work. Type cup on to try again.")?;
        let mut claim = Claim {
            code,
            secret,
            device: device::this_one(),
            name: None,
        };
        let mut new = false;
        loop {
            match self.claim(&claim).await? {
                Claimed::SignedIn { key } => return Ok((key, new)),
                Claimed::New { code, suggested } => {
                    claim.name = Some(self.pick_name(suggested).await?);
                    claim.code = code;
                    new = true;
                }
            }
        }
    }

    async fn claim(&self, claim: &Claim) -> Result<Claimed> {
        let http = Client::builder().timeout(WAIT).build()?;
        let asked = http.post(self.home.astral.join(CLAIM)?).json(claim);
        let answer = asked.send().await.context("Astral can't be reached")?;
        let answer = answer
            .error_for_status()
            .context("Signing in didn't work")?;
        Ok(answer.json().await?)
    }
}
