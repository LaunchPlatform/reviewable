//! Highlight-only formats: Markdown and common config files.
//!
//! These modules are not in [`languages`](super::languages). [`for_path`](super::for_path)
//! leaves them out, so the symbol index does not parse them. [`for_highlight`](super::for_highlight)
//! selects them when a file is colored.

use std::path::Path;

use tree_sitter::Node;

use super::Definition;
use super::InlineHighlight;
use super::Language;
use super::Scope;

#[derive(Clone, Copy, Debug)]
enum Kind {
    Markdown,
    Yaml,
    Json,
    Toml,
    Ini,
    Xml,
    Properties,
    Hcl,
    Nix,
}

struct HighlightLang {
    id: &'static str,
    extensions: &'static [&'static str],
    filenames: &'static [&'static str],
    kind: Kind,
}

static MARKDOWN: HighlightLang = HighlightLang {
    id: "markdown",
    extensions: &["md", "markdown"],
    filenames: &[],
    kind: Kind::Markdown,
};

static YAML: HighlightLang = HighlightLang {
    id: "yaml",
    extensions: &["yml", "yaml"],
    filenames: &[],
    kind: Kind::Yaml,
};

static JSON: HighlightLang = HighlightLang {
    id: "json",
    extensions: &["json", "jsonc"],
    filenames: &[],
    kind: Kind::Json,
};

static TOML: HighlightLang = HighlightLang {
    id: "toml",
    extensions: &["toml"],
    filenames: &["Cargo.lock", "poetry.lock", "Pipfile"],
    kind: Kind::Toml,
};

static INI: HighlightLang = HighlightLang {
    id: "ini",
    extensions: &["ini", "cfg"],
    filenames: &[".editorconfig", ".gitconfig", ".gitmodules"],
    kind: Kind::Ini,
};

static XML: HighlightLang = HighlightLang {
    id: "xml",
    extensions: &["xml", "plist", "csproj", "props"],
    filenames: &[],
    kind: Kind::Xml,
};

static PROPERTIES: HighlightLang = HighlightLang {
    id: "properties",
    extensions: &["properties", "env"],
    filenames: &[],
    kind: Kind::Properties,
};

static HCL: HighlightLang = HighlightLang {
    id: "hcl",
    extensions: &["hcl", "tf", "tfvars"],
    filenames: &[],
    kind: Kind::Hcl,
};

static NIX: HighlightLang = HighlightLang {
    id: "nix",
    extensions: &["nix"],
    filenames: &[],
    kind: Kind::Nix,
};

static ALL: [&HighlightLang; 9] = [
    &MARKDOWN,
    &YAML,
    &JSON,
    &TOML,
    &INI,
    &XML,
    &PROPERTIES,
    &HCL,
    &NIX,
];

/// The upstream query captures entire strings and paths, which outrank the
/// variables and numbers inside interpolations. Color only the literal parts.
const NIX_QUERY: &str = r#"
(comment) @comment
["if" "then" "else" "let" "inherit" "in" "rec" "with" "assert" "or"] @keyword
[(integer_expression) (float_expression)] @number
["\"" "''" (string_fragment) (escape_sequence) (dollar_escape)
 (path_fragment) (spath_expression) (uri_expression)] @string

