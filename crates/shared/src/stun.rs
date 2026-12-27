//! "Which address do you see me from?" and its answer, the way everybody asks it (RFC
//! 8489), so that a call's web view can ask the same one.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const HEADER: usize = 20;
const ASKS: [u8; 2] = [0x00, 0x01];
const ANSWERS: [u8; 2] = [0x01, 0x01];
const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const SEEN_FROM: [u8; 2] = [0x00, 0x20];

/// Comes back with the answer, so nobody else's is taken for it.
pub type Ask = [u8; 12];

pub fn question(ask: &Ask) -> Vec<u8> {
    message(ASKS, ask, &[])
}

/// None when it isn't a question.
pub fn asked(packet: &[u8]) -> Option<Ask> {
    read(packet, ASKS).map(|(ask, _)| ask)
}

pub fn answer(ask: &Ask, seen: SocketAddr) -> Vec<u8> {
    let ip = seen.ip().to_canonical();
    let mut value = vec![0, if ip.is_ipv4() { 1 } else { 2 }];
    value.extend(hidden(&seen.port().to_be_bytes(), ask));
    match ip {
        IpAddr::V4(ip) => value.extend(hidden(&ip.octets(), ask)),
        IpAddr::V6(ip) => value.extend(hidden(&ip.octets(), ask)),
    }
    let mut body = SEEN_FROM.to_vec();
    body.extend((value.len() as u16).to_be_bytes());
    body.extend(value);
    message(ANSWERS, ask, &body)
}

/// None when it isn't the answer to `ask`.
pub fn answered(packet: &[u8], ask: &Ask) -> Option<SocketAddr> {
    let (to, mut body) = read(packet, ANSWERS)?;
    if to != *ask {
        return None;
    }
    while let Some((head, rest)) = body.split_at_checked(4) {
        let size = u16::from_be_bytes([head[2], head[3]]) as usize;
        let value = rest.get(..size)?;
        if head[..2] == SEEN_FROM {
            return place(value, ask);
        }
        body = rest.get(size.next_multiple_of(4)..)?;
    }
    None
}

fn place(value: &[u8], ask: &Ask) -> Option<SocketAddr> {
    let port = hidden(value.get(2..4)?, ask);
    let ip = hidden(value.get(4..)?, ask);
    let ip = match value[1] {
        1 => IpAddr::from(Ipv4Addr::from(<[u8; 4]>::try_from(ip).ok()?)),
        2 => IpAddr::from(Ipv6Addr::from(<[u8; 16]>::try_from(ip).ok()?)),
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_be_bytes([port[0], port[1]])))
}

/// Some routers change every address they find in a packet, so it's never written plainly.
/// The same again shows it.
fn hidden(part: &[u8], ask: &Ask) -> Vec<u8> {
    let over = COOKIE.iter().chain(ask);
    part.iter()
        .zip(over)
        .map(|(one, over)| one ^ over)
        .collect()
}

fn message(kind: [u8; 2], ask: &Ask, body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u16).to_be_bytes();
    [&kind[..], &size, &COOKIE, ask, body].concat()
}

fn read(packet: &[u8], kind: [u8; 2]) -> Option<(Ask, &[u8])> {
    let (head, body) = packet.split_at_checked(HEADER)?;
    let size = u16::from_be_bytes([head[2], head[3]]) as usize;
    let right = head[..2] == kind && head[4..8] == COOKIE && size == body.len();
    right.then(|| (head[8..].try_into().expect("12 are left"), body))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ones in RFC 5769, less what we never send.
    #[test]
    fn it_reads_what_others_write() {
        let ask = *b"\xb7\xe7\xa7\x01\xbc\x34\xd6\x86\xfa\x87\xdf\xae";
        let head = b"\x01\x01\x00\x0c\x21\x12\xa4\x42";
        let v4 = b"\x00\x20\x00\x08\x00\x01\xa1\x47\xe1\x12\xa6\x43";
        let packet = [&head[..], &ask, v4].concat();
        let seen = "192.0.2.1:32853".parse().unwrap();
        assert_eq!(answered(&packet, &ask), Some(seen));
        assert_eq!(answer(&ask, seen), packet);

        let head = b"\x01\x01\x00\x18\x21\x12\xa4\x42";
        let v6 = b"\x00\x20\x00\x14\x00\x02\xa1\x47\x01\x13\xa9\xfa\xa5\xd3\xf1\x79\xbc\x25\xf4\xb5\xbe\xd2\xb9\xd9";
        let packet = [&head[..], &ask, v6].concat();
        let seen = "[2001:db8:1234:5678:11:2233:4455:6677]:32853"
            .parse()
            .unwrap();
        assert_eq!(answered(&packet, &ask), Some(seen));
        assert_eq!(answer(&ask, seen), packet);
    }

    #[test]
    fn anything_else_is_nothing() {
        let ask = [7; 12];
        let question = question(&ask);
        assert_eq!(asked(&question), Some(ask));
        assert_eq!(question.len(), HEADER);

        let answer = answer(&ask, "192.0.2.1:50000".parse().unwrap());
        assert_eq!(asked(&answer), None);
        assert_eq!(answered(&answer, &[8; 12]), None);
        for short in 0..answer.len() {
            assert_eq!(answered(&answer[..short], &ask), None);
            assert_eq!(asked(&question[..short.min(HEADER - 1)]), None);
        }
        let mut odd = answer.clone();
        odd[23] = 200;
        assert_eq!(answered(&odd, &ask), None);
    }
}
