//! Filters of the list, and the messages of the socket.

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Filter {
    pub bbox: Option<String>,
    pub routes: Option<String>,
    pub carriers: Option<String>,
    pub kinds: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Request {
    Subscribe {
        bbox: Option<[f64; 4]>,
        #[serde(default)]
        routes: Option<Vec<String>>,
        #[serde(default)]
        carriers: Option<Vec<String>>,
        #[serde(default)]
        kinds: Option<Vec<String>>,
    },
}
