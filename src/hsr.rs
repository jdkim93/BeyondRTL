use crate::model::{End, Id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Blocks = BTreeMap<Id, Block>;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub title: String,
    pub position: [f32; 2],
    #[serde(default)]
    pub requirements: String,
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    #[serde(default)]
    pub related: Vec<Related>,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub criterion: String,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub satisfied: bool,
    #[serde(default)]
    pub notes: Vec<Attachment>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub module: Vec<Id>,
    pub owner: Id,
    pub note_id: String,
    pub label: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Related {
    Instance(Id),
    Port(End),
}
impl Related {
    pub fn owner(self) -> Id {
        match self {
            Self::Instance(id) => id,
            Self::Port(e) => e.instance,
        }
    }
}
