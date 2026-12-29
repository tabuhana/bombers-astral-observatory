use serde::{Deserialize, Serialize};

/// Where anyone hears whether everything of the old server is here. It needs no account.
pub const OLD: &str = "/old";

/// `copied` is true from the end of the first run that brought everything, and stays so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Old {
    pub copied: bool,
}
