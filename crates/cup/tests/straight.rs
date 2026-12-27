//! Two `cup` that find each other and send a file, each behind a pretend router.

mod router;

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use astral::keep_finding;
use cup::Part;
use cup::straight::{Door, Ended, Offered, Way, send};
use router::{Lets, Router};
use shared::{Spot, Straight};
use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout};

const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const WITHIN: Duration = Duration::from_secs(20);

async fn finder() -> SocketAddr {
    let door = UdpSocket::bind((HERE, 0)).await.unwrap();
    let place = door.local_addr().unwrap();
    tokio::spawn(keep_finding(door));
    place
}

/// A door behind a router, and only what the router shows of it.
async fn behind(router: &Router, finder: SocketAddr) -> (Door, Spot) {
    let door = Door::open(router.inside_of(finder).await).await.unwrap();
    let mut spot = door.spot();
    let own = spot.places.remove(0);
    assert_eq!(spot.places.len(), 1, "it was seen where it is: {own}");
    (door, spot)
}

/// How the other one's spot is reached from behind this router.
async fn from(router: &Router, spot: &Spot) -> Spot {
    let mut places = Vec::new();
    for place in &spot.places {
        places.push(router.inside_of(*place).await);
    }
    Spot {
        key: spot.key.clone(),
        places,
    }
}

async fn meet(
    anju: Lets,
    kafei: Lets,
    picks: Option<bool>,
    within: Duration,
) -> Option<(Way, Way)> {
    let finder = finder().await;
    loop {
        let (anjus, kafeis) = (Router::new(anju), Router::new(kafei));
        let (anju, anju_at) = behind(&anjus, finder).await;
        let (kafei, kafei_at) = behind(&kafeis, finder).await;
        // Who picks is up to the keys.
        if picks.is_some_and(|picks| picks != (anju_at.key < kafei_at.key)) {
            continue;
        }
        let to_kafei = from(&anjus, &kafei_at).await;
        let to_anju = from(&kafeis, &anju_at).await;
        let (one, other) = tokio::join!(anju.meet(&to_kafei, within), kafei.meet(&to_anju, within));
        assert_eq!(one.is_ok(), other.is_ok(), "only one of them got through");
        return one.ok().zip(other.ok());
    }
}

