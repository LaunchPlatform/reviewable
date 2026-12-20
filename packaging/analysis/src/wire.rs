#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct AnalysisQuery {
    pub(crate) macro_call: bool,
    pub(crate) file: String,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) name: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticLink {
    pub(crate) file: String,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) target_file: String,
    pub(crate) target_line: u32,
    pub(crate) target_name: String,
}
