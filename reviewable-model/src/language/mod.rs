//! One module per language, plus registration.
//!
//! The walker, the cache, addresses, and navigation call [`Language`]. They do
//! not match on a language name. A new language is a module that implements
//! this trait and an entry in [`languages`].

mod c;
mod go;
mod java;
mod python;
mod rust;
mod script;
mod syntax;

use std::path::Path;

use tree_sitter::Node;

use crate::model::PackedSym;

pub use c::LANGUAGE as C;
pub use go::LANGUAGE as GO;
pub use java::LANGUAGE as JAVA;
pub use python::LANGUAGE as PYTHON;
pub use rust::LANGUAGE as RUST;

/// What a language module contributes for one syntax node.
pub enum Definition<'a> {
    Container(Container<'a>),
    Binding(Binding<'a>),
}

pub struct Container<'a> {
    pub kind: u8,
    pub role: u8,
    pub name: SymbolName<'a>,
    pub needs_body: bool,
    pub allow_nobody: bool,
    pub parent: Parent<'a>,
}

pub enum SymbolName<'a> {
    /// The identifier node, or a node that contains it.
    Node(Node<'a>),
    /// A definition the grammar leaves unnamed. The address name is `_`.
    Unnamed,
    /// A display name that is not the identifier text (`Trait for Type`).
    /// `at` is the byte the address records.
    Label { text: String, at: Node<'a> },
}

pub enum Parent<'a> {
    Enclosing,
    /// Parent is the type named by this identifier, filled after the walk.
    /// `None` leaves the symbol without an enclosing parent.
    Receiver(Option<Node<'a>>),
}

pub enum Binding<'a> {
    Names {
        kind: u8,
        role: u8,
        names: Vec<Node<'a>>,
        /// Scope ends at this node (a `for` or `range`) rather than the block.
        scope_is_node: bool,
    },
    Field {
        name: Node<'a>,
        parent: u32,
    },
    Declarators {
        kind: u8,
        role: u8,
        items: Vec<Declarator<'a>>,
    },
}

pub enum Declarator<'a> {
    Names {
        node: Node<'a>,
        names: Vec<Node<'a>>,
        scope_end: u32,
    },
    Function {
        name: Node<'a>,
        value: Node<'a>,
    },
}

/// How a name occurrence is used. The grammar decides this, not the spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameUse {
    Field,
    Method,
}

/// Facts the walker has already established when a language classifies a node.
pub struct Scope<'a> {
    pub src: &'a str,
    pub stack: &'a [u8],
    pub container: u32,
    pub container_kind: Option<u8>,
    pub scope_end: u32,
    pub symbols: &'a [PackedSym],
}

impl Scope<'_> {
    pub fn enclosing(&self, kind: u8) -> Option<u32> {
        let mut cur = self.container;
        for _ in 0..64 {
            if cur == crate::model::NONE {
                return None;
            }
            let symbol = self.symbols.get(cur as usize)?;
            if symbol.kind == kind {
                return Some(cur);
            }
            cur = symbol.parent;
        }
        None
    }

    pub fn in_function(&self) -> bool {
        self.stack.last().copied() == Some(crate::model::KIND_FN)
    }
}

/// Source bytes in, symbols and references out.
///
/// A new language implements [`id`](Language::id), [`extensions`](Language::extensions),
/// [`grammar`](Language::grammar), and [`define`](Language::define). The other
/// methods have defaults for the node names the shipped grammars share.
/// Override them when a grammar differs: highlight query, field versus method
/// uses, ignored binding names, a bare parameter, and the syntax predicates.
pub trait Language: Send + Sync {
    fn id(&self) -> &'static str;

