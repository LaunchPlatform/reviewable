//! Addresses, the file model, and the blob cache described in the Reviewable
//! design note.
//!
//! Tree-sitter walks a blob once. The archive stores the model. A load uses
//! `rkyv::access` and does not rebuild the tables.

pub mod address;
pub mod cache;
pub mod extract;
pub mod hash;
pub mod language;
pub mod model;
pub mod tree;

pub use address::Address;
pub use address::Focus;
pub use address::Segment;
pub use address::line_address;
pub use address::line_span_address;
pub use address::symbol_address;
pub use cache::Cache;
pub use extract::extract_with;
pub use hash::ObjectHash;
pub use hash::blob_id;
pub use hash::content_key;
pub use language::InlineHighlight;
pub use language::Language;
pub use language::by_id;
pub use language::for_highlight;
pub use language::for_path;
pub use language::is_highlight_only;
pub use language::languages;
pub use language::select;
pub use model::KIND_FIELD;
pub use model::KIND_FN;
pub use model::KIND_IFACE;
pub use model::KIND_MOD;
pub use model::KIND_VAR;
pub use model::NONE;
pub use model::PackedFile;
pub use model::PackedSym;
pub use model::ResolvedId;
pub use model::from_archived_bytes;
pub use model::kind_name;
pub use model::publish;
pub use model::resolve_kept;
pub use tree::TreeDef;
pub use tree::TreeInput;
pub use tree::TreeModel;
pub use tree::build as build_tree;
pub use tree::from_archived_bytes as tree_from_archived_bytes;
pub use tree::lookup as lookup_tree;

/// Maximum file size in bytes accepted by the parser and indexer.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
