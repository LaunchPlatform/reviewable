//! One module per language, plus registration.
//!
//! The walker, the cache, addresses, and navigation call [`Language`]. They do
//! not match on a language name. A new programming language is a module that
//! implements this trait and an entry in [`languages`]. Markdown and config
//! formats live in `markup` and are selected by [`for_highlight`], not by
//! [`for_path`], so the symbol index leaves them out.

mod c;
mod cpp;
mod csharp;
mod go;
mod java;
mod kotlin;
mod markup;
mod python;
mod ruby;
mod rust;
mod script;
mod swift;
mod syntax;

use std::path::Path;

use tree_sitter::Node;

use crate::model::PackedSym;
use crate::model::idx;

pub use c::LANGUAGE as C;
pub use go::LANGUAGE as GO;
pub use java::LANGUAGE as JAVA;
pub use python::LANGUAGE as PYTHON;
pub use rust::LANGUAGE as RUST;
pub use swift::LANGUAGE as SWIFT;

/// What a language module contributes for one syntax node.
#[non_exhaustive]
#[derive(Debug)]
pub enum Definition<'a> {
    /// A symbol that opens a container scope (function, type, module, etc.).
    Container(Container<'a>),
    /// One or more variable, parameter, or field bindings.
    Binding(Binding<'a>),
}

/// Specification for a container symbol produced by [`Language::define`].
#[derive(Debug)]
pub struct Container<'a> {
    /// Symbol kind tag from [`crate::model`] (`KIND_*`).
    pub kind: u8,
    /// Symbol role tag from [`crate::model`] (`ROLE_*`).
    pub role: u8,
    /// How the container's display name and address byte are derived.
    pub name: SymbolName<'a>,
    /// Whether the syntax node ordinarily requires a `body` child field.
    pub needs_body: bool,
    /// Whether to emit the container even when `body` is absent (e.g. prototypes).
    pub allow_nobody: bool,
    /// Parent symbol attachment strategy.
    pub parent: Parent<'a>,
}

/// How a container symbol's name and address byte are obtained from a syntax node.
#[non_exhaustive]
#[derive(Debug)]
pub enum SymbolName<'a> {
    /// The identifier node, or a node that contains it.
    Node(Node<'a>),
    /// A definition the grammar leaves unnamed. The address name is `_`.
    Unnamed,
    /// A display name that is not the identifier text (`Trait for Type`).
    /// `at` is the byte the address records.
    Label {
        /// Display label to intern as the symbol name.
        text: String,
        /// Syntax node whose start byte is recorded for the address.
        at: Node<'a>,
    },
}

/// How a container symbol chooses its parent in the symbol tree.
#[non_exhaustive]
#[derive(Debug)]
pub enum Parent<'a> {
    /// Attach to the currently enclosing container symbol.
    Enclosing,
    /// Parent is the type named by this identifier, filled after the walk.
    /// `None` leaves the symbol without an enclosing parent.
    Receiver(Option<Node<'a>>),
}

/// Variable, parameter, or field bindings extracted from a syntax node.
#[non_exhaustive]
#[derive(Debug)]
pub enum Binding<'a> {
    /// One or more identifier nodes sharing a kind and role.
    Names {
        /// Symbol kind tag from [`crate::model`] (`KIND_*`).
        kind: u8,
        /// Symbol role tag from [`crate::model`] (`ROLE_*`).
        role: u8,
        /// Identifier nodes introduced by this binding.
        names: Vec<Node<'a>>,
        /// Scope ends at this node (a `for` or `range`) rather than the block.
        scope_is_node: bool,
    },
    /// Pattern names with an explicit scope excluding their initializer.
    Pattern {
        /// Each name and the exclusive end of its declaration, including
        /// any alternatives that repeat that name.
        names: Vec<(Node<'a>, u32)>,
        /// Byte range where uses can see these names.
        scope: std::ops::Range<u32>,
    },
    /// Bindings introduced successively by a guard and available after it.
    Guard {
        /// Identifier and first byte visible to subsequent conditions.
        names: Vec<(Node<'a>, u32)>,
        /// The branch where none of the new names is visible.
        failure: std::ops::Range<u32>,
    },
    /// A single field bound onto an explicit parent container id.
    Field {
        /// Identifier node for the field name.
        name: Node<'a>,
        /// Target parent container symbol id.
        parent: u32,
    },
    /// Bind an alias to a field, reusing its address for later stores.
    FieldAlias {
        /// Identifier introduced by the alias.
        name: Node<'a>,
        /// Container that owns the field.
        parent: u32,
    },
    /// Individual variable or function-value declarators inside one declaration.
    Declarators {
        /// Symbol kind tag from [`crate::model`] (`KIND_*`).
        kind: u8,
        /// Symbol role tag from [`crate::model`] (`ROLE_*`).
        role: u8,
        /// Declarators extracted from the declaration node.
        items: Vec<Declarator<'a>>,
    },
}

/// One declarator inside a [`Binding::Declarators`] list.
#[non_exhaustive]
#[derive(Debug)]
pub enum Declarator<'a> {
    /// Plain variable declarator introducing one or more names.
    Names {
        /// Declarator node whose children are walked after emitting bindings.
        node: Node<'a>,
        /// Identifier nodes bound by this declarator.
        names: Vec<Node<'a>>,
        /// Exclusive byte offset where the binding's scope ends.
        scope_end: u32,
    },
    /// Variable initialized with a function expression or arrow function.
    Function {
        /// Identifier node naming the function binding.
        name: Node<'a>,
        /// Function expression or arrow function node.
        value: Node<'a>,
    },
}