fn file(folder: &Path, name: &str, size: usize) -> PathBuf {
    let file = folder.join(name);
    let bytes: Vec<u8> = (0..size).map(|at| (at / 7 % 251) as u8).collect();
    fs::write(&file, bytes).unwrap();
    file
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|one| one.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Takes the next one as `cup` does, without keeping anything for a break.
async fn take(way: &Way, folder: &Path) -> Result<PathBuf> {
    let mut offered = Offered::next(way).await?;
    let (part, to) = match Part::begin(folder, &offered.offer.name) {
        Ok(room) => room,
        Err(error) => {
            offered.cant_save().await;
            return Err(error);
        }
    };
    let file = offered.take(part, to, 0, &|_| {}, &|_| {}).await?;
    offered.is_heard().await;
    Ok(file)
}

#[tokio::test]
async fn a_file_goes_through_two_routers_whole() {
    let (anju, kafei) = meet(Lets::WhoWasKnockedAt, Lets::WhoWasKnockedAt, None, WITHIN)
        .await
        .expect("they didn't find each other");
    let (hers, his) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mask = file(hers.path(), "mask.bin", 3_000_001);
    let empty = file(hers.path(), "empty.txt", 0);

    let sent = Mutex::new(Vec::new());
    let told = |gone| sent.lock().unwrap().push(gone);
    let (went, came) = tokio::join!(send(&anju, &mask, "1", &told), take(&kafei, his.path()));
    went.unwrap();
    assert_eq!(came.unwrap(), his.path().join("mask.bin"));
    assert!(fs::read(&mask).unwrap() == fs::read(his.path().join("mask.bin")).unwrap());
    let sent = sent.into_inner().unwrap();
    assert!(sent.is_sorted());
    assert_eq!(sent.last(), Some(&3_000_001));

    // Either side sends, and a second one of that name doesn't cover the first.
    let back = tempfile::tempdir().unwrap();
    for name in ["mask.bin", "mask (2).bin"] {
        let (went, came) =
            tokio::join!(send(&kafei, &mask, "2", &|_| {}), take(&anju, back.path()));
        went.unwrap();
        assert_eq!(came.unwrap(), back.path().join(name));
    }
    let (went, came) = tokio::join!(send(&anju, &empty, "3", &|_| {}), take(&kafei, his.path()));
    went.unwrap();
    came.unwrap();
    assert_eq!(names(his.path()), ["empty.txt", "mask.bin"]);

    let start = Instant::now();
    let ((), ended) = tokio::join!(anju.close(Ended::Left), kafei.gone());
    assert_eq!(ended, Ended::Left);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn after_a_break_it_goes_on_where_it_was() {
    const SIZE: usize = 50_000_000;
    let finder = finder().await;
    let (anju, kafei) = tokio::join!(Door::open(finder), Door::open(finder));
    let (anju, kafei) = (anju.unwrap(), kafei.unwrap());
    let (anju_at, kafei_at) = (anju.spot(), kafei.spot());
    let again = async || {
        let met = tokio::join!(anju.meet(&kafei_at, WITHIN), kafei.meet(&anju_at, WITHIN));
        (met.0.unwrap(), met.1.unwrap())
    };
    let (hers, his) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mask = file(hers.path(), "mask.bin", SIZE);

    for changed in [false, true] {
        let (one, other) = again().await;
        let good = Mutex::new(0);
        let kept = |here| *good.lock().unwrap() = here;
        let mut offered = None;
        let takes = async {
            let offered = offered.insert(Offered::next(&other).await.unwrap());
            let (mut part, to) = Part::begin(his.path(), "mask.bin").unwrap();
            let half = part.stays().to_path_buf();
            let took = offered.take(part, to, 0, &|_| {}, &kept).await;
            assert!(took.is_err());
            half
        };
        let breaks = |gone| {
            if gone > 40_000_000 {
                // As when the cable is pulled: nobody closes anything in order.
                kafei_leaves(&one);
            }
        };
        let (went, half) = tokio::join!(send(&one, &mask, "1", &breaks), takes);
        assert!(went.is_err() && one.is_gone());
        let good = good.into_inner().unwrap();
        assert!(good >= 16 * 1024 * 1024 && good < SIZE as u64, "{good}");

        if changed {
            let mut other = fs::read(&mask).unwrap();
            other[1000] ^= 1;
            fs::write(&mask, other).unwrap();
        }
        let (one, other) = again().await;
        let first = Mutex::new(None);
        let tell = |here| {
            first.lock().unwrap().get_or_insert(here);
        };
        let takes = async {
            let mut offered = Offered::next(&other).await.unwrap();
            assert_eq!(offered.offer.mark, "1");
            let (part, to) = Part::again(his.path(), "mask.bin", &half).unwrap();
            let file = offered.take(part, to, good, &|_| {}, &|_| {}).await;
            offered.is_heard().await;
            file.unwrap()
        };
        let (went, whole) = tokio::join!(send(&one, &mask, "1", &tell), takes);
        went.unwrap();
        let expected = if changed { 0 } else { good };
        assert_eq!(first.into_inner().unwrap(), Some(expected));
        assert!(fs::read(&mask).unwrap() == fs::read(whole).unwrap());
    }
    assert_eq!(names(his.path()), ["mask (2).bin", "mask.bin"]);
}

fn kafei_leaves(way: &Way) {
    // Closing says so at once, and only waiting for the other side takes a while.
    let _ = futures_util::FutureExt::now_or_never(way.close(Ended::Lost));
}

#[tokio::test]
async fn a_strict_router_meets_an_open_one_whoever_picks() {
    for picks in [true, false] {
        let met = meet(Lets::OnlyThatOne, Lets::Everybody, Some(picks), WITHIN);
        assert!(met.await.is_some(), "the strict one picks: {picks}");
    }
}

#[tokio::test]
async fn two_strict_routers_say_so_in_time() {
    let start = Instant::now();
    let within = Duration::from_secs(3);
    let met = meet(Lets::OnlyThatOne, Lets::OnlyThatOne, None, within);
    assert!(met.await.is_none());
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn two_in_one_house_need_no_astral() {
    // Nothing answers there.
    let nobody = UdpSocket::bind((HERE, 0)).await.unwrap();
    let nobody = nobody.local_addr().unwrap();
    let open = || Door::open(nobody);
    let (anju, kafei) = tokio::join!(open(), open());
    let (anju, kafei) = (anju.unwrap(), kafei.unwrap());
    let (anju_at, kafei_at) = (anju.spot(), kafei.spot());
    let met = tokio::join!(anju.meet(&kafei_at, WITHIN), kafei.meet(&anju_at, WITHIN));
    assert!(met.0.is_ok() && met.1.is_ok());
}

#[tokio::test]
async fn somebody_else_never_gets_in() {
    let finder = finder().await;
    let within = Duration::from_secs(3);
    for _ in 0..2 {
        let open = || Door::open(finder);
        let (anju, kafei, skull) = tokio::join!(open(), open(), open());
        let (anju, kafei, skull) = (anju.unwrap(), kafei.unwrap(), skull.unwrap());
        // She expects Kafei, and it's somebody else who is there and knows hers.
        let wrong = Spot {
            key: kafei.spot().key,
            places: skull.spot().places,
        };
        let anju_at = anju.spot();
        let met = tokio::join!(anju.meet(&wrong, within), skull.meet(&anju_at, within));
        assert!(met.0.is_err() && met.1.is_err());
    }
}

#[tokio::test]
async fn a_door_knows_when_it_is_seen_elsewhere() {
    let finder = finder().await;
    let router = Router::new(Lets::WhoWasKnockedAt);
    let (mut door, before) = behind(&router, finder).await;
    assert!(!door.look().await.unwrap());
    router.forgets().await;
    assert!(door.look().await.unwrap());
    let now = door.spot();
    assert_ne!(now.places[1], before.places[0]);
    assert_eq!(now.key, before.key);
}

#[tokio::test]
async fn nothing_is_kept_of_what_broke_off() {
    let (anju, kafei) = meet(Lets::Everybody, Lets::Everybody, None, WITHIN)
        .await
        .unwrap();
    let (hers, his) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mask = file(hers.path(), "mask.bin", 30_000_000);

    // There's no such folder, so it can't be saved, and she hears why.
    let gone = his.path().join("gone");
    let (went, came) = tokio::join!(send(&anju, &mask, "1", &|_| {}), take(&kafei, &gone));
    assert!(went.unwrap_err().to_string().contains("can't save it"));
    assert!(came.is_err());

    let halfway = tokio::sync::Notify::new();
    let tell = |gone| {
        if gone > 5_000_000 {
            halfway.notify_one();
        }
    };
    let sends = async {
        tokio::select! {
            _ = send(&anju, &mask, "2", &tell) => panic!("it all went"),
            () = halfway.notified() => {}
        }
        anju.close(Ended::Lost).await;
    };
    let ((), came) = tokio::join!(sends, take(&kafei, his.path()));
    assert!(came.is_err());
    assert_eq!(names(his.path()), [""; 0]);
    let ended = timeout(Duration::from_secs(5), kafei.gone()).await;
    assert_eq!(ended.unwrap(), Ended::Lost);
}

/// What Astral says of it, so that both sides mean the same.
#[test]
fn a_meeting_keeps_its_shape() {
    let spot = Spot {
        key: "k".to_string(),
        places: vec!["203.0.113.7:50000".parse().unwrap()],
    };
    let said = serde_json::to_string(&Straight::Meet(spot)).unwrap();
    assert_eq!(
        said,
        r#"{"meet":{"key":"k","places":["203.0.113.7:50000"]}}"#
    );
    assert_eq!(
        serde_json::to_string(&Straight::There).unwrap(),
        r#""there""#
    );
}
