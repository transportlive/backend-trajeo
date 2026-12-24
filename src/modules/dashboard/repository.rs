//! The saved list of widgets.

use crate::core::database::{Database, Result};

impl Database {
    /// The saved list of widgets, in JSON.
    pub fn dashboard(&self, user_id: &str) -> Result<Option<String>> {
        self.one("SELECT widgets FROM dashboards WHERE user_id = ?1", &[&user_id], |r| r.get(0))
    }

    pub fn put_dashboard(&self, user_id: &str, widgets: &str) -> Result<()> {
        self.write().execute(
            "INSERT INTO dashboards (user_id, widgets) VALUES (?1, ?2)
             ON CONFLICT DO UPDATE SET widgets = ?2",
            [user_id, widgets],
        )?;
        Ok(())
    }
}