/// How a name occurrence is used. The grammar decides this, not the spelling.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameUse {
    /// A call argument label, independent of a same-spelling value.
    Label,
    /// An identifier whose surrounding syntax marks a type annotation.
    Annotation,
    /// A type selected through an external qualifier.
    QualifiedType,
    /// Field or attribute access.
    Field,
    /// Dotted method call callee.
    Method,
}

/// Facts the walker has already established when a language classifies a node.
#[derive(Debug)]
pub struct Scope<'a> {
    /// Full UTF-8 source text of the file being walked.
    pub src: &'a str,
    /// Stack of enclosing container kinds, outermost first.
    pub stack: &'a [u8],
    /// Symbol id of the immediately enclosing container, or [`crate::model::NONE`].
    pub container: u32,
    /// Kind of [`Self::container`], if inside a container.
    pub container_kind: Option<u8>,
    /// Exclusive byte offset where the current lexical block ends.
    pub scope_end: u32,
    /// Symbols emitted so far during the walk.
    pub symbols: &'a [PackedSym],
    /// Interned names for [`Self::symbols`], in the same order as the string table.
    pub strings: &'a [String],
}

impl Scope<'_> {
    /// Walks enclosing containers upward and returns the nearest symbol matching `kind`.
    pub fn enclosing(&self, kind: u8) -> Option<u32> {
        let mut cur = self.container;
        for _ in 0..64 {
            if cur == crate::model::NONE {
                return None;
            }
            let symbol = self.symbols.get(idx(cur))?;
            if symbol.kind == kind {
                return Some(cur);
            }
            cur = symbol.parent;
        }
        None
    }

    /// Returns whether the innermost enclosing container is a function.
    pub fn in_function(&self) -> bool {
        self.stack.last().copied() == Some(crate::model::KIND_FN)
    }
}

/// Source bytes in, symbols and references out.
///
/// A new language implements [`id`](Language::id), [`extensions`](Language::extensions),
/// [`grammar`](Language::grammar), and [`define`](Language::define). The other
/// methods have defaults for the node names the shipped grammars share.
/// Override them when a grammar differs: highlight query, an inline grammar,
/// field versus method uses, ignored binding names, a bare parameter, and the
/// syntax predicates.
pub trait Language: Send + Sync {
    /// Stable lowercase language identifier used in cache keys and lookups.
    fn id(&self) -> &'static str;

