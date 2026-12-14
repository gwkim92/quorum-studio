//! The switcher needs labels and activity, never another project's conversation,
//! CLI profile, media or tool configuration.
use super::*;

impl Studio {
    pub(crate) fn running_count(&self) -> usize {
        self.active.len()
    }
    pub(crate) fn listing(&self) -> Value {
        let rooms: Vec<_> = self.data["rooms"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                json!({"id":r["id"].as_str(),"name":r["name"].as_str(),
                "status":r["nativeRun"]["status"].as_str()})
            })
            .collect();
        let prefs = preferences(&self.data);
        let name = prefs["projectName"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or_else(|| self.project.file_name()?.to_str())
            .unwrap_or("프로젝트");
        json!({"name":name,"project":self.project,"edits":self.edits,"running":self.active.len(),"rooms":rooms})
    }
}
