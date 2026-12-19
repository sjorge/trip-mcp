use serde::{Deserialize, Serialize};

use crate::trip::client::TripClient;
use crate::trip::error::TripError;
use crate::trip::patch::Patch;

#[derive(Debug, Clone, Deserialize)]
pub struct PackingEntryWire {
    pub id: i64,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub qt: Option<i64>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub packed: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PackingListWire {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub items: Vec<PackingEntryWire>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChecklistEntryWire {
    pub id: i64,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub notify_dt: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChecklistListWire {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub items: Vec<ChecklistEntryWire>,
}

#[derive(Debug, Serialize)]
pub struct ListNameBody {
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct PackingEntryCreateBody {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qt: Option<i64>,
    pub category: String,
    pub packed: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct PackingEntryUpdateBody {
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub text: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub qt: Patch<i64>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub category: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub packed: Patch<bool>,
}

impl PackingEntryUpdateBody {
    pub fn is_empty(&self) -> bool {
        self.text.is_absent()
            && self.qt.is_absent()
            && self.category.is_absent()
            && self.packed.is_absent()
    }
}

#[derive(Debug, Serialize)]
pub struct ChecklistEntryCreateBody {
    pub text: String,
    pub checked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_dt: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct ChecklistEntryUpdateBody {
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub text: Patch<String>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub checked: Patch<bool>,
    #[serde(skip_serializing_if = "Patch::is_absent")]
    pub notify_dt: Patch<String>,
}

impl ChecklistEntryUpdateBody {
    pub fn is_empty(&self) -> bool {
        self.text.is_absent() && self.checked.is_absent() && self.notify_dt.is_absent()
    }
}

impl TripClient {
    pub async fn create_packing_list(
        &self,
        trip_id: i64,
        name: String,
    ) -> Result<PackingListWire, TripError> {
        let trip = trip_id.to_string();
        self.post_json(
            &["api", "trips", &trip, "packing-lists"],
            &ListNameBody { name },
        )
        .await
    }

    pub async fn rename_packing_list(
        &self,
        trip_id: i64,
        list_id: i64,
        name: String,
    ) -> Result<PackingListWire, TripError> {
        let trip = trip_id.to_string();
        let list = list_id.to_string();
        self.put_json(
            &["api", "trips", &trip, "packing-lists", &list],
            &ListNameBody { name },
        )
        .await
    }

    pub async fn delete_packing_list(&self, trip_id: i64, list_id: i64) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let list = list_id.to_string();
        self.delete_unit(&["api", "trips", &trip, "packing-lists", &list])
            .await
    }

    pub async fn add_packing_entry(
        &self,
        trip_id: i64,
        list_id: Option<i64>,
        body: &PackingEntryCreateBody,
    ) -> Result<PackingEntryWire, TripError> {
        let trip = trip_id.to_string();
        match list_id {
            None => {
                self.post_json(&["api", "trips", &trip, "packing"], body)
                    .await
            }
            Some(list_id) => {
                let list = list_id.to_string();
                self.post_json(
                    &["api", "trips", &trip, "packing-lists", &list, "items"],
                    body,
                )
                .await
            }
        }
    }

    pub async fn update_packing_entry(
        &self,
        trip_id: i64,
        list_id: Option<i64>,
        entry_id: i64,
        body: &PackingEntryUpdateBody,
    ) -> Result<PackingEntryWire, TripError> {
        let trip = trip_id.to_string();
        let entry = entry_id.to_string();
        match list_id {
            None => {
                self.put_json(&["api", "trips", &trip, "packing", &entry], body)
                    .await
            }
            Some(list_id) => {
                let list = list_id.to_string();
                self.put_json(
                    &[
                        "api",
                        "trips",
                        &trip,
                        "packing-lists",
                        &list,
                        "items",
                        &entry,
                    ],
                    body,
                )
                .await
            }
        }
    }

    pub async fn delete_packing_entry(
        &self,
        trip_id: i64,
        list_id: Option<i64>,
        entry_id: i64,
    ) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let entry = entry_id.to_string();
        match list_id {
            None => {
                self.delete_unit(&["api", "trips", &trip, "packing", &entry])
                    .await
            }
            Some(list_id) => {
                let list = list_id.to_string();
                self.delete_unit(&[
                    "api",
                    "trips",
                    &trip,
                    "packing-lists",
                    &list,
                    "items",
                    &entry,
                ])
                .await
            }
        }
    }

    pub async fn create_checklist(
        &self,
        trip_id: i64,
        name: String,
    ) -> Result<ChecklistListWire, TripError> {
        let trip = trip_id.to_string();
        self.post_json(
            &["api", "trips", &trip, "checklists"],
            &ListNameBody { name },
        )
        .await
    }

    pub async fn rename_checklist(
        &self,
        trip_id: i64,
        list_id: i64,
        name: String,
    ) -> Result<ChecklistListWire, TripError> {
        let trip = trip_id.to_string();
        let list = list_id.to_string();
        self.put_json(
            &["api", "trips", &trip, "checklists", &list],
            &ListNameBody { name },
        )
        .await
    }

    pub async fn delete_checklist(&self, trip_id: i64, list_id: i64) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let list = list_id.to_string();
        self.delete_unit(&["api", "trips", &trip, "checklists", &list])
            .await
    }

    pub async fn add_checklist_entry(
        &self,
        trip_id: i64,
        list_id: Option<i64>,
        body: &ChecklistEntryCreateBody,
    ) -> Result<ChecklistEntryWire, TripError> {
        let trip = trip_id.to_string();
        match list_id {
            None => {
                self.post_json(&["api", "trips", &trip, "checklist"], body)
                    .await
            }
            Some(list_id) => {
                let list = list_id.to_string();
                self.post_json(&["api", "trips", &trip, "checklists", &list, "items"], body)
                    .await
            }
        }
    }

    pub async fn update_checklist_entry(
        &self,
        trip_id: i64,
        list_id: Option<i64>,
        entry_id: i64,
        body: &ChecklistEntryUpdateBody,
    ) -> Result<ChecklistEntryWire, TripError> {
        let trip = trip_id.to_string();
        let entry = entry_id.to_string();
        match list_id {
            None => {
                self.put_json(&["api", "trips", &trip, "checklist", &entry], body)
                    .await
            }
            Some(list_id) => {
                let list = list_id.to_string();
                self.put_json(
                    &["api", "trips", &trip, "checklists", &list, "items", &entry],
                    body,
                )
                .await
            }
        }
    }

    pub async fn delete_checklist_entry(
        &self,
        trip_id: i64,
        list_id: Option<i64>,
        entry_id: i64,
    ) -> Result<(), TripError> {
        let trip = trip_id.to_string();
        let entry = entry_id.to_string();
        match list_id {
            None => {
                self.delete_unit(&["api", "trips", &trip, "checklist", &entry])
                    .await
            }
            Some(list_id) => {
                let list = list_id.to_string();
                self.delete_unit(&["api", "trips", &trip, "checklists", &list, "items", &entry])
                    .await
            }
        }
    }

    pub async fn fetch_packing_entries(
        &self,
        trip_id: i64,
    ) -> Result<Vec<PackingEntryWire>, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id, "packing"])
            .await
    }

    pub async fn fetch_packing_lists(
        &self,
        trip_id: i64,
    ) -> Result<Vec<PackingListWire>, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id, "packing-lists"])
            .await
    }

    pub async fn fetch_checklist_entries(
        &self,
        trip_id: i64,
    ) -> Result<Vec<ChecklistEntryWire>, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id, "checklist"])
            .await
    }

    pub async fn fetch_checklists(
        &self,
        trip_id: i64,
    ) -> Result<Vec<ChecklistListWire>, TripError> {
        let id = trip_id.to_string();
        self.get_json_simple(&["api", "trips", &id, "checklists"])
            .await
    }
}