    /// File extensions (without leading dots) associated with this language.
    fn extensions(&self) -> &'static [&'static str];

    /// Tree-sitter grammar used to parse source files for this language.
    fn grammar(&self) -> tree_sitter::Language;

    /// Optional Tree-sitter syntax-highlighting query for this language.
    fn highlight_query(&self) -> Option<&'static str> {
        None
    }

    /// Further highlight queries compiled separately and merged with [`highlight_query`](Self::highlight_query).
    ///
    /// A query that fails to compile against [`grammar`](Self::grammar) is
    /// skipped, so one incompatible overlay cannot blank the file.
    fn extra_highlight_queries(&self) -> &'static [&'static str] {
        &[]
    }

    /// Second grammar for ranges inside the primary tree, such as Markdown inline.
    fn inline_highlight(&self) -> Option<InlineHighlight> {
        None
    }

    /// A definition introduced by this named node, or `None` to keep walking.
    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>>;

    /// Classifies an identifier node as a field or method name occurrence, if applicable.
    fn name_use(&self, _node: Node<'_>) -> Option<NameUse> {
        None
    }

    /// Returns whether a binding identifier (such as `self` or `cls`) should be ignored.
    fn ignored_binding(&self, _name: &str) -> bool {
        false
    }

    /// Returns an unparenthesized single parameter node directly attached to a function node.
    fn sole_parameter<'a>(&self, _node: Node<'a>) -> Option<Node<'a>> {
        None
    }

    /// Returns whether a Tree-sitter node kind represents an identifier token.
    fn is_ident(&self, kind: &str) -> bool {
        syntax::is_ident(kind)
    }

    /// Documentation comments attached to this function by the grammar.
    fn function_docs<'a>(&self, _function: Node<'a>) -> Vec<Node<'a>> {
        Vec::new()
    }

    /// Whether an error wrapper can contain independent functions or namespaces.
    fn recover_definitions(&self, _error: Node<'_>) -> bool {
        false
    }

    /// Returns whether a Tree-sitter node kind opens a lexical block scope.
    fn is_block(&self, kind: &str) -> bool {
        syntax::is_block(kind)
    }

    /// Returns whether a Tree-sitter node kind represents a direct call expression.
    fn is_call_node(&self, kind: &str) -> bool {
        syntax::is_call_node(kind)
    }

    /// Whether this identifier invokes a function without a call expression.
    fn is_implicit_call(&self, _node: Node<'_>, _name: &str) -> bool {
        false
    }

    /// The callee expression of a call node.
    ///
    /// The default is the `function` or `name` field. A grammar that stores the
    /// callee as a positional child overrides this.
    fn call_callee<'a>(&self, call: Node<'a>) -> Option<Node<'a>> {
        call.child_by_field_name("function")
            .or_else(|| call.child_by_field_name("name"))
    }

    /// Returns whether a Tree-sitter node kind represents a qualified path expression.
    fn is_path_node(&self, kind: &str) -> bool {
        syntax::is_path_node(kind)
    }

    /// Returns whether a Tree-sitter node kind represents an import declaration.
    fn is_import_node(&self, kind: &str) -> bool {
        syntax::is_import_node(kind)
    }

    /// Returns whether walking ancestors for an import context should stop at `kind`.
    fn stops_import_search(&self, kind: &str) -> bool {
        kind == "export_statement"
    }

    /// Recognize assignment targets wrapped in grammar-specific nodes.
    fn is_assignment_target(&self, _node: Node<'_>) -> bool {
        false
    }

    /// Refine local targets after the complete declaration table is available.
    fn refine_sites(&self, _file: &mut crate::model::PackedFile, _root: Node<'_>, _src: &str) {}

    /// Returns whether a Tree-sitter node kind represents an assignment or mutation target.
    fn is_write_node(&self, kind: &str) -> bool {
        syntax::is_write_node(kind)
    }

    /// A store without a left-hand side, such as a context manager alias.
    fn is_binding_write(&self, _node: Node<'_>) -> bool {
        false
    }

    /// Returns whether a Tree-sitter node kind represents a type identifier token.
    fn is_type_ident(&self, kind: &str) -> bool {
        kind == "type_identifier"
    }

    /// Returns whether a Tree-sitter node kind represents a function-value expression.
    fn is_fn_value(&self, kind: &str) -> bool {
        syntax::is_fn_value(kind)
    }

    /// Qualifiers when `node` is a function passed as a value, not a call.
    ///
    /// `Some` with an empty path is a bare name (`map(foo)`, `filter(foo)`, a
    /// callback argument). `Some` with nodes is a qualified path
    /// (`module::func`); those nodes are the qualifiers, left to right, and
    /// do not include the function. `None` is any other occurrence.
    fn function_value<'a>(&self, _node: Node<'a>) -> Option<Vec<Node<'a>>> {
        None
    }

    /// Return a parseable expression list and the first unconsumed child index.
    /// Argument bytes must retain their offsets relative to the opening delimiter.
    fn macro_expressions(&self, _node: Node<'_>, _src: &str) -> Option<(String, u32)> {
        None
    }
}

pub(crate) use syntax::collapse;
pub(crate) use syntax::first_type_ident;