(identifier) @variable
(attrpath (identifier) @property)
(inherited_attrs (identifier) @property)
((variable_expression (identifier) @constant)
 (#any-of? @constant "true" "false" "null" "builtins"))
(apply_expression function: (variable_expression (identifier) @function))
(apply_expression function: (select_expression attrpath: (attrpath (identifier) @function .)))

(unary_expression operator: _ @operator)
(binary_expression operator: _ @operator)
[";" "." "," "=" ":" "?" "@" (ellipses) "(" ")" "[" "]" "{" "}" "${"] @punctuation
"#;

/// The upstream YAML query paints keys and string values with the same
/// `@string` capture. This overlay marks keys as `@type` so they win.
const YAML_KEY_QUERY: &str = "\
(block_mapping_pair
  key: (flow_node
    [
      (double_quote_scalar)
      (single_quote_scalar)
    ] @type))

(block_mapping_pair
  key: (flow_node
    (plain_scalar
      (string_scalar) @type)))

(flow_mapping
  (_
    key: (flow_node
      [
        (double_quote_scalar)
        (single_quote_scalar)
      ] @type)))

(flow_mapping
  (_
    key: (flow_node
      (plain_scalar
        (string_scalar) @type))))
";

/// The upstream INI query leaves values plain.
const INI_VALUE_QUERY: &str = "(setting (setting_value) @string)\n";

/// The upstream TOML query captures the whole pair as `@property`, which paints
/// `=` the same color as a key. Keys are already `@type`. Dotted keys stay
/// `@property` on the key alone.
const TOML_QUERY: &str = "\
(bare_key) @type

(quoted_key) @string

(pair
  (dotted_key
    (bare_key) @property))

(boolean) @boolean

(comment) @comment

(string) @string

[
  (integer)
  (float)
] @number

[
  (offset_date_time)
  (local_date_time)
  (local_date)
  (local_time)
] @string.special

[
  \".\"
  \",\"
] @punctuation.delimiter

\"=\" @operator

[
  \"[\"
  \"]\"
  \"[[\"
  \"]]\"
  \"{\"
  \"}\"
] @punctuation.bracket
";

/// `tree-sitter-hcl` ships no highlight query.
const HCL_QUERY: &str = "\
(comment) @comment

[
  (string_lit)
  (quoted_template)
  (heredoc_template)
  (template_literal)
] @string

(numeric_lit) @number

[
  (bool_lit)
  (null_lit)
] @constant.builtin

[
  \"for\"
  \"in\"
  \"if\"
  \"else\"
  \"endif\"
  \"endfor\"
] @keyword

(function_call
  (identifier) @function)

(attribute
  (identifier) @property)

(block
  (identifier) @type)

(identifier) @variable

\"=\" @operator

[
  \"{\"
  \"}\"
  \"[\"
  \"]\"
  \"(\"
  \")\"
] @punctuation.bracket

[
  \":\"
  \".\"
  \",\"
] @punctuation.delimiter
";

const MARKDOWN_INLINE_KINDS: &[&str] = &["inline", "pipe_table_cell"];

impl Language for HighlightLang {
    fn id(&self) -> &'static str {
        self.id
    }

    fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }

    fn grammar(&self) -> tree_sitter::Language {
        match self.kind {
            Kind::Markdown => tree_sitter_md::LANGUAGE.into(),
            Kind::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Kind::Json => tree_sitter_json::LANGUAGE.into(),
            Kind::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Kind::Ini => tree_sitter_ini::LANGUAGE.into(),
            Kind::Xml => tree_sitter_xml::LANGUAGE_XML.into(),
            Kind::Properties => tree_sitter_properties::LANGUAGE.into(),
            Kind::Hcl => tree_sitter_hcl::LANGUAGE.into(),
            Kind::Nix => tree_sitter_nix::LANGUAGE.into(),
        }
    }

    fn highlight_query(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Markdown => Some(tree_sitter_md::HIGHLIGHT_QUERY_BLOCK),
            Kind::Yaml => Some(tree_sitter_yaml::HIGHLIGHTS_QUERY),
            Kind::Json => Some(tree_sitter_json::HIGHLIGHTS_QUERY),
            Kind::Toml => Some(TOML_QUERY),
            Kind::Ini => Some(tree_sitter_ini::HIGHLIGHTS_QUERY),
            Kind::Xml => Some(tree_sitter_xml::XML_HIGHLIGHT_QUERY),
            Kind::Properties => Some(tree_sitter_properties::HIGHLIGHTS_QUERY),
            Kind::Hcl => Some(HCL_QUERY),
            Kind::Nix => Some(NIX_QUERY),
        }
    }

    fn extra_highlight_queries(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Yaml => {
                const QUERIES: &[&str] = &[YAML_KEY_QUERY];
                QUERIES
            }
            Kind::Ini => {
                const QUERIES: &[&str] = &[INI_VALUE_QUERY];
                QUERIES
            }
            Kind::Markdown
            | Kind::Json
            | Kind::Toml
            | Kind::Xml
            | Kind::Properties
            | Kind::Hcl
            | Kind::Nix => &[],
        }
    }

    fn inline_highlight(&self) -> Option<InlineHighlight> {
        match self.kind {
            Kind::Markdown => Some(InlineHighlight {
                grammar: tree_sitter_md::INLINE_LANGUAGE.into(),
                query: tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
                content_kinds: MARKDOWN_INLINE_KINDS,
            }),
            Kind::Yaml
            | Kind::Json
            | Kind::Toml
            | Kind::Ini
            | Kind::Xml
            | Kind::Properties
            | Kind::Hcl
            | Kind::Nix => None,
        }
    }

    fn define<'a>(&self, _node: Node<'a>, _scope: &Scope<'_>) -> Option<Definition<'a>> {
        match self.kind {
            Kind::Markdown
            | Kind::Yaml
            | Kind::Json
            | Kind::Toml
            | Kind::Ini
            | Kind::Xml
            | Kind::Properties
            | Kind::Hcl
            | Kind::Nix => None,
        }
    }

    fn is_ident(&self, _kind: &str) -> bool {
        false
    }
}

pub(super) fn for_path(path: &Path) -> Option<&'static dyn Language> {
    let name = path.file_name().and_then(|name| name.to_str())?;
    // A real extension wins over the dotenv prefix, so `.env.yaml` stays YAML.
    // `.env` and `.env.local` have no highlight extension and fall through.
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str())
        && let Some(lang) = ALL.iter().find(|lang| lang.extensions.contains(&ext))
    {
        return Some(*lang);
    }
    if is_dotenv_name(name) {
        return Some(&PROPERTIES);
    }
    if let Some(lang) = ALL.iter().find(|lang| lang.filenames.contains(&name)) {
        return Some(*lang);
    }
    None
}

