//! Port of `common/jobs/jobset.{h,cpp}` — the `.kicad_jobset` file model.
//!
//! ## Round-trip / unknown-field fidelity
//!
//! In C++ each `JOBSET_JOB`/`JOBSET_DESTINATION` carries a typed `JOB` /
//! `JOBS_OUTPUT_HANDLER` whose `FromJson`/`ToJson` only touch the fields it
//! knows about, but the per-job parameter sets are large and entirely opaque to
//! the jobset layer (`to_json` simply calls `m_job->ToJson(settings)`). To get
//! exact round-tripping plus unknown-field preservation (the kicad-settings
//! convention) without re-declaring every `JOB_EXPORT_*` parameter struct, we
//! keep each job/output `settings` blob as a raw `serde_json::Value`. The runner
//! reads only the handful of fields it needs (output paths, special-job command,
//! etc.) directly from that `Value`; everything else round-trips verbatim.
//!
//! Serialization matches nlohmann's `std::setw(2)` pretty printer with
//! alphabetically sorted keys, reusing `kicad_settings::json_settings::
//! dump_pretty_sorted` (the same primitive every other settings writer uses).

use std::path::Path;

use kicad_settings::json_settings::dump_pretty_sorted;
use serde_json::{json, Map, Value};

/// `jobsFileSchemaVersion` (jobset.cpp:38).
pub const JOBS_FILE_SCHEMA_VERSION: i64 = 1;

/// `JOBSET_DESTINATION_T` (jobset.h:99).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationType {
    /// `"folder"`
    Folder,
    /// `"archive"`
    Archive,
}

impl DestinationType {
    fn as_str(self) -> &'static str {
        match self {
            DestinationType::Folder => "folder",
            DestinationType::Archive => "archive",
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "folder" => Some(DestinationType::Folder),
            "archive" => Some(DestinationType::Archive),
            _ => None,
        }
    }

    /// `GetDefaultDescription()` for the matching output handler.
    pub fn default_description(self) -> &'static str {
        match self {
            DestinationType::Folder => "Folder",
            DestinationType::Archive => "Archive",
        }
    }
}

/// `JOBSET_JOB` (jobset.h:75).
#[derive(Debug, Clone)]
pub struct JobsetJob {
    pub id: String,
    pub job_type: String,
    pub description: String,
    /// The opaque per-type parameter set (`m_job->ToJson(settings)`).
    pub settings: Value,
}

impl JobsetJob {
    /// `JOBSET_JOB::GetDescription()` (jobset.cpp:178): falls back to the job's
    /// default description (which for most jobs is empty).
    pub fn description(&self) -> &str {
        &self.description
    }

    /// `to_json(JOBSET_JOB)` (jobset.cpp:56).
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "type": self.job_type,
            "description": self.description,
            "settings": self.settings,
        })
    }

    /// `from_json(JOBSET_JOB)` (jobset.cpp:68). Returns `None` on a structurally
    /// invalid entry (missing `type`/`id`/`settings`), mirroring `j.at()` throw.
    fn from_json(j: &Value) -> Option<Self> {
        let obj = j.as_object()?;
        let job_type = obj.get("type")?.as_str()?.to_string();
        let id = obj.get("id")?.as_str()?.to_string();
        // j.value("description", "")
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        // j.at("settings") — required.
        let settings = obj.get("settings")?.clone();

        Some(JobsetJob {
            id,
            job_type,
            description,
            settings,
        })
    }
}

/// `JOBSET_DESTINATION` (jobset.h:117) — what C++ stores as an "output".
#[derive(Debug, Clone)]
pub struct JobsetDestination {
    pub id: String,
    pub dest_type: DestinationType,
    pub description: String,
    /// `m_only`: ids of the jobs this destination runs (empty = all).
    pub only: Vec<String>,
    /// The output handler's settings blob (`output_path`, `format`, …).
    pub settings: Value,
}

impl JobsetDestination {
    /// `JOBSET_DESTINATION::GetDescription()` (jobset.cpp:152).
    pub fn description(&self) -> String {
        if self.description.is_empty() {
            self.dest_type.default_description().to_string()
        } else {
            self.description.clone()
        }
    }

    /// `m_outputHandler->GetOutputPath()` — the configured `output_path`.
    pub fn output_path(&self) -> String {
        self.settings
            .get("output_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    /// `to_json(JOBSET_DESTINATION)` (jobset.cpp:85).
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "type": self.dest_type.as_str(),
            "only": self.only,
            "description": self.description,
            "settings": self.settings,
        })
    }

    /// `from_json(JOBSET_DESTINATION)` (jobset.cpp:98).
    fn from_json(j: &Value) -> Option<Self> {
        let obj = j.as_object()?;
        // During 9.0 development outputs didn't get ids; synthesize one (KIID()).
        let id = match obj.get("id").and_then(Value::as_str) {
            Some(s) => s.to_string(),
            None => new_kiid(),
        };
        let dest_type = DestinationType::from_str(obj.get("type")?.as_str()?)?;
        // j.value("only", {})
        let only = obj
            .get("only")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let settings = obj.get("settings")?.clone();

        Some(JobsetDestination {
            id,
            dest_type,
            description,
            only,
            settings,
        })
    }
}