pub(crate) fn named_container(kind: u8, role: u8, node: Node<'_>) -> Option<Definition<'_>> {
    let name = node.child_by_field_name("name")?;
    Some(Definition::Container(Container {
        kind,
        role,
        name: SymbolName::Node(name),
        needs_body: false,
        allow_nobody: true,
        parent: Parent::Enclosing,
    }))
}

fn binding(kind: u8, role: u8, name: Node<'_>) -> Definition<'_> {
    Definition::Binding(Binding::Names {
        kind,
        role,
        names: vec![name],
        scope_is_node: false,
    })
}

pub(crate) fn unnamed_function<'a>(role: u8) -> Definition<'a> {
    Definition::Container(Container {
        kind: crate::model::KIND_FN,
        role,
        name: SymbolName::Unnamed,
        needs_body: false,
        allow_nobody: true,
        parent: Parent::Enclosing,
    })
}

/// Returns the static registry of all built-in language modules.
pub fn languages() -> &'static [&'static dyn Language] {
    static ALL: [&dyn Language; 13] = [
        &rust::LANGUAGE,
        &python::LANGUAGE,
        &script::JAVASCRIPT,
        &script::TYPESCRIPT,
        &script::TSX,
        &go::LANGUAGE,
        &java::LANGUAGE,
        &c::LANGUAGE,
        &cpp::LANGUAGE,
        &csharp::LANGUAGE,
        &kotlin::LANGUAGE,
        &ruby::LANGUAGE,
        &swift::LANGUAGE,
    ];
    &ALL
}

/// Pick a registered module by file extension. The caller does not match on
/// the language name.
pub fn select<'a>(registered: &[&'a dyn Language], path: &Path) -> Option<&'a dyn Language> {
    let ext = path.extension().and_then(|ext| ext.to_str())?;
    registered
        .iter()
        .copied()
        .find(|lang| lang.extensions().contains(&ext))
}

/// Selects a built-in language module matching `path`'s extension.
///
/// Highlight-only formats (Markdown, YAML, JSON, TOML, and other config
/// files) are not returned. Use [`for_highlight`] to color those files.
pub fn for_path(path: &Path) -> Option<&'static dyn Language> {
    select(languages(), path)
}

/// Language used to color `path`.
///
/// Programming languages come from [`for_path`]. Markdown and config files
/// come from the highlight-only registry and are not symbol-indexed.
pub fn for_highlight(path: &Path) -> Option<&'static dyn Language> {
    let lang = for_path(path).or_else(|| markup::for_path(path))?;
    if lang.highlight_query().is_some()
        || !lang.extra_highlight_queries().is_empty()
        || lang.inline_highlight().is_some()
    {
        Some(lang)
    } else {
        None
    }
}

/// True when `path` is colored and is not a programming language.
///
/// A key in `Cargo.lock` can share a display name with a function. That
/// occurrence is not a call, a reference, or a jump.
pub fn is_highlight_only(path: &Path) -> bool {
    for_path(path).is_none() && markup::for_path(path).is_some()
}

/// A second grammar applied to ranges of named nodes in the primary tree.
#[derive(Debug)]
pub struct InlineHighlight {
    /// Grammar for the included ranges.
    pub grammar: tree_sitter::Language,
    /// Highlight query compiled against [`Self::grammar`].
    pub query: &'static str,
    /// Named nodes in the primary tree whose ranges are reparsed.
    pub content_kinds: &'static [&'static str],
}