/// `.env` and `.env.local` have no single extension that names the format.
fn is_dotenv_name(name: &str) -> bool {
    name == ".env" || name.starts_with(".env.")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use tree_sitter::Parser;
    use tree_sitter::Query;

    use crate::extract::extract_with;

    #[test]
    fn highlight_cache_ids_are_unique_across_registries() {
        use super::Language;
        let mut ids = HashSet::new();
        for id in super::super::languages()
            .iter()
            .map(|lang| lang.id())
            .chain(super::ALL.iter().map(|lang| lang.id()))
        {
            assert!(ids.insert(id), "duplicate highlight language {id}");
        }
    }

    #[test]
    fn each_config_path_selects_its_grammar() {
        let cases = [
            ("README.md", "markdown"),
            ("docs/README.markdown", "markdown"),
            ("app.yml", "yaml"),
            ("app.yaml", "yaml"),
            ("settings.json", "json"),
            ("tsconfig.jsonc", "json"),
            ("Cargo.toml", "toml"),
            ("Cargo.lock", "toml"),
            ("poetry.lock", "toml"),
            ("Pipfile", "toml"),
            ("app.ini", "ini"),
            ("app.cfg", "ini"),
            (".editorconfig", "ini"),
            (".gitconfig", "ini"),
            (".gitmodules", "ini"),
            ("pom.xml", "xml"),
            ("Info.plist", "xml"),
            ("src/App.csproj", "xml"),
            ("build/dir.props", "xml"),
            ("app.properties", "properties"),
            ("config.env", "properties"),
            (".env", "properties"),
            (".env.local", "properties"),
            (".env.production", "properties"),
            (".env.yaml", "yaml"),
            (".env.json", "json"),
            (".env.toml", "toml"),
            (".env.md", "markdown"),
            ("main.tf", "hcl"),
            ("main.tfvars", "hcl"),
            ("deploy.hcl", "hcl"),
            ("modules/default.nix", "nix"),
        ];
        let mut seen = HashSet::new();
        for (path, id) in cases {
            assert!(
                super::super::for_path(Path::new(path)).is_none(),
                "{path} joined the symbol index"
            );
            assert!(
                super::super::is_highlight_only(Path::new(path)),
                "{path} is still a navigation target"
            );
            let lang =
                super::super::for_highlight(Path::new(path)).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(lang.id(), id, "{path}");
            if seen.insert(id) {
                let grammar = lang.grammar();
                if let Some(query) = lang.highlight_query() {
                    Query::new(&grammar, query).unwrap_or_else(|err| {
                        panic!("{id} highlight query failed to compile: {err}")
                    });
                } else {
                    panic!("{id} has no highlight query");
                }
                for query in lang.extra_highlight_queries() {
                    Query::new(&grammar, query).unwrap_or_else(|err| {
                        panic!("{id} extra highlight query failed to compile: {err}")
                    });
                }
                if let Some(inline) = lang.inline_highlight() {
                    Query::new(&inline.grammar, inline.query).unwrap_or_else(|err| {
                        panic!("{id} inline highlight query failed to compile: {err}")
                    });
                }
            }
        }
        assert!(super::super::for_highlight(Path::new("notes.txt")).is_none());
        assert!(!super::super::is_highlight_only(Path::new("notes.txt")));
        assert!(!super::super::is_highlight_only(Path::new("src/lib.rs")));
        assert_eq!(
            super::super::for_highlight(Path::new("src/lib.rs"))
                .expect("rust")
                .id(),
            "rust"
        );
        assert_eq!(
            super::super::for_highlight(Path::new(".env.rs"))
                .expect("rust file")
                .id(),
            "rust"
        );
        assert!(super::super::for_highlight(Path::new("nginx.conf")).is_none());
    }

    #[test]
    fn highlight_only_files_have_no_symbols() {
        let samples = [
            ("README.md", "# Title\n\nhello\n"),
            ("app.yaml", "name: box\n"),
            ("app.json", "{ \"name\": \"box\" }\n"),
            ("Cargo.toml", "[package]\nname = \"box\"\n"),
            ("app.ini", "[server]\nport = 1\n"),
            ("app.xml", "<note id=\"1\">hi</note>\n"),
            ("app.properties", "name=box\n"),
            (".env", "PORT=8080\n"),
            (
                "main.tf",
                "resource \"bucket\" \"main\" {\n  name = \"box\"\n}\n",
            ),
        ];
        for (path, source) in samples {
            let lang = super::super::for_highlight(Path::new(path)).expect(path);
            let mut parser = Parser::new();
            parser
                .set_language(&lang.grammar())
                .unwrap_or_else(|err| panic!("{path} grammar: {err}"));
            let extracted = extract_with(&mut parser, lang, source).expect(path);
            assert!(
                extracted.file.symbols.is_empty(),
                "{path} symbols {:?}",
                extracted.file.symbols.len()
            );
            assert!(
                extracted.file.sites.is_empty(),
                "{path} sites {:?}",
                extracted.file.sites.len()
            );
        }
    }
}