/// Parse / load / serialize error.
#[derive(Debug, thiserror::Error)]
pub enum JobsetError {
    #[error("failed to parse jobset JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("jobset file I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed jobset: missing or invalid '{0}'")]
    Malformed(&'static str),
}

/// `JOBSET` (jobset.h:147). A `JSON_SETTINGS` with a `jobs` list, an `outputs`
/// list, and a `meta.version`.
#[derive(Debug, Clone)]
pub struct Jobset {
    pub jobs: Vec<JobsetJob>,
    pub destinations: Vec<JobsetDestination>,
    /// `meta.version`; defaults to the current schema version.
    pub version: i64,
    /// The document as loaded from disk, used to preserve unknown top-level keys
    /// (anything besides `jobs`/`outputs`/`meta`) on re-serialization — the
    /// kicad-settings unknown-field preservation convention.
    original: Value,
}

impl Default for Jobset {
    fn default() -> Self {
        Jobset {
            jobs: Vec::new(),
            destinations: Vec::new(),
            version: JOBS_FILE_SCHEMA_VERSION,
            original: Value::Object(Map::new()),
        }
    }
}

impl Jobset {
    /// Parse a `.kicad_jobset` document (`JSON_SETTINGS::LoadFromString` +
    /// `from_json` of the `jobs`/`outputs` PARAM_LISTs).
    pub fn parse(text: &str) -> Result<Self, JobsetError> {
        let doc: Value = serde_json::from_str(text)?;

        let jobs = doc
            .get("jobs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JobsetJob::from_json)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let destinations = doc
            .get("outputs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JobsetDestination::from_json)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // meta.version, defaulting to current schema version (PARAM<int> default).
        let version = doc
            .get("meta")
            .and_then(|m| m.get("version"))
            .and_then(Value::as_i64)
            .unwrap_or(JOBS_FILE_SCHEMA_VERSION);

        Ok(Jobset {
            jobs,
            destinations,
            version,
            original: doc,
        })
    }

    /// Load from a file path.
    pub fn load(path: &Path) -> Result<Self, JobsetError> {
        let text = std::fs::read_to_string(path)?;
        Self::parse(&text)
    }

    /// Serialize to the canonical `.kicad_jobset` text (sorted keys, 2-space
    /// indent, trailing newline) — `JSON_SETTINGS::SaveToFile`.
    ///
    /// Unknown top-level keys present in the loaded document are preserved; the
    /// `jobs`, `outputs` and `meta` keys are re-emitted from the typed model.
    pub fn to_string_pretty(&self) -> String {
        // Start from the original document so unknown top-level fields survive,
        // then overwrite the keys the typed model owns.
        let mut doc = match &self.original {
            Value::Object(_) => self.original.clone(),
            _ => Value::Object(Map::new()),
        };
        let obj = doc.as_object_mut().expect("object");

        obj.insert(
            "jobs".to_string(),
            Value::Array(self.jobs.iter().map(JobsetJob::to_json).collect()),
        );
        obj.insert(
            "outputs".to_string(),
            Value::Array(
                self.destinations
                    .iter()
                    .map(JobsetDestination::to_json)
                    .collect(),
            ),
        );

        // meta.version (preserve any other meta.* keys from the original).
        let meta = obj
            .entry("meta".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !meta.is_object() {
            *meta = Value::Object(Map::new());
        }
        meta.as_object_mut()
            .expect("object")
            .insert("version".to_string(), Value::from(self.version));

        dump_pretty_sorted(&doc)
    }

    /// `JOBSET::FindDestination` (jobset.cpp:281): match on id *or* description.
    /// Returns `None` (intentional failure) if zero or more than one matches.
    pub fn find_destination(&self, key: &str) -> Option<&JobsetDestination> {
        let matches: Vec<&JobsetDestination> = self
            .destinations
            .iter()
            .filter(|d| d.id == key || d.description == key)
            .collect();

        if matches.len() == 1 {
            Some(matches[0])
        } else {
            None
        }
    }

    /// `JOBSET::GetJobsForDestination` (jobset.cpp:307). With an empty `only`
    /// list, returns all jobs; otherwise returns the jobs named in `only`, in
    /// `only` order, skipping ids that don't resolve.
    pub fn jobs_for_destination(&self, dest: &JobsetDestination) -> Vec<&JobsetJob> {
        if dest.only.is_empty() {
            return self.jobs.iter().collect();
        }

        let mut result = Vec::new();
        for only_id in &dest.only {
            if let Some(job) = self.jobs.iter().find(|j| &j.id == only_id) {
                result.push(job);
            }
        }
        result
    }
}

/// `KIID().AsString()` — a fresh random UUID string (lower-case, hyphenated).
pub fn new_kiid() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vendored byte-for-byte copy of KiCad's own
    /// `qa/data/pcbnew/issue24474/common.kicad_jobset` (see
    /// `tests/data/jobset/`). Checked in so this crate compiles without the
    /// upstream C++ tree present: `include_str!` of an out-of-workspace path is
    /// a hard build error rather than a skippable test.
    const CORPUS: &str = include_str!("../../tests/data/jobset/common.kicad_jobset");

    #[test]
    fn parse_corpus() {
        let js = Jobset::parse(CORPUS).unwrap();
        assert_eq!(js.version, 1);
        assert_eq!(js.jobs.len(), 7);
        assert_eq!(js.destinations.len(), 2);

        // Job types in order.
        let types: Vec<&str> = js.jobs.iter().map(|j| j.job_type.as_str()).collect();
        assert_eq!(
            types,
            vec![
                "pcb_drc",
                "pcb_drc",
                "pcb_export_gerbers",
                "pcb_export_drill",
                "pcb_export_pos",
                "sch_export_plot_pdf",
                "sch_export_bom",
            ]
        );

        // Destinations.
        assert_eq!(js.destinations[0].dest_type, DestinationType::Archive);
        assert_eq!(js.destinations[1].dest_type, DestinationType::Folder);
        assert_eq!(
            js.destinations[0].output_path(),
            "output/${PROJECTNAME}-gerber.zip"
        );
        assert_eq!(js.destinations[0].only.len(), 2);
    }

    #[test]
    fn round_trip_semantic_equality() {
        let js = Jobset::parse(CORPUS).unwrap();
        let out = js.to_string_pretty();

        // Re-parse and compare as serde_json::Value for semantic equality.
        let a: Value = serde_json::from_str(CORPUS).unwrap();
        let b: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(a, b, "round-trip must be semantically identical");
    }

    #[test]
    fn round_trip_is_byte_stable() {
        // Loading our own re-serialized output and serializing again must be a
        // fixed point (idempotent).
        let js = Jobset::parse(CORPUS).unwrap();
        let once = js.to_string_pretty();
        let twice = Jobset::parse(&once).unwrap().to_string_pretty();
        assert_eq!(once, twice);
    }

    #[test]
    fn unknown_top_level_fields_preserved() {
        let text = r#"{
            "jobs": [],
            "outputs": [],
            "meta": { "version": 1 },
            "future_field": { "nested": [1, 2, 3] }
        }"#;
        let js = Jobset::parse(text).unwrap();
        let out = js.to_string_pretty();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v.get("future_field").unwrap()["nested"], json!([1, 2, 3]));
    }

