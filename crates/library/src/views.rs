// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Lists that fill themselves: a search and its filters under a name.

use crate::{Library, change};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct View {
    pub name: String,
    /// See `Book::is_on`.
    pub place: String,
    pub query: String,
    /// See `matches`.
    pub filter: BTreeSet<String>,
}

impl View {
    /// The same for all spellings of a name.
    pub fn item(&self) -> String {
        format!("view:{}", self.name.trim().to_lowercase())
    }
}

impl Library {
    pub fn views(&self) -> Result<Vec<View>> {
        let mut views = Vec::new();
        for item in self.store.items("view:")? {
            let fields = self.store.item(&item)?;
            if fields.get("removed") == Some(&true.into()) {
                continue;
            }
            // One that another device wrote in another way must not hide the library.
            let view = serde_json::from_value::<View>(fields.into());
            views.extend(view.ok().filter(|view| view.item() == item));
        }
        Ok(views)
    }

    /// Keeps `view` instead of `old`, which can have another name or be the same one.
    pub fn change_view(&mut self, old: Option<&View>, view: Option<&View>) -> Result<()> {
        let mut changes = Vec::new();
        if let Some(old) = old {
            changes.push(change(&old.item(), json!({ "removed": true }), None));
        }
        if let Some(view) = view {
            let mut set = json!(view);
            set["removed"] = Value::Null;
            changes.retain(|it| it.item != view.item());
            changes.push(change(&view.item(), set, None));
        }
        self.change(changes)
    }
}