    fn extensions(&self) -> &'static [&'static str];

    fn grammar(&self) -> tree_sitter::Language;

    fn highlight_query(&self) -> Option<&'static str> {
        None
    }

    /// A definition introduced by this named node, or `None` to keep walking.
    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>>;

    fn name_use(&self, _node: Node<'_>) -> Option<NameUse> {
        None
    }

    fn ignored_binding(&self, _name: &str) -> bool {
        false
    }

    fn sole_parameter<'a>(&self, _node: Node<'a>) -> Option<Node<'a>> {
        None
    }

    fn is_ident(&self, kind: &str) -> bool {
        syntax::is_ident(kind)
    }

    fn is_block(&self, kind: &str) -> bool {
        syntax::is_block(kind)
    }

    fn is_call_node(&self, kind: &str) -> bool {
        syntax::is_call_node(kind)
    }

    fn is_path_node(&self, kind: &str) -> bool {
        syntax::is_path_node(kind)
    }

    fn is_import_node(&self, kind: &str) -> bool {
        syntax::is_import_node(kind)
    }

    fn stops_import_search(&self, kind: &str) -> bool {
        kind == "export_statement"
    }

    fn is_write_node(&self, kind: &str) -> bool {
        syntax::is_write_node(kind)
    }

    fn is_type_ident(&self, kind: &str) -> bool {
        kind == "type_identifier"
    }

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
}

pub(crate) use syntax::collapse;
pub(crate) use syntax::first_type_ident;

pub(crate) fn named_container<'a>(kind: u8, role: u8, node: Node<'a>) -> Option<Definition<'a>> {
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

pub fn languages() -> &'static [&'static dyn Language] {
    static ALL: [&dyn Language; 8] = [
        &rust::LANGUAGE,
        &python::LANGUAGE,
        &script::JAVASCRIPT,
        &script::TYPESCRIPT,
        &script::TSX,
        &go::LANGUAGE,
        &java::LANGUAGE,
        &c::LANGUAGE,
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

pub fn for_path(path: &Path) -> Option<&'static dyn Language> {
    select(languages(), path)
}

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
            .filter(|(_, symbol)| file.strings[symbol.name as usize] == name)
            .map(|(index, _)| address(file, u32::try_from(index).unwrap_or(crate::model::NONE)))
            .collect()
    }

    #[test]
    fn registered_modules_keep_each_languages_bindings_apart() {
        let registered: [&dyn Language; 2] = [&super::rust::LANGUAGE, &super::java::LANGUAGE];
        assert!(select(&registered, Path::new("Box.java")).is_some());
        assert!(select(&registered, Path::new("notes.txt")).is_none());
        let only_rust: [&dyn Language; 1] = [&super::rust::LANGUAGE];
        assert!(select(&only_rust, Path::new("Box.java")).is_none());

        let rust_lang = select(&registered, Path::new("src/main.rs")).expect("rust module");
        let java_lang = select(&registered, Path::new("Box.java")).expect("java module");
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
        let names = addresses_named(&rust_file, "name");
        assert_eq!(names.len(), 2, "{names:?}");
        assert_ne!(names[0], names[1]);
        assert!(names.iter().any(|addr| addr.contains("/fn:inner@")));
        assert!(names.iter().any(|addr| !addr.contains("/fn:inner@")));
        let call = rust_file
            .sites
            .iter()
            .find(|site| {
                site.ref_kind == REF_CALL && rust_file.strings[site.name as usize] == "foo"
            })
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
                .filter(|symbol| java_file.strings[symbol.name as usize] == "put")
                .all(|symbol| symbol.kind == KIND_FN)
        );
        let java_call = java_file
            .sites
            .iter()
            .find(|site| {
                site.ref_kind == REF_CALL && java_file.strings[site.name as usize] == "put"
            })
            .expect("put call");
        let overloads = resolve_kept(&java_file, java_call.name, java_call.start, |symbol| {
            symbol.kind == KIND_FN
        });
        assert!(
            matches!(overloads, ResolvedId::Candidates(ref ids) if ids.len() == 2),
            "one name must not collapse two overloads, {overloads:?}"
        );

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
        let named: Vec<_> = python_file
            .symbols
            .iter()
            .filter(|symbol| python_file.strings[symbol.name as usize] == "name")
            .collect();
        assert!(
            named.iter().any(|symbol| symbol.kind == KIND_FIELD),
            "a class assignment is a field, {named:?}"
        );
        assert!(
            named.iter().any(|symbol| symbol.kind == KIND_VAR),
            "a method assignment stays a variable, {named:?}"
        );
        let addrs = addresses_named(&python_file, "name");
        assert_eq!(addrs.len(), named.len());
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
}