/// Looks up a built-in language module by its stable identifier.
pub fn by_id(id: &str) -> Option<&'static dyn Language> {
    languages().iter().copied().find(|lang| lang.id() == id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use tree_sitter::Parser;

    use super::Language;
    use super::select;
    use crate::extract::extract_with;
    use crate::model::KIND_FIELD;
    use crate::model::KIND_FN;
    use crate::model::KIND_VAR;
    use crate::model::REF_CALL;
    use crate::model::ResolvedId;
    use crate::model::address;
    use crate::model::idx;
    use crate::model::resolve_kept;

    fn model_of(lang: &dyn Language, src: &str) -> crate::model::PackedFile {
        let mut parser = Parser::new();
        parser.set_language(&lang.grammar()).expect("grammar");
        extract_with(&mut parser, lang, src).expect("extract").file
    }

    fn addresses_named(file: &crate::model::PackedFile, name: &str) -> Vec<String> {
        file.symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| file.strings[idx(symbol.name)] == name)
            .map(|(index, _)| address(file, u32::try_from(index).unwrap_or(crate::model::NONE)))
            .collect()
    }

    fn assert_rust_module_bindings(rust_lang: &dyn Language) {
        let rust_file = model_of(
            rust_lang,
            "\
mod a {
    fn foo() {}
    fn bar() { foo(); }
}
mod b {
    fn foo() {}
}
fn parse(src: &str) {
    let name = \"x\";
    fn inner() {
        let name = \"y\";
    }
}
",
        );
        let foo = addresses_named(&rust_file, "foo");
        assert_eq!(foo.len(), 2, "{foo:?}");
        assert_ne!(foo[0], foo[1]);
        let local_addrs = addresses_named(&rust_file, "name");
        assert_eq!(local_addrs.len(), 2, "{local_addrs:?}");
        assert_ne!(local_addrs[0], local_addrs[1]);
        assert!(local_addrs.iter().any(|addr| addr.contains("/fn:inner@")));
        assert!(local_addrs.iter().any(|addr| !addr.contains("/fn:inner@")));
        let call = rust_file
            .sites
            .iter()
            .find(|site| site.ref_kind == REF_CALL && rust_file.strings[idx(site.name)] == "foo")
            .expect("call");
        let resolved = resolve_kept(&rust_file, call.name, call.start, |symbol| {
            symbol.kind == KIND_FN
        });
        let ResolvedId::Unique(id) = resolved else {
            panic!("module foo should be the foo in scope, {foo:?}");
        };
        let target = address(&rust_file, id);
        assert!(
            target.contains("/mod:a@"),
            "flat name match would not keep the module, {target}"
        );
    }

    fn assert_java_overloads(java_lang: &dyn Language) {
        let java_file = model_of(
            java_lang,
            "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
",
        );
        let puts = addresses_named(&java_file, "put");
        assert_eq!(puts.len(), 2, "{puts:?}");
        assert_ne!(puts[0], puts[1]);
        assert!(
            java_file
                .symbols
                .iter()
                .filter(|symbol| java_file.strings[idx(symbol.name)] == "put")
                .all(|symbol| symbol.kind == KIND_FN)
        );
        let java_call = java_file
            .sites
            .iter()
            .find(|site| site.ref_kind == REF_CALL && java_file.strings[idx(site.name)] == "put")
            .expect("put call");
        let overloads = resolve_kept(&java_file, java_call.name, java_call.start, |symbol| {
            symbol.kind == KIND_FN
        });
        assert!(
            matches!(overloads, ResolvedId::Candidates(ref ids) if ids.len() == 2),
            "one name must not collapse two overloads, {overloads:?}"
        );
    }

    fn assert_python_and_go_bindings() {
        let python = select(super::languages(), Path::new("box.py")).expect("python");
        let python_file = model_of(
            python,
            "\
name = 0
class Box:
    name = 1
    def read(self):
        name = 2
        return name
",
        );
        let matched: Vec<_> = python_file
            .symbols
            .iter()
            .filter(|symbol| python_file.strings[idx(symbol.name)] == "name")
            .collect();
        assert!(
            matched.iter().any(|symbol| symbol.kind == KIND_FIELD),
            "a class assignment is a field, {matched:?}"
        );
        assert!(
            matched.iter().any(|symbol| symbol.kind == KIND_VAR),
            "a method assignment stays a variable, {matched:?}"
        );
        let addrs = addresses_named(&python_file, "name");
        assert_eq!(addrs.len(), matched.len());
        assert_eq!(addrs.iter().collect::<HashSet<_>>().len(), addrs.len());
        assert!(
            addrs.iter().any(|addr| addr.contains("/fn:read@")),
            "{addrs:?}"
        );

        let go = select(super::languages(), Path::new("main.go")).expect("go");
        let go_file = model_of(
            go,
            "\
package main
func ping() {}
type Server struct{}
func (s Server) ping() {}
",
        );
        let pings = addresses_named(&go_file, "ping");
        assert_eq!(pings.len(), 2, "{pings:?}");
        assert_ne!(pings[0], pings[1]);
        assert!(
            pings.iter().any(|addr| addr.contains("Server@")),
            "the method binds to the receiver type, {pings:?}"
        );
        assert!(pings.iter().any(|addr| !addr.contains("Server@")));
    }

    #[test]
    fn registered_modules_keep_each_languages_bindings_apart() {
        let registered: [&dyn Language; 2] = [&super::rust::LANGUAGE, &super::java::LANGUAGE];
        assert!(select(&registered, Path::new("notes.txt")).is_none());
        let only_rust: [&dyn Language; 1] = [&super::rust::LANGUAGE];
        assert!(select(&only_rust, Path::new("Box.java")).is_none());

        let rust_lang = select(&registered, Path::new("src/main.rs")).expect("rust module");
        let java_lang = select(&registered, Path::new("Box.java")).expect("java module");
        assert_rust_module_bindings(rust_lang);
        assert_java_overloads(java_lang);
        assert_python_and_go_bindings();
    }
}