    #[test]
    fn unknown_settings_fields_preserved() {
        // A job whose settings contains a field the runner never reads must
        // round-trip verbatim.
        let text = r#"{
            "jobs": [{
                "id": "abc",
                "type": "pcb_export_drill",
                "description": "d",
                "settings": { "output_dir": "x", "made_up_future_option": 99 }
            }],
            "outputs": [],
            "meta": { "version": 1 }
        }"#;
        let js = Jobset::parse(text).unwrap();
        let out = js.to_string_pretty();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["jobs"][0]["settings"]["made_up_future_option"], json!(99));
    }

    #[test]
    fn find_destination_by_id_and_description() {
        let js = Jobset::parse(CORPUS).unwrap();
        // By id.
        assert!(js
            .find_destination("d289a4c3-15ec-4e02-92f4-a3700d8878f8")
            .is_some());
        // By description.
        assert!(js.find_destination("Gerber archive").is_some());
        // Unknown.
        assert!(js.find_destination("nope").is_none());
    }

    #[test]
    fn jobs_for_destination_filters_by_only() {
        let js = Jobset::parse(CORPUS).unwrap();
        let archive = &js.destinations[0];
        let jobs = js.jobs_for_destination(archive);
        // only=[gerbers, drill]
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].job_type, "pcb_export_gerbers");
        assert_eq!(jobs[1].job_type, "pcb_export_drill");
    }

    #[test]
    fn jobs_for_destination_empty_only_returns_all() {
        let text = r#"{
            "jobs": [
                {"id":"a","type":"pcb_export_drill","description":"","settings":{}},
                {"id":"b","type":"pcb_export_pos","description":"","settings":{}}
            ],
            "outputs": [
                {"id":"o","type":"folder","only":[],"description":"","settings":{"output_path":"out/"}}
            ],
            "meta": {"version": 1}
        }"#;
        let js = Jobset::parse(text).unwrap();
        let jobs = js.jobs_for_destination(&js.destinations[0]);
        assert_eq!(jobs.len(), 2);
    }
}
