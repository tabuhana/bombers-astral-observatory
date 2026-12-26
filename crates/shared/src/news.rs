use serde::{Deserialize, Serialize};

use crate::Friends;

/// What a screen hears from `cup` by itself, one to a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "says", rename_all = "kebab-case")]
pub enum News {
    /// Whether Astral can be reached. Always first, and at every change.
    Line { connected: bool },
    /// The whole list, at first and whenever something in it is different.
    Friends(Friends),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Other, Status};

    #[test]
    fn what_a_screen_hears_keeps_its_shape() {
        let line = serde_json::to_string(&News::Line { connected: true }).unwrap();
        assert_eq!(line, r#"{"says":"line","connected":true}"#);

        let anju = Other {
            id: "a".to_string(),
            name: "Anju".to_string(),
            since: 1,
            status: Some(Status::Online),
            picture: Some("1.png".to_string()),
        };
        let friends = News::Friends(Friends {
            code: "1234-5678-9012-3456".to_string(),
            status: Status::Online,
            online: vec![anju],
            offline: Vec::new(),
            asking: Vec::new(),
            asked: Vec::new(),
            blocked: Vec::new(),
        });
        let line = r#"{"says":"friends","code":"1234-5678-9012-3456","status":"online","online":[{"id":"a","name":"Anju","since":1,"status":"online","picture":"1.png"}],"offline":[],"asking":[],"asked":[],"blocked":[]}"#;
        assert_eq!(serde_json::to_string(&friends).unwrap(), line);
        assert_eq!(serde_json::from_str::<News>(line).unwrap(), friends);
    }
}
