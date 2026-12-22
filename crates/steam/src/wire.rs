//! What the interface and this helper say to each other, one JSON object per line.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Search(Search),
    Subscribe(u64),
    Unsubscribe(u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    /// Popular within the last days.
    #[default]
    Trend,
    Votes,
    New,
    Updated,
    Subscribed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Search {
    /// Comes back with the answer.
    pub n: u64,
    pub text: String,
    pub sort: Sort,
    pub days: u32,
    /// Tags that must all be there.
    pub with: Vec<String>,
    /// Tags that must not be there.
    pub without: Vec<String>,
    /// Only what this person made.
    pub author: Option<u64>,
    /// Counts from 1.
    pub page: u32,
}

/// Whether something from the Workshop is on this computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Have {
    #[default]
    No,
    Waiting,
    /// Bytes so far, and all of them.
    Loading(u64, u64),
    Yes,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub title: String,
    pub about: String,
    pub preview: String,
    pub author: u64,
    pub tags: Vec<String>,
    pub size: u64,
    pub made: i64,
    pub updated: i64,
    pub subscribers: u64,
    /// 0 to 1, and how many people voted.
    pub score: f32,
    pub votes: u32,
    pub have: Have,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tell {
    Ready,
    /// Steam cannot be reached. Nothing else follows.
    Failed(String),
    /// Answer to a search.
    Found { n: u64, total: u32, items: Vec<Item> },
    Missed { n: u64, why: String },
    Name { id: u64, name: String },
    Have { id: u64, have: Have },
    /// Something the user asked for did not work.
    Wrong { id: u64, why: String },
}
