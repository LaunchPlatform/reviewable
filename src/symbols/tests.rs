use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use reviewable_model::MAX_FILE_BYTES;

use crate::test_support::TempDir;

use super::NameRole;
use super::call_sites::mentions_call;
use super::index_repo;
use super::index_repo_cached;

fn temp_dir() -> TempDir {
    TempDir::new("sym")
}

#[test]
fn extended_grammars_resolve_calls_parameters_and_locals() {
    for (path, grammar, source) in [
        (
            "box.c",
            "c",
            "int ping(int arg) { int saved = arg; return saved; }\nint run(void) { return ping(1); }",
        ),
        (
            "box.cpp",
            "cpp",
            "class Box { public:\nint ping(int arg) { int saved = arg; return saved; }\nint run() { return ping(1); }\n};",
        ),
        (
            "Box.cs",
            "csharp",
            "class Box {\nint ping(int arg) { int saved = arg; return saved; }\nint run() { return ping(1); }\n}",
        ),
        (
            "Box.kt",
            "kotlin",
            "class Box {\nfun ping(arg: Int): Int { val saved = arg; return saved }\nfun run(): Int = ping(1)\n}",
        ),
        (
            "box.rb",
            "ruby",
            "class Box\n  def ping(arg)\n    saved = arg\n    saved\n  end\n  def run\n    ping(1)\n  end\nend\n",
        ),
    ] {
        let dir = TempDir::with_files("extra-grammar", &[(path, source)]);
        let lang = reviewable_model::for_path(std::path::Path::new(path)).expect(path);
        assert_eq!(lang.id(), grammar);
        let index = index_repo_cached(&dir, None);
        for name in ["arg", "saved", "ping"] {
            let offset = source.rfind(name).unwrap();
            let prefix = &source[..offset];
            let line = u32::try_from(prefix.matches('\n').count() + 1).unwrap();
            let col = u32::try_from(prefix.rsplit('\n').next().unwrap().len()).unwrap();
            let hit = index
                .resolve_at_byte(name, path, line, col)
                .unwrap_or_else(|| panic!("{path} {name}"));
            assert!(hit.unique, "{path} {name}");
            let decl = index
                .symbols
                .iter()
                .find(|s| s.name == name && s.path == path)
                .unwrap();
            assert_eq!(hit.best.address, decl.address);
            let refs = index.references_for_address(&decl.address).unwrap();
            assert_eq!(refs.sites.len(), 1, "{path} {name}");
            assert_eq!(refs.sites[0].line, line);
        }
        let run = symbol(&index, "run", path);
        let ping = symbol(&index, "ping", path);
        assert!(
            index
                .call_path_for(&ping.address)
                .chains
                .iter()
                .any(|chain| chain_has(chain, run)),
            "{path}"
        );
        let colors = crate::highlight::highlight_source(path, source).expect(path);
        assert!(colors.lines.iter().any(|line| !line.is_empty()), "{path}");
    }
}

#[test]
fn ruby_occurrences_follow_parsed_names_after_a_media_wildcard() {
    let path = "request.rb";
    let src = r##"WILDCARD = '*/*'
def accept(item)
  check(item)
  # item
  'item'
  "#{item}"
end

def check(value)
  value
end
"##;
    let dir = TempDir::with_files("ruby-occurrences", &[(path, src)]);
    let index = index_repo_cached(&dir, None);
    for (name, line, col, expected) in [
        ("item", 3, 8, &[2, 3, 6][..]),
        ("item", 6, 5, &[2, 3, 6]),
        ("check", 3, 2, &[3, 9]),
    ] {
        let marks = index.occurrence_marks(path, line, col, name);
        let lines: Vec<_> = marks.iter().map(|mark| mark.line).collect();
        assert_eq!(lines, expected, "{name} at {line}");
        assert!(matches!(
            index.references_at(name, path, Some(line), Some(col), NameRole::Value),
            super::ReferenceLookup::Ready(_)
        ));
    }
    for (line, col) in [(4, 4), (5, 3)] {
        assert_eq!(index.occurrence_marks(path, line, col, "item"), Vec::new());
        assert!(matches!(
            index.references_at("item", path, Some(line), Some(col), NameRole::Value),
            super::ReferenceLookup::Missing
        ));
    }
}

#[test]
fn extended_grammars_reject_unknown_receivers() {
    for (path, source) in [
        ("box.cpp", "void ping() {}\nvoid run() { other.ping(); }"),
        (
            "Box.cs",
            "class Box { void ping() {}\nvoid run() { other.ping(); } }",
        ),
        (
            "Box.cs",
            "class Box { void ping() {}\nvoid run() { other?.ping(); } }",
        ),
        ("Box.kt", "fun ping() {}\nfun run() { other.ping() }"),
        ("box.rb", "def ping()\nend\ndef run()\n  other.ping()\nend"),
    ] {
        let dir = TempDir::with_files("extra-receiver", &[(path, source)]);
        let index = index_repo_cached(&dir, None);
        let row = source.lines().find(|row| row.contains("other")).unwrap();
        assert!(
            index
                .resolve_at_byte("ping", path, line_of(source, row), field_col(row, "ping"))
                .is_none(),
            "{path}"
        );
        let decl = symbol(&index, "ping", path);
        assert!(
            index
                .references_for_address(&decl.address)
                .unwrap()
                .sites
                .is_empty(),
            "{path}"
        );
    }
}

#[test]
fn call_mentions_are_textual() {
    assert!(mentions_call("target();", "target"));
    assert!(mentions_call("foo.target();", "target"));
    assert!(mentions_call("target\n(\n", "target"));
    assert!(mentions_call("self.poll_highlight(ctx);", "poll_highlight"));
    assert!(mentions_call("Type::show_diff(ui);", "show_diff"));
    assert!(mentions_call("foo.show_diff(ui);", "show_diff"));
    assert!(!mentions_call("target_name();", "target"));
    assert!(!mentions_call("my_target();", "target"));
    assert!(!mentions_call("Target();", "target"));
    assert!(!mentions_call("let target = 1;", "target"));
    assert!(!mentions_call(
        "self.poll_highlight_wait = None;",
        "poll_highlight"
    ));
}

#[test]
fn edge_sites_are_calls_in_source_order_not_the_definition() {
    let temp = temp_dir();
    fs::write(
        temp.join("ui.rs"),
        "\
struct Type;
impl Type {
    fn show_cursor() {}
    fn caller() {
        self.show_cursor(1);
        Type::show_cursor(2);
    }
}
",
    )
    .unwrap();
    let index = index_repo(&temp);
    let caller = index
        .symbols
        .iter()
        .find(|symbol| symbol.name == "caller")
        .unwrap();
    let definition = index
        .symbols
        .iter()
        .find(|symbol| symbol.name == "show_cursor")
        .unwrap();
    let from = format!("{}:{}:caller", caller.path, caller.start_line);
    let to = format!("{}:{}:show_cursor", definition.path, definition.start_line);
    let sites = super::sites_for_edge(&index, &from, &to);
    assert_eq!(
        sites
            .iter()
            .map(|site| site.text.as_str())
            .collect::<Vec<_>>(),
        vec!["self.show_cursor(", "Type::show_cursor("]
    );
    assert!(sites.iter().all(|site| site.line != definition.start_line));
    assert!(sites.iter().all(|site| site.path == caller.path));
}

// The diagram must warn when the second hop hides a path, even with one direct
// caller. Exactly three eligible grandparents still fit.
#[test]
fn call_path_reports_omitted_grandcallers() {
    let temp = temp_dir();
    let src = "
fn leaf() {}
fn middle() { leaf(); middle(); }
fn a() { middle(); }
fn b() { middle(); }
fn c() { middle(); }";
    temp.write("lib.rs", src);
    let complete = index_repo(&temp).textual_call_path("leaf");
    assert_eq!(complete.chains.len(), 3);
    assert!(!complete.truncated);
    temp.write("lib.rs", &format!("{src}\nfn d() {{ middle(); }}"));
    let partial = index_repo(&temp).textual_call_path("leaf");
    assert_eq!(partial.chains.len(), 3);
    assert!(partial.truncated);
}

#[test]
fn method_and_qualified_calls_are_callers() {
    let temp = temp_dir();
    fs::write(
        temp.join("ui.rs"),
        "\
struct Painter;
impl Painter {
    fn poll_highlight(&mut self) {}
    fn logic(&mut self) {
        self.poll_highlight(ctx);
    }
}
struct Type;
impl Type {
    fn show_diff() {}
}
fn typed() {
    Type::show_diff(ui);
}
fn field() {
    foo.show_diff(ui);
}
fn show_diff() {}
fn lonely() {}
",
    )
    .unwrap();
    let index = index_repo(&temp);
    let poll = symbol(&index, "poll_highlight", "ui.rs");
    let logic = symbol(&index, "logic", "ui.rs");
    let path = index.call_path_for(&poll.address);
    assert!(
        path.chains
            .iter()
            .any(|chain| { chain_has(chain, logic) && chain_ends(chain, poll) })
    );
    let method = index
        .symbols
        .iter()
        .find(|item| {
            item.name == "show_diff" && item.path == "ui.rs" && item.address.contains("/impl:Type@")
        })
        .expect("Type::show_diff");
    let free = index
        .symbols
        .iter()
        .find(|item| {
            item.name == "show_diff"
                && item.path == "ui.rs"
                && item.kind == "function"
                && !item.address.contains("/impl:")
        })
        .expect("free show_diff");
    assert_ne!(method.address, free.address);
    let typed = symbol(&index, "typed", "ui.rs");
    let field = symbol(&index, "field", "ui.rs");
    let show = index.call_path_for(&method.address);
    assert!(
        show.chains
            .iter()
            .any(|chain| chain_has(chain, typed) && chain_ends(chain, method)),
        "Type::show_diff resolves to the method, got {show:?}"
    );
    assert!(
        show.chains
            .iter()
            .all(|chain| !chain_has(chain, field) && !chain_ends(chain, free)),
        "foo.show_diff is an unknown receiver and is not the free function, got {show:?}"
    );
    let free_path = index.call_path_for(&free.address);
    assert!(
        free_path
            .chains
            .iter()
            .all(|chain| !chain_has(chain, field) && !chain_has(chain, typed)),
        "the free function does not take the method's callers, got {free_path:?}"
    );
    assert!(index.textual_call_path("lonely").chains.is_empty());
}

#[test]
fn self_call_in_another_impl_of_the_same_type_resolves_to_that_method() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src")).unwrap();
    let source = "\
struct ReviewApp;
impl super::ReviewApp {
    fn poll_index(&mut self) {}
    fn poll_highlight(&mut self) {}
}
impl eframe::App for super::ReviewApp {
    fn logic(&mut self) {
        self.poll_index(ctx);
        self.poll_highlight(ctx);
    }
}
fn show() {}
fn foreign() {
    something.show();
}
";
    fs::write(temp.join("src/app.rs"), source).unwrap();
    let index = index_repo(&temp);
    let path = "src/app.rs";
    let poll = symbol(&index, "poll_index", path);
    let highlight = symbol(&index, "poll_highlight", path);
    let free = symbol(&index, "show", path);
    let call = "        self.poll_index(ctx);";
    let call_line = line_of(source, call);
    let resolved = index
        .resolve_at_byte("poll_index", path, call_line, field_col(call, "poll_index"))
        .expect("self.poll_index( in this impl resolves");
    assert!(resolved.unique);
    assert_eq!(resolved.best.address, poll.address);
    assert_eq!(resolved.best.start_line, poll.start_line);
    let other = "        self.poll_highlight(ctx);";
    let other_hit = index
        .resolve_at_byte(
            "poll_highlight",
            path,
            line_of(source, other),
            field_col(other, "poll_highlight"),
        )
        .expect("self.poll_highlight( resolves to that method");
    assert!(other_hit.unique);
    assert_eq!(other_hit.best.address, highlight.address);
    let show_line_text = "    something.show();";
    let show_hit = index.resolve_at_byte(
        "show",
        path,
        line_of(source, show_line_text),
        field_col(show_line_text, "show"),
    );
    let bound = show_hit
        .filter(|hit| hit.unique)
        .map(|hit| hit.best.address.clone());
    assert!(
        bound.is_none(),
        "something.show() must not bind to the free function {}, got {bound:?}",
        free.address
    );
}

#[test]
fn self_call_resolves_to_a_method_in_another_file_that_names_the_type_by_another_path() {
    let commands = "\
impl crate::ui::ReviewApp {
    pub(in crate::ui) fn apply(&mut self) {
        self.navigate(true);
        other.navigate(true);
        self.close_tab(0);
    }
}
";
    let frame = "\
impl<'a> eframe::App for &'a mut crate::ui::ReviewApp {
    fn ui(&mut self) {
        self.navigate(false);
    }
}
";
    let temp = TempDir::with_files(
        "sym-paths",
        &[
            (
                "src/ui/mod.rs",
                "pub struct ReviewApp;\nmod app;\nmod tabs;\n",
            ),
            (
                "src/ui/tabs.rs",
                "\
impl super::ReviewApp {
    pub(super) fn navigate(&mut self, new_tab: bool) {}
    pub(super) fn close_tab(&mut self, index: usize) {}
}
",
            ),
            ("src/ui/app/commands.rs", commands),
            ("src/ui/app/frame.rs", frame),
            (
                "src/legacy.rs",
                "\
pub struct ReviewApp;
impl ReviewApp {
    fn close_tab(&mut self, index: usize) {}
}
",
            ),
        ],
    );
    let index = index_repo(&temp);
    let navigate = symbol(&index, "navigate", "src/ui/tabs.rs");
    let at = |path: &str, source: &str, line: &str, name: &str| {
        index.resolve_at_byte(name, path, line_of(source, line), field_col(line, name))
    };

    let hit = at(
        "src/ui/app/commands.rs",
        commands,
        "        self.navigate(true);",
        "navigate",
    )
    .expect("self.navigate( resolves into tabs.rs");
    assert!(hit.unique);
    assert_eq!(hit.best.address, navigate.address);
    assert_eq!(hit.best.start_line, navigate.start_line);

    let hit = at(
        "src/ui/app/frame.rs",
        frame,
        "        self.navigate(false);",
        "navigate",
    )
    .expect("a trait impl on a reference to the type resolves too");
    assert!(hit.unique);
    assert_eq!(hit.best.address, navigate.address);

    let unknown = at(
        "src/ui/app/commands.rs",
        commands,
        "        other.navigate(true);",
        "navigate",
    );
    assert!(unknown.is_none_or(|hit| !hit.unique));

    // Two types named ReviewApp both define close_tab. Which one is meant is
    // not known from the name, so the call does not jump.
    let tied = at(
        "src/ui/app/commands.rs",
        commands,
        "        self.close_tab(0);",
        "close_tab",
    );
    assert!(tied.is_none_or(|hit| !hit.unique));
}

#[test]
fn method_call_past_the_stored_body_in_another_module_is_a_caller() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src/ui")).unwrap();
    fs::write(
        temp.join("src/engine.rs"),
        "\
struct Session;
impl Session {
    fn apply(&mut self) {}
}
fn lonely() {}
",
    )
    .unwrap();
    let mut panel = String::from(
        "\
struct Session;
impl Session {
    fn paint(&mut self) {
",
    );
    let pad = "        // keep this method call outside the stored body prefix\n";
    while panel.len() < 12_000 {
        panel.push_str(pad);
    }
    panel.push_str(
        "\
        self.apply();
    }
}
",
    );
    assert!(
        !panel[..8 * 1024].contains("self.apply("),
        "the fixture must place the call past the stored body prefix"
    );
    fs::write(temp.join("src/ui/panel.rs"), panel).unwrap();
    let index = index_repo_cached(&temp, None);
    let apply = symbol(&index, "apply", "src/engine.rs");
    let paint = symbol(&index, "paint", "src/ui/panel.rs");
    let path = index.textual_call_path("apply");
    assert!(
        path.chains.iter().any(|chain| {
            chain.iter().any(|site| {
                site.name == "paint"
                    && site.path == "src/ui/panel.rs"
                    && site.line == paint.start_line
                    && site.address == paint.address
            }) && chain.last().is_some_and(|site| {
                site.name == "apply"
                    && site.path == "src/engine.rs"
                    && site.line == apply.start_line
                    && site.address == apply.address
            })
        }),
        "paint should call engine apply, got {path:?}"
    );
    let sites = super::sites_for_edge(&index, &paint.address, &apply.address);
    assert!(
        sites.iter().any(|site| {
            site.text == "self.apply("
                && site.path == "src/ui/panel.rs"
                && site.callee == "apply"
                && site
                    .address
                    .starts_with("reviewable://worktree/src/ui/panel.rs#ref@b")
        }),
        "the method call itself should be the edge, got {sites:?}"
    );
    assert!(
        index.textual_call_path("lonely").chains.is_empty(),
        "a function with no callers stays an empty list"
    );
}

#[test]
fn same_display_name_does_not_hide_or_steal_a_caller() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src/ui")).unwrap();
    fs::write(
        temp.join("src/engine.rs"),
        "\
struct Session;
impl Session {
    fn apply(&mut self) {}
    fn paint(&mut self) {
        self.apply();
    }
}
",
    )
    .unwrap();
    fs::write(
        temp.join("src/other.rs"),
        "\
fn apply() {}
fn noise() {
    apply();
}
",
    )
    .unwrap();
    let index = index_repo_cached(&temp, None);
    let engine = symbol(&index, "apply", "src/engine.rs");
    let other = symbol(&index, "apply", "src/other.rs");
    let paint = symbol(&index, "paint", "src/engine.rs");
    let noise = symbol(&index, "noise", "src/other.rs");
    assert_ne!(engine.address, other.address);
    let engine_path = index.call_path_for(&engine.address);
    let other_path = index.call_path_for(&other.address);
    assert_ne!(engine_path.address, other_path.address);
    assert!(
        engine_path
            .chains
            .iter()
            .any(|chain| chain_has(chain, paint) && chain_ends(chain, engine)),
        "paint's method call is a caller of the engine function, got {engine_path:?}"
    );
    assert!(
        other_path
            .chains
            .iter()
            .any(|chain| chain_has(chain, noise) && chain_ends(chain, other)),
        "noise stays a caller of the other function, got {other_path:?}"
    );
    assert!(
        engine_path
            .chains
            .iter()
            .all(|chain| !chain_has(chain, noise)),
        "noise is not a caller of the engine apply, got {engine_path:?}"
    );
    assert!(
        other_path
            .chains
            .iter()
            .all(|chain| !chain_has(chain, paint)),
        "paint is not a caller of the other apply, got {other_path:?}"
    );
    assert!(
        index.textual_call_path("apply").chains.is_empty(),
        "a name request must not mix the two functions into one graph"
    );
}

const VALUE_PASS_DIFF_RS: &str = "\
fn parse_unified(diff: &str) -> bool {
    let binary = diff.lines().any(git_binary_marker);
    let _mapped = diff.lines().map(normalize);
    let _kept = diff.lines().filter(keep_line);
    emit(on_binary);
    let _qualified = diff.lines().any(checks::marker);
    binary
}
fn direct(diff: &str) -> bool {
    git_binary_marker(diff)
}
fn git_binary_marker(line: &str) -> bool {
    false
}
fn normalize(line: &str) -> &str {
    line
}
fn keep_line(line: &str) -> bool {
    true
}
fn on_binary(line: &str) {}
fn emit(callback: fn(&str)) {}
mod checks {
    pub fn marker(line: &str) -> bool {
        false
    }
}
fn marker(line: &str) -> bool {
    true
}
fn shadowed() {
    let git_binary_marker = 1;
    let _ = items.any(git_binary_marker);
}
mod left {
    fn shared() {}
    fn parse() {
        list.any(shared);
    }
}
mod right {
    fn shared() {}
}
";

const VALUE_PASS_OTHER_RS: &str = "\
fn git_binary_marker(line: &str) -> bool {
    false
}
fn normalize(line: &str) -> &str {
    line
}
fn keep_line(line: &str) -> bool {
    false
}
fn on_binary(line: &str) {}
fn marker(line: &str) -> bool {
    false
}
fn shared() {}
fn elsewhere() {
    git_binary_marker(\"\");
}
";

fn assert_value_pass_callbacks(index: &super::SymbolIndex, parse: &super::Symbol) {
    for (name, label) in [
        ("normalize", "map"),
        ("keep_line", "filter"),
        ("on_binary", "callback"),
    ] {
        let target = function_named(index, name, "src/diff.rs", None);
        let other = function_named(index, name, "src/other.rs", None);
        assert_ne!(target.address, other.address);
        let path = index.call_path_for(&target.address);
        assert!(
            path.chains
                .iter()
                .any(|chain| chain_has(chain, parse) && chain_ends(chain, target)),
            "{label} should list parse_unified, got {path:?}"
        );
        assert!(
            path.chains.iter().all(|chain| !chain_ends(chain, other)),
            "{label} must not attach parse_unified to the other file, got {path:?}"
        );
        assert!(
            index
                .call_path_for(&other.address)
                .chains
                .iter()
                .all(|chain| !chain_has(chain, parse)),
            "{label} must not attach parse_unified to the other address"
        );
    }
}

fn assert_value_pass_scoped(index: &super::SymbolIndex, parse: &super::Symbol) {
    let checks = function_named(index, "marker", "src/diff.rs", Some("checks"));
    let root_marker = function_named(index, "marker", "src/diff.rs", None);
    let far_marker = function_named(index, "marker", "src/other.rs", None);
    assert_ne!(checks.address, root_marker.address);
    assert_ne!(checks.address, far_marker.address);
    let qualified = index.call_path_for(&checks.address);
    assert!(
        qualified
            .chains
            .iter()
            .any(|chain| chain_has(chain, parse) && chain_ends(chain, checks)),
        "checks::marker is the qualified value, got {qualified:?}"
    );
    assert!(
        index
            .call_path_for(&root_marker.address)
            .chains
            .iter()
            .all(|chain| !chain_has(chain, parse))
            && index
                .call_path_for(&far_marker.address)
                .chains
                .iter()
                .all(|chain| !chain_has(chain, parse)),
        "the qualified path does not attach to another marker, got {qualified:?}"
    );
    let left_parse = function_named(index, "parse", "src/diff.rs", Some("left"));
    let left_shared = function_named(index, "shared", "src/diff.rs", Some("left"));
    let right_shared = function_named(index, "shared", "src/diff.rs", Some("right"));
    let other_shared = function_named(index, "shared", "src/other.rs", None);
    assert_ne!(left_shared.address, right_shared.address);
    let shared = index.call_path_for(&left_shared.address);
    assert!(
        shared
            .chains
            .iter()
            .any(|chain| chain_has(chain, left_parse) && chain_ends(chain, left_shared)),
        "left::parse passes left::shared, got {shared:?}"
    );
    assert!(
        index
            .call_path_for(&right_shared.address)
            .chains
            .iter()
            .all(|chain| !chain_has(chain, left_parse))
            && index
                .call_path_for(&other_shared.address)
                .chains
                .iter()
                .all(|chain| !chain_has(chain, left_parse)),
        "left::parse does not attach to another shared, got {shared:?}"
    );
}

#[test]
fn jsx_component_callers_link_to_both_render_sites() {
    let dir = TempDir::with_files(
        "jsx-callers",
        &[
            (
                "MenuItemTextInput.tsx",
                "const MenuItemTextInput: React.FC = () => null; export default MenuItemTextInput;",
            ),
            (
                "Settings.tsx",
                r#"import MenuItemTextInput from "./MenuItemTextInput";
const Settings: React.FC = () => items.map(item => (
  <>
    <MenuItemTextInput />
    <MenuItemTextInput>Text</MenuItemTextInput>
  </>
));
function Preview(MenuItemTextInput: React.FC) {
  return <MenuItemTextInput />;
}"#,
            ),
        ],
    );
    let index = index_repo_cached(&dir, None);
    let caller = symbol(&index, "Settings", "Settings.tsx");
    let target = symbol(&index, "MenuItemTextInput", "MenuItemTextInput.tsx");
    let path = index.call_path_for(&target.address);
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, caller) && chain_ends(chain, target)),
        "{path:?}"
    );
    assert_eq!(
        path.chains.len(),
        1,
        "a parameter shadows the import: {path:?}"
    );
    let local = index
        .resolve_at_byte("MenuItemTextInput", "Settings.tsx", 9, 10)
        .expect("the tag still refers to the parameter");
    assert!(local.unique);
    assert_eq!(local.best.path, "Settings.tsx");
    assert_eq!(local.best.start_line, 8);
    let sites = super::sites_for_edge(&index, &caller.address, &target.address);
    assert_eq!(
        sites
            .iter()
            .map(|site| (site.line, site.start_col))
            .collect::<Vec<_>>(),
        [(4, 5), (5, 5)]
    );
}

#[test]
fn function_passed_by_value_lists_the_enclosing_caller() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(temp.join("src/diff.rs"), VALUE_PASS_DIFF_RS).unwrap();
    fs::write(temp.join("src/other.rs"), VALUE_PASS_OTHER_RS).unwrap();
    let index = index_repo_cached(&temp, None);
    let parse = function_named(&index, "parse_unified", "src/diff.rs", None);
    let direct = function_named(&index, "direct", "src/diff.rs", None);
    let shadowed = function_named(&index, "shadowed", "src/diff.rs", None);
    let marker = function_named(&index, "git_binary_marker", "src/diff.rs", None);
    let other_marker = function_named(&index, "git_binary_marker", "src/other.rs", None);
    let elsewhere = function_named(&index, "elsewhere", "src/other.rs", None);
    assert_ne!(marker.address, other_marker.address);
    assert!(
        index
            .textual_call_path("git_binary_marker")
            .chains
            .is_empty(),
        "two functions named git_binary_marker do not share one graph"
    );
    let path = index.call_path_for(&marker.address);
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, parse) && chain_ends(chain, marker)),
        "parse_unified passes git_binary_marker by value, got {path:?}"
    );
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, direct) && chain_ends(chain, marker)),
        "a direct call still lists its caller, got {path:?}"
    );
    assert!(
        path.chains.iter().all(|chain| {
            !chain_has(chain, elsewhere)
                && !chain_ends(chain, other_marker)
                && !chain_has(chain, shadowed)
        }),
        "a same-named function does not take the edge, got {path:?}"
    );
    let other_path = index.call_path_for(&other_marker.address);
    assert!(
        other_path
            .chains
            .iter()
            .any(|chain| chain_has(chain, elsewhere) && chain_ends(chain, other_marker)),
        "the other file's direct call stays on that file's function, got {other_path:?}"
    );
    assert!(
        other_path
            .chains
            .iter()
            .all(|chain| !chain_has(chain, parse) && !chain_has(chain, direct)),
        "the other git_binary_marker does not take this file's callers, got {other_path:?}"
    );
    let passed = super::sites_for_edge(&index, &parse.address, &marker.address);
    assert!(
        passed.iter().any(|site| {
            site.text == "git_binary_marker"
                && site.path == parse.path
                && site.callee == "git_binary_marker"
        }),
        "the value pass is the edge, got {passed:?}"
    );
    let called = super::sites_for_edge(&index, &direct.address, &marker.address);
    assert!(
        called
            .iter()
            .any(|site| site.text == "git_binary_marker(" && site.path == direct.path),
        "the direct call is still an edge, got {called:?}"
    );
    assert_value_pass_callbacks(&index, parse);
    assert_value_pass_scoped(&index, parse);
}

#[test]
fn value_pass_and_direct_call_keep_different_edge_kinds() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(
        temp.join("src/diff.rs"),
        "\
fn parse_unified(diff: &str) -> bool {
    diff.lines().any(git_binary_marker)
}
fn direct(diff: &str) -> bool {
    git_binary_marker(diff)
}
fn git_binary_marker(line: &str) -> bool {
    false
}
",
    )
    .unwrap();
    fs::write(
        temp.join("src/other.rs"),
        "\
fn git_binary_marker(line: &str) -> bool {
    false
}
fn elsewhere() {
    git_binary_marker(\"\");
}
",
    )
    .unwrap();
    let index = index_repo_cached(&temp, None);
    let parse = function_named(&index, "parse_unified", "src/diff.rs", None);
    let direct = function_named(&index, "direct", "src/diff.rs", None);
    let marker = function_named(&index, "git_binary_marker", "src/diff.rs", None);
    let other = function_named(&index, "git_binary_marker", "src/other.rs", None);
    let elsewhere = function_named(&index, "elsewhere", "src/other.rs", None);
    assert_ne!(marker.address, other.address);
    assert!(
        index
            .textual_call_path("git_binary_marker")
            .chains
            .is_empty(),
        "two functions named git_binary_marker do not share one graph"
    );
    let here = crate::graph::diagram(&index.call_path_for(&marker.address), &index);
    let there = crate::graph::diagram(&index.call_path_for(&other.address), &index);
    let kind = |drawn: &crate::graph::Diagram, from: &super::Symbol, to: &super::Symbol| {
        drawn
            .edges
            .iter()
            .find(|edge| edge.from == from.address && edge.to == to.address)
            .map(|edge| edge.kind)
    };
    assert_eq!(
        kind(&here, parse, marker),
        Some(super::CallEdgeKind::Value),
        "any(git_binary_marker) is a value edge, got {:?}",
        here.edges
    );
    assert_eq!(
        kind(&here, direct, marker),
        Some(super::CallEdgeKind::Direct),
        "git_binary_marker() stays a direct edge, got {:?}",
        here.edges
    );
    assert_eq!(
        kind(&there, elsewhere, other),
        Some(super::CallEdgeKind::Direct),
        "the other git_binary_marker keeps its direct call, got {:?}",
        there.edges
    );
    assert!(
        kind(&here, parse, other).is_none() && kind(&there, elsewhere, marker).is_none(),
        "same display names do not swap edge kinds, got {:?} {:?}",
        here.edges,
        there.edges
    );
}

fn function_named<'a>(
    index: &'a super::SymbolIndex,
    name: &str,
    path: &str,
    enclosing: Option<&str>,
) -> &'a super::Symbol {
    index
        .symbols
        .iter()
        .find(|symbol| {
            symbol.kind == "function"
                && symbol.name == name
                && symbol.path == path
                && symbol.enclosing.as_deref() == enclosing
        })
        .unwrap_or_else(|| panic!("missing function {name} in {path} enclosing {enclosing:?}"))
}

fn symbol<'a>(index: &'a super::SymbolIndex, name: &str, path: &str) -> &'a super::Symbol {
    index
        .symbols
        .iter()
        .find(|item| item.name == name && item.path == path && item.kind == "function")
        .unwrap_or_else(|| panic!("missing function {name} in {path}"))
}

fn chain_has(chain: &[super::CallSite], symbol: &super::Symbol) -> bool {
    chain.iter().any(|site| {
        site.name == symbol.name
            && site.path == symbol.path
            && site.line == symbol.start_line
            && site.address == symbol.address
    })
}

fn chain_ends(chain: &[super::CallSite], symbol: &super::Symbol) -> bool {
    chain.last().is_some_and(|site| {
        site.name == symbol.name
            && site.path == symbol.path
            && site.line == symbol.start_line
            && site.address == symbol.address
    })
}

const LOCAL_LET_NEAR_RS: &str = "\
fn demo(name: &str) {
    let message = 1;
    for item in [1, 2] {
        let _ = message;
        let _ = item;
        let _ = name;
    }
    let _ = greet();
}
fn greet() {}
const FLAG: i32 = 1;
";

const LOCAL_LET_APP_PY: &str = "\
def greet(name):
    value = name
    return value
";

const LOCAL_LET_WEB_JS: &str = "\
function greet(name) {
  const value = name;
  return value;
}
const FLAG = 1;
";

const LOCAL_LET_WEB_TS: &str = "\
function greet(name: string): number {
  const value = 1;
  return value;
}
";

#[test]
fn local_let_is_not_a_toolbar_target_and_beats_a_far_function() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src")).unwrap();
    fs::write(temp.join("src/far.rs"), "fn message() {}\n").unwrap();
    fs::write(temp.join("src/near.rs"), LOCAL_LET_NEAR_RS).unwrap();
    fs::write(temp.join("app.py"), LOCAL_LET_APP_PY).unwrap();
    fs::write(temp.join("web.js"), LOCAL_LET_WEB_JS).unwrap();
    fs::write(temp.join("web.ts"), LOCAL_LET_WEB_TS).unwrap();
    let index = index_repo(&temp);
    assert!(!index.shows_toolbar("message", "src/near.rs", Some(4), None, NameRole::Value));
    assert!(index.shows_toolbar("greet", "src/near.rs", Some(8), None, NameRole::Value));
    assert!(
        !index.shows_toolbar("FLAG", "src/near.rs", Some(11), None, NameRole::Value),
        "a constant has no callers"
    );
    let resolved = index.resolve_at("message", "src/near.rs", Some(4)).unwrap();
    assert_eq!(resolved.best.kind, "binding");
    assert_eq!(resolved.best.path, "src/near.rs");
    assert!(
        resolved
            .alternatives
            .iter()
            .any(|symbol| symbol.kind == "function" && symbol.path == "src/far.rs")
    );
    assert_eq!(
        index
            .resolve_at("name", "src/near.rs", Some(6))
            .unwrap()
            .best
            .kind,
        "binding"
    );
    let item = index.resolve_at("item", "src/near.rs", Some(5)).unwrap();
    assert_eq!(item.best.kind, "binding");
    assert_eq!(item.best.start_line, 3);
    assert!(item.best.end_line < 8);
    // The loop has ended. A name lookup here must not resurrect its item.
    assert!(index.resolve_at("item", "src/near.rs", Some(8)).is_none());
    assert_eq!(
        index
            .resolve_at("value", "app.py", Some(3))
            .unwrap()
            .best
            .kind,
        "binding"
    );
    assert_eq!(
        index
            .resolve_at("name", "app.py", Some(3))
            .unwrap()
            .best
            .kind,
        "binding"
    );
    assert!(index.shows_toolbar("greet", "web.js", Some(2), None, NameRole::Value));
    assert!(!index.shows_toolbar("value", "web.js", Some(3), None, NameRole::Value));
    assert!(
        !index.shows_toolbar("FLAG", "web.js", Some(5), None, NameRole::Value),
        "a constant has no callers"
    );
    assert_eq!(
        index
            .resolve_at("name", "web.ts", Some(3))
            .unwrap()
            .best
            .kind,
        "binding"
    );
    assert!(!index.shows_toolbar("value", "web.ts", Some(3), None, NameRole::Value));
}

#[test]
fn indexes_rust_python_and_typescript_and_builds_a_call_path() {
    let temp = temp_dir();
    fs::write(
        temp.join("lib.rs"),
        "\
struct Greeter;
impl Greeter {
    fn hello(&self) {}
}
fn mid() { caller(); }
fn caller() { target(); }
fn target() {}
",
    )
    .unwrap();
    fs::write(temp.join("app.py"), "def greet(name):\n    return name\n").unwrap();
    fs::write(
            temp.join("web.ts"),
            "interface Item { id: number }\nfunction load(item: Item) { return item; }\nconst arrow = () => 1;\n",
        )
        .unwrap();
    let index = index_repo(&temp);
    let greeter = index.resolve("Greeter", "lib.rs").unwrap();
    assert_eq!(greeter.best.kind, "struct");
    let hello = index.resolve("hello", "lib.rs").unwrap();
    assert_eq!(hello.best.kind, "function");
    assert_eq!(hello.best.enclosing.as_deref(), Some("Greeter"));
    assert!(hello.best.signature.contains("fn hello"));
    assert!(index.resolve("greet", "app.py").is_some());
    assert_eq!(
        index.resolve("Item", "web.ts").unwrap().best.kind,
        "interface"
    );
    assert_eq!(
        index.resolve("load", "web.ts").unwrap().best.kind,
        "function"
    );
    assert_eq!(
        index.resolve("arrow", "web.ts").unwrap().best.kind,
        "function"
    );

    let path = index.textual_call_path("target");
    assert!(path.chains.iter().any(|chain| {
        chain
            .iter()
            .map(|site| site.name.as_str())
            .collect::<Vec<_>>()
            == ["mid", "caller", "target"]
    }));
    let enclosing = index
        .enclosing_function("lib.rs", hello.best.start_line)
        .unwrap();
    assert_eq!(enclosing.name, "hello");
}

#[test]
fn nearest_definition_prefers_the_closer_file_and_skips_build_dirs() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src/near")).unwrap();
    fs::create_dir_all(temp.join("src/far")).unwrap();
    fs::create_dir_all(temp.join("target")).unwrap();
    fs::write(temp.join("src/near/a.rs"), "fn foo() {}\n").unwrap();
    fs::write(temp.join("src/far/b.rs"), "fn foo() {}\n").unwrap();
    fs::write(temp.join("target/skip.rs"), "fn hidden_build_fn() {}\n").unwrap();
    let big = temp.join("src/big.rs");
    fs::write(
        &big,
        vec![b'a'; usize::try_from(MAX_FILE_BYTES).unwrap() + 8],
    )
    .unwrap();
    let index = index_repo(&temp);
    let resolved = index.resolve("foo", "src/near/c.rs").unwrap();
    assert!(
        !resolved.unique,
        "two functions that only share a name are not one jump target"
    );
    let mut paths = vec![resolved.best.path.as_str()];
    paths.extend(
        resolved
            .alternatives
            .iter()
            .map(|symbol| symbol.path.as_str()),
    );
    assert!(paths.contains(&"src/near/a.rs"), "{paths:?}");
    assert!(paths.contains(&"src/far/b.rs"), "{paths:?}");
    let near = index
        .symbols
        .iter()
        .find(|symbol| symbol.path == "src/near/a.rs" && symbol.name == "foo")
        .unwrap();
    let far = index
        .symbols
        .iter()
        .find(|symbol| symbol.path == "src/far/b.rs" && symbol.name == "foo")
        .unwrap();
    assert_ne!(near.address, far.address);
    assert!(
        near.address
            .starts_with("reviewable://worktree/src/near/a.rs#sym/fn:foo@")
    );
    assert!(
        far.address
            .starts_with("reviewable://worktree/src/far/b.rs#sym/fn:foo@")
    );
    assert!(index.resolve("hidden_build_fn", "").is_none());
    assert!(
        !index
            .symbols
            .iter()
            .any(|symbol| symbol.path == "src/big.rs")
    );
    assert!(index.files_skipped >= 1);
}

const PUB_SUPER_Z_CALL_RS: &str = "\
pub(super) fn scroll_code() {
    ease_to_line(ui, line, range.start, rows);
}
pub(super) fn ease_to_line(ui: u32, line: u32, first_row: usize, rows: usize) {}
pub(crate) fn crate_fn() {}
pub(in crate::ui) fn in_path() {}
fn private_fn() {}
fn outer() {
    fn nested() {
        ease_to_line(ui, line, range.start, rows);
    }
    let message = 1;
    let _ = message;
}
struct Unit;
impl Unit {
    pub(super) fn method(&self) {}
}
trait Task {
    fn work(&self);
}
";

fn assert_z_call_toolbar(index: &super::SymbolIndex) {
    let find = |name: &str| {
        index
            .symbols
            .iter()
            .find(|sym| sym.name == name && sym.path == "z_call.rs")
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    for name in [
        "crate_fn",
        "in_path",
        "private_fn",
        "nested",
        "method",
        "work",
    ] {
        let sym = find(name);
        assert_eq!(sym.kind, "function", "{name}");
        assert!(
            index.shows_toolbar(
                name,
                "z_call.rs",
                Some(sym.start_line),
                None,
                NameRole::Value
            ),
            "{name}"
        );
    }
    let message = find("message");
    assert_eq!(message.kind, "binding");
    assert!(!index.shows_toolbar(
        "message",
        "z_call.rs",
        Some(message.start_line),
        None,
        NameRole::Value
    ));
    for name in ["Unit", "Task"] {
        let sym = find(name);
        assert!(
            !index.shows_toolbar(
                name,
                "z_call.rs",
                Some(sym.start_line),
                None,
                NameRole::Value
            ),
            "{name} is not a call"
        );
    }
}

#[test]
fn pub_super_fn_is_callable_after_an_earlier_file_fills_the_cap() {
    let temp = temp_dir();
    let mut filler = String::from("fn filler() {\n");
    for index in 0..2_100 {
        let _ = writeln!(filler, "    let v{index} = {index};");
    }
    filler.push_str("}\n");
    fs::write(temp.join("a_fill.rs"), filler).unwrap();
    fs::write(temp.join("m_other.rs"), "fn ease_to_line() {}\n").unwrap();
    fs::write(temp.join("z_call.rs"), PUB_SUPER_Z_CALL_RS).unwrap();
    let index = index_repo(&temp);
    let ease = symbol(&index, "ease_to_line", "z_call.rs");
    let scroll = symbol(&index, "scroll_code", "z_call.rs");
    let call_line = scroll.start_line + 1;
    assert_eq!(ease.kind, "function");
    assert!(index.shows_toolbar(
        "ease_to_line",
        "z_call.rs",
        Some(ease.start_line),
        None,
        NameRole::Value
    ));
    assert!(index.shows_toolbar(
        "ease_to_line",
        "z_call.rs",
        Some(call_line),
        None,
        NameRole::Value
    ));
    let resolved = index
        .resolve_at("ease_to_line", "z_call.rs", Some(call_line))
        .unwrap();
    assert_eq!(resolved.best.path, "z_call.rs");
    assert_eq!(resolved.best.start_line, ease.start_line);
    assert_eq!(resolved.best.kind, "function");
    assert!(
        resolved
            .alternatives
            .iter()
            .any(|sym| sym.path == "m_other.rs" && sym.name == "ease_to_line")
    );
    assert_z_call_toolbar(&index);
    let path = index.call_path_for(&ease.address);
    assert!(path.definitions >= 2);
    assert_eq!(path.address, ease.address);
    assert!(path.chains.iter().any(|chain| {
        chain.iter().any(|site| {
            site.name == "scroll_code"
                && site.path == "z_call.rs"
                && site.line == scroll.start_line
                && site.address == scroll.address
        }) && chain
            .last()
            .is_some_and(|site| site.address == ease.address)
    }));
    let other = symbol(&index, "ease_to_line", "m_other.rs");
    let other_path = index.call_path_for(&other.address);
    assert!(
        other_path
            .chains
            .iter()
            .all(|chain| chain.iter().all(|site| site.address != scroll.address)),
        "the other file's ease_to_line does not take scroll_code, got {other_path:?}"
    );
    let from = format!("{}:{}:scroll_code", scroll.path, scroll.start_line);
    let to = format!("{}:{}:ease_to_line", ease.path, ease.start_line);
    let sites = super::sites_for_edge(&index, &from, &to);
    assert!(
        sites.iter().any(|site| {
            site.line == call_line && site.path == "z_call.rs" && site.text == "ease_to_line("
        }),
        "{sites:?}"
    );
    let nested = symbol(&index, "nested", "z_call.rs");
    let nested_sites = super::call_sites::call_sites_in(nested, "ease_to_line");
    assert!(
        nested_sites
            .iter()
            .any(|site| site.text == "ease_to_line(" && site.path == "z_call.rs")
    );
    assert!(index.truncated);
    assert!(index.symbols.iter().any(|sym| sym.path == "z_call.rs"));
}

const FIELD_CLICK_HIGHLIGHT_RS: &str = "\
struct RawSpan {
    start: usize,
    end: usize,
}

struct Other {
    start: u8,
}

fn start() {}

fn paint(left: &RawSpan) {
    let start = left.start;
    let _ = start;
    left.start();
    RawSpan { start, end: 0 }
}

fn width_only() {
    let width = 1;
    let _ = left.width;
    left.width();
}

fn width() {}

fn only_local() {
    let gap = 1;
    left.gap();
    let _ = left.gap;
    let _ = gap;
}
";

const FIELD_CLICK_OTHER_RS: &str = "\
struct Far {
    start: usize,
}

enum Mark {
    At { start: u8 },
}
";

fn assert_field_click_missing_fields(index: &super::SymbolIndex, source: &str, path: &str) {
    let call_line = line_of(source, "left.start()");
    assert!(
        index
            .resolve_at_byte(
                "start",
                path,
                call_line,
                field_col(line_text(source, call_line), "start"),
            )
            .is_none(),
        "left.start() is an unknown receiver and does not bind to fn start"
    );
    let width_line = line_of(source, "let _ = left.width");
    assert!(
        index
            .resolve_at_byte(
                "width",
                path,
                width_line,
                field_col(line_text(source, width_line), "width"),
            )
            .is_none()
    );
    let width_call = line_of(source, "left.width()");
    assert!(
        index
            .resolve_at_byte(
                "width",
                path,
                width_call,
                field_col(line_text(source, width_call), "width"),
            )
            .is_none(),
        "left.width() does not bind to fn width"
    );
    let width_use = line_of(source, "let width = 1");
    let width_local = index
        .resolve_at_byte(
            "width",
            path,
            width_use,
            value_col(line_text(source, width_use), "width"),
        )
        .unwrap();
    assert_eq!(width_local.best.kind, "binding");

    let gap_field = line_of(source, "let _ = left.gap");
    let gap_call = line_of(source, "left.gap()");
    let gap_use = line_of(source, "let _ = gap");
    assert!(
        index
            .resolve_at_byte(
                "gap",
                path,
                gap_field,
                field_col(line_text(source, gap_field), "gap"),
            )
            .is_none()
    );
    assert!(
        index
            .resolve_at_byte(
                "gap",
                path,
                gap_call,
                field_col(line_text(source, gap_call), "gap"),
            )
            .is_none()
    );
    let gap_local = index
        .resolve_at_byte(
            "gap",
            path,
            gap_use,
            value_col(line_text(source, gap_use), "gap"),
        )
        .unwrap();
    assert_eq!(gap_local.best.kind, "binding");
    assert_eq!(gap_local.best.start_line, line_of(source, "let gap = 1"));
}

#[test]
fn field_click_resolves_to_the_struct_field_and_the_local_use_to_the_let() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src")).unwrap();
    let source = FIELD_CLICK_HIGHLIGHT_RS;
    fs::write(temp.join("src/highlight.rs"), source).unwrap();
    fs::write(temp.join("src/other.rs"), FIELD_CLICK_OTHER_RS).unwrap();
    let index = index_repo(&temp);
    let path = "src/highlight.rs";
    let access_line = line_of(source, "let start = left.start");
    let access = line_text(source, access_line);
    let field = index
        .resolve_at_byte("start", path, access_line, field_col(access, "start"))
        .unwrap();
    assert_eq!(field.best.kind, "field");
    assert_eq!(field.best.path, path);
    assert_eq!(field.best.enclosing.as_deref(), Some("RawSpan"));
    assert_eq!(field.best.start_line, line_of(source, "start: usize"));
    assert!(
        field
            .alternatives
            .iter()
            .any(|sym| sym.kind == "field" && sym.enclosing.as_deref() == Some("Other"))
    );
    assert!(field.alternatives.iter().any(|sym| {
        sym.kind == "field" && sym.path == "src/other.rs" && sym.enclosing.as_deref() == Some("Far")
    }));
    assert!(
        field.alternatives.iter().any(|sym| {
            sym.kind == "field"
                && sym.path == "src/other.rs"
                && sym.enclosing.as_deref() == Some("At")
                && sym.address.contains("enum:Mark@")
        }),
        "an enum variant field parents to the variant, {:?}",
        field
            .alternatives
            .iter()
            .map(|sym| (
                sym.path.as_str(),
                sym.enclosing.as_deref(),
                sym.address.as_str()
            ))
            .collect::<Vec<_>>()
    );
    assert!(field.alternatives.iter().all(|sym| sym.kind == "field"));
    assert!(field.unique);

    let use_line = line_of(source, "let _ = start");
    let local = index
        .resolve_at_byte(
            "start",
            path,
            use_line,
            value_col(line_text(source, use_line), "start"),
        )
        .unwrap();
    assert_eq!(local.best.kind, "binding");
    assert_eq!(local.best.path, path);
    assert_eq!(local.best.start_line, access_line);

    let shorthand_line = line_of(source, "RawSpan { start, end: 0 }");
    let shorthand = line_text(source, shorthand_line);
    let shorthand_hit = index
        .resolve_at_byte("start", path, shorthand_line, value_col(shorthand, "start"))
        .unwrap();
    assert_eq!(shorthand_hit.best.kind, "binding");
    let end_at = u32::try_from(shorthand.find("end:").unwrap()).unwrap();
    let end_field = index
        .resolve_at_byte("end", path, shorthand_line, end_at)
        .unwrap();
    assert_eq!(end_field.best.kind, "field");
    assert_eq!(end_field.best.enclosing.as_deref(), Some("RawSpan"));

    assert_field_click_missing_fields(&index, source, path);
}

#[test]
fn one_field_in_another_file_is_the_click() {
    let owner = "\
pub struct App {
    session: Option<Session>,
    pending_tabs_rollback: Option<u8>,
}
pub struct Session {
    root: u8,
}
";
    let method = "\
impl crate::App {
    pub(super) fn install_prepared_view(&mut self, prepared: Prepared) {
        let target_root = match &prepared {
            Prepared::Compare(item) => &item.root,
            #[cfg(test)]
            Prepared::Diff { root, .. } => root,
            Prepared::File { root, .. } => root,
            Prepared::Restore(item) => &item.root,
        };
        if self
            .session
            .as_ref()
            .is_none_or(|session| &session.root != target_root)
        {
            self.pending_tabs_rollback = None;
            let pending_tabs_rollback = 1;
            let _ = pending_tabs_rollback;
            return;
        }
        let _ = target_root;
    }
}
";
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src/ui/app")).unwrap();
    let owner_path = "src/ui/mod.rs";
    let method_path = "src/ui/app/session.rs";
    fs::write(temp.join(owner_path), owner).unwrap();
    fs::write(temp.join(method_path), method).unwrap();
    let index = index_repo(&temp);
    let assign = "self.pending_tabs_rollback = None;";
    let line = line_of(method, assign);
    let column = field_col(line_text(method, line), "pending_tabs_rollback");
    assert_eq!(
        index.role_at(method_path, line, column),
        NameRole::Field,
        "the write is a field, not the later local"
    );
    let hit = index
        .resolve_at_byte("pending_tabs_rollback", method_path, line, column)
        .expect("one field");
    assert!(hit.unique);
    assert_eq!(hit.alternatives.len(), 0);
    assert_eq!(hit.best.kind, "field");
    assert_eq!(hit.best.path, owner_path);
    assert_eq!(
        hit.best.start_line,
        line_of(owner, "pending_tabs_rollback: Option<u8>")
    );
    let local_line = line_of(method, "let _ = pending_tabs_rollback");
    let local = index
        .resolve_at_byte(
            "pending_tabs_rollback",
            method_path,
            local_line,
            value_col(line_text(method, local_line), "pending_tabs_rollback"),
        )
        .expect("local");
    assert!(local.unique);
    assert_eq!(local.best.kind, "binding");
    assert_eq!(
        local.best.start_line,
        line_of(method, "let pending_tabs_rollback = 1")
    );
    let marks = index.occurrence_marks(method_path, line, column, "pending_tabs_rollback");
    assert!(
        marks.iter().any(|mark| mark.line == line),
        "the write is this field, got {marks:?}"
    );
    let local_decl = line_of(method, "let pending_tabs_rollback = 1");
    assert!(
        marks.iter().all(|mark| mark.line != local_decl),
        "the local is not the field, got {marks:?}"
    );
    assert_eq!(
        index.symbol_address(method_path, line, column, "pending_tabs_rollback"),
        Some(hit.best.address.clone())
    );
}

#[test]
fn several_fields_in_other_files_stay_a_candidate_list() {
    let left = "struct A { name: u8 }\n";
    let right = "struct B { name: u8 }\n";
    let use_file = "fn read(a: &crate::A) -> u8 { a.name }\n";
    let temp = temp_dir();
    fs::write(temp.join("a.rs"), left).unwrap();
    fs::write(temp.join("b.rs"), right).unwrap();
    fs::write(temp.join("c.rs"), use_file).unwrap();
    let index = index_repo(&temp);
    let line = line_of(use_file, "a.name");
    let column = field_col(line_text(use_file, line), "name");
    let hit = index
        .resolve_at_byte("name", "c.rs", line, column)
        .expect("fields");
    assert!(!hit.unique);
    assert_eq!(
        index.occurrence_marks("c.rs", line, column, "name"),
        Vec::new()
    );
    assert!(index.symbol_address("c.rs", line, column, "name").is_none());
    let mut paths = vec![hit.best.path.as_str()];
    paths.extend(hit.alternatives.iter().map(|symbol| symbol.path.as_str()));
    paths.sort_unstable();
    assert_eq!(paths, ["a.rs", "b.rs"]);
}

const ATTR_PYTHON: &str = "\
class RawSpan:
    start: int

    def read(self):
        self.end = 1
        return self.end

def start(left):
    return 1

def paint(left):
    start = 1
    return left.start + start

def call(left):
    start = 1
    return left.start()
";

const ATTR_JAVASCRIPT: &str = "\
class RawSpan {
  start = 0;
}
function start() {
  return 1;
}
function paint(left) {
  const start = 1;
  return left.start + start;
}
function call(left) {
  const start = 1;
  return left.start();
}
function keep(start) {
  const item = { start };
  return item;
}
";

const ATTR_TYPESCRIPT: &str = "\
interface RawSpan {
  start: number;
}
function start(): number {
  return 1;
}
function paint(left: RawSpan): number {
  const start = 1;
  return left.start + start;
}
function call(left: RawSpan): number {
  const start = 1;
  return left.start();
}
";

fn assert_script_attributes(index: &super::SymbolIndex, path: &str, src: &str, field_decl: &str) {
    let access = line_of(src, "return left.start + start");
    let field = index
        .resolve_at_byte(
            "start",
            path,
            access,
            field_col(line_text(src, access), "start"),
        )
        .unwrap();
    assert_eq!(field.best.kind, "field");
    assert_eq!(field.best.start_line, line_of(src, field_decl));
    let local = index
        .resolve_at_byte(
            "start",
            path,
            access,
            value_col(line_text(src, access), "start"),
        )
        .unwrap();
    assert_eq!(local.best.kind, "binding");
    let call = line_of(src, "return left.start()");
    assert!(
        index
            .resolve_at_byte(
                "start",
                path,
                call,
                field_col(line_text(src, call), "start")
            )
            .is_none(),
        "left.start() does not bind to function start"
    );
}

#[test]
fn attribute_names_do_not_resolve_to_value_bindings() {
    let temp = temp_dir();
    fs::write(temp.join("app.py"), ATTR_PYTHON).unwrap();
    fs::write(temp.join("web.js"), ATTR_JAVASCRIPT).unwrap();
    fs::write(temp.join("web.ts"), ATTR_TYPESCRIPT).unwrap();
    let index = index_repo(&temp);

    assert_script_attributes(&index, "app.py", ATTR_PYTHON, "start: int");
    let py_access = line_of(ATTR_PYTHON, "return left.start + start");
    let py_field = index
        .resolve_at_byte(
            "start",
            "app.py",
            py_access,
            field_col(line_text(ATTR_PYTHON, py_access), "start"),
        )
        .unwrap();
    assert_eq!(py_field.best.enclosing.as_deref(), Some("RawSpan"));
    let py_use = index
        .resolve_at_byte(
            "start",
            "app.py",
            py_access,
            value_col(line_text(ATTR_PYTHON, py_access), "start"),
        )
        .unwrap();
    assert_eq!(py_use.best.start_line, line_of(ATTR_PYTHON, "start = 1"));
    let py_end = line_of(ATTR_PYTHON, "return self.end");
    let py_attr = index
        .resolve_at_byte(
            "end",
            "app.py",
            py_end,
            field_col(line_text(ATTR_PYTHON, py_end), "end"),
        )
        .unwrap();
    assert_eq!(py_attr.best.kind, "field");
    assert_eq!(
        py_attr.best.start_line,
        line_of(ATTR_PYTHON, "self.end = 1")
    );

    assert_script_attributes(&index, "web.js", ATTR_JAVASCRIPT, "start = 0");
    let js_short = line_of(ATTR_JAVASCRIPT, "const item = { start }");
    let js_value = index
        .resolve_at_byte(
            "start",
            "web.js",
            js_short,
            value_col(line_text(ATTR_JAVASCRIPT, js_short), "start"),
        )
        .unwrap();
    assert_eq!(js_value.best.kind, "binding");

    assert_script_attributes(&index, "web.ts", ATTR_TYPESCRIPT, "start: number");
}

#[test]
fn python_else_assignment_highlights_with_the_same_local() {
    let source = "\
def other():
    encrypted_token = 0

def create(raw_token, auth_session):
    encrypted_token: str | None = None
    if auth_session is not None:
        if auth_session.public_key is not None:
            encrypted_token = seal(auth_session.public_key, raw_token)
        else:
            encrypted_token = encrypt(raw_token)
    def assign():
        auth_session.encrypted_token = encrypted_token
        return encrypted_token  # closed
    return encrypted_token  # created
";
    let temp = temp_dir();
    fs::write(temp.join("create.py"), source).unwrap();
    let index = index_repo(&temp);
    let path = "create.py";
    let from_decl = token_marks(&index, source, path, "encrypted_token: str | None = None");
    let from_else = token_marks(&index, source, path, "encrypted_token = encrypt(raw_token)");
    assert_eq!(
        from_else, from_decl,
        "the else assignment is the same variable as the declaration"
    );
    for needle in [
        "encrypted_token: str | None = None",
        "encrypted_token = seal(auth_session.public_key, raw_token)",
        "encrypted_token = encrypt(raw_token)",
        "auth_session.encrypted_token = encrypted_token",
        "encrypted_token  # closed",
        "encrypted_token  # created",
    ] {
        let spot = token_spot(source, needle);
        assert!(
            from_decl.contains(&spot),
            "{needle} should light up, got {from_decl:?}"
        );
    }
    let other = token_spot(source, "encrypted_token = 0");
    assert!(
        !from_decl.contains(&other),
        "the other function stays dark, got {from_decl:?}"
    );
    let attr_line = line_of(source, "auth_session.encrypted_token = encrypted_token");
    let attr_col = usize::try_from(field_col(line_text(source, attr_line), "encrypted_token"))
        .expect("column");
    assert!(
        from_decl
            .iter()
            .all(|(line, start)| *line != attr_line || *start != attr_col),
        "the attribute is not the local, got {from_decl:?}"
    );
}

fn token_marks(
    index: &super::SymbolIndex,
    source: &str,
    path: &str,
    needle: &str,
) -> Vec<(u32, usize)> {
    let (line, start) = token_spot(source, needle);
    let mut marks: Vec<(u32, usize)> = index
        .occurrence_marks(
            path,
            line,
            u32::try_from(start).expect("column"),
            "encrypted_token",
        )
        .iter()
        .map(|mark| (mark.line, mark.start))
        .collect();
    marks.sort_unstable();
    marks
}

fn token_spot(source: &str, needle: &str) -> (u32, usize) {
    let line = line_of(source, needle);
    let col = value_col(line_text(source, line), "encrypted_token");
    (line, usize::try_from(col).expect("column"))
}

const NESTED_MAIN_RS: &str = "\
fn parse(src: &str) {
    let name = \"x\";
    fn inner() {
        let name = \"y\";
    }
}
mod a {
    fn foo() {}
    fn bar() { foo(); }
}
mod b {
    fn foo() {}
}
";

const NESTED_BOX_JAVA: &str = "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
";

const NESTED_MAIN_GO: &str = "\
package main
func ping() {}
type Server struct{}
func (s Server) ping() {}
";

const NESTED_MAIN_C: &str = "\
int length;
void left(void) { int length; }
void right(void) { int length; }
";

fn assert_nested_other_languages(index: &super::SymbolIndex) {
    let puts: Vec<&super::Symbol> = index
        .symbols
        .iter()
        .filter(|sym| sym.path == "Box.java" && sym.name == "put")
        .collect();
    assert_eq!(puts.len(), 2);
    assert_ne!(puts[0].address, puts[1].address);
    assert!(puts.iter().all(|sym| sym.kind == "function"));
    let call = index
        .resolve_at_byte(
            "put",
            "Box.java",
            line_of(NESTED_BOX_JAVA, "void run()"),
            value_col("    void run() { put(1); }", "put"),
        )
        .unwrap();
    assert!(!call.unique, "overloads stay a candidate list");
    assert_eq!(call.best.kind, "function");

    let go_ping: Vec<&super::Symbol> = index
        .symbols
        .iter()
        .filter(|sym| sym.path == "main.go" && sym.name == "ping")
        .collect();
    assert_eq!(go_ping.len(), 2);
    assert_ne!(go_ping[0].address, go_ping[1].address);
    assert!(
        go_ping
            .iter()
            .any(|sym| sym.enclosing.as_deref() == Some("Server"))
    );

    let lengths: Vec<&super::Symbol> = index
        .symbols
        .iter()
        .filter(|sym| {
            sym.path == "main.c"
                && sym.name == "length"
                && sym.kind == "binding"
                && sym.address.contains("/fn:")
        })
        .collect();
    assert_eq!(lengths.len(), 2);
    assert_ne!(lengths[0].address, lengths[1].address);
    assert!(lengths[0].address.contains("/fn:left@") ^ lengths[1].address.contains("/fn:left@"));
}

#[test]
fn nested_bindings_and_overloads_are_different_addresses() {
    let temp = temp_dir();
    fs::write(temp.join("main.rs"), NESTED_MAIN_RS).unwrap();
    fs::write(temp.join("Box.java"), NESTED_BOX_JAVA).unwrap();
    fs::write(temp.join("main.go"), NESTED_MAIN_GO).unwrap();
    fs::write(temp.join("main.c"), NESTED_MAIN_C).unwrap();
    let index = super::index_repo(&temp);
    let names: Vec<&super::Symbol> = index
        .symbols
        .iter()
        .filter(|sym| sym.path == "main.rs" && sym.name == "name")
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_ne!(names[0].address, names[1].address);
    assert!(names.iter().any(|sym| {
        sym.address.contains("/fn:parse@") && sym.address.ends_with("/var:name@b30")
    }));
    assert!(
        names.iter().any(|sym| {
            sym.address.contains("/fn:inner@") && sym.address.contains("/var:name@b")
        })
    );
    let inner_use = index
        .resolve_at_byte(
            "name",
            "main.rs",
            4,
            value_col("        let name = \"y\";", "name"),
        )
        .unwrap();
    assert!(inner_use.unique);
    assert!(inner_use.best.address.contains("/fn:inner@"));
    let outer_use = index
        .resolve_at_byte(
            "name",
            "main.rs",
            2,
            value_col("    let name = \"x\";", "name"),
        )
        .unwrap();
    assert!(outer_use.unique);
    assert!(!outer_use.best.address.contains("/fn:inner@"));
    assert_ne!(inner_use.best.address, outer_use.best.address);

    let foos: Vec<&super::Symbol> = index
        .symbols
        .iter()
        .filter(|sym| sym.path == "main.rs" && sym.name == "foo")
        .collect();
    assert_eq!(foos.len(), 2);
    assert_ne!(foos[0].address, foos[1].address);
    let bar_line = line_of(NESTED_MAIN_RS, "fn bar()");
    let call_col = value_col("    fn bar() { foo(); }", "foo");
    let inside = index
        .resolve_at_byte("foo", "main.rs", bar_line, call_col)
        .unwrap();
    assert!(inside.unique, "{:?}", inside.best.address);
    assert!(
        inside.best.address.contains("/mod:a@"),
        "{}",
        inside.best.address
    );
    assert_nested_other_languages(&index);
}

#[test]
fn identical_blobs_share_one_archive_and_an_edit_does_not() {
    let temp = temp_dir();
    let repo = temp.join("repo");
    let cache_root = temp.join("cache");
    fs::create_dir_all(repo.join("src")).unwrap();
    let shared = "fn parse() { let name = 1; }\n";
    fs::write(repo.join("src/a.rs"), shared).unwrap();
    fs::write(repo.join("src/b.rs"), shared).unwrap();
    fs::write(repo.join("src/c.rs"), "fn parse() { let name = 2; }\n").unwrap();
    let cache = reviewable_model::Cache::open(&cache_root);
    let index = super::index_repo_cached(&repo, Some(&cache));
    let blobs = rkyv_count(&version_dir(&cache_root, "blobs"));
    let trees = rkyv_count(&version_dir(&cache_root, "trees"));
    assert_eq!(
        blobs, 2,
        "two distinct blobs share a grammar and one archive each"
    );
    assert_eq!(trees, 1, "the worktree join is one tree archive");
    let again = super::index_repo_cached(&repo, Some(&cache));
    assert_eq!(rkyv_count(&version_dir(&cache_root, "blobs")), blobs);
    assert_eq!(rkyv_count(&version_dir(&cache_root, "trees")), trees);
    assert_eq!(again.symbols.len(), index.symbols.len());
    let address = |path: &str| {
        index
            .symbols
            .iter()
            .find(|symbol| symbol.path == path && symbol.name == "parse")
            .unwrap()
            .address
            .clone()
    };
    assert_ne!(address("src/a.rs"), address("src/b.rs"));
    assert_ne!(address("src/a.rs"), address("src/c.rs"));
    let edited = repo.join("src/c.rs");
    fs::write(&edited, "fn parse() { let name = 3; }\n").unwrap();
    let _ = super::index_repo_cached(&repo, Some(&cache));
    assert_eq!(
        rkyv_count(&version_dir(&cache_root, "blobs")),
        3,
        "an edit is a new blob id and the old archive stays"
    );
    assert_eq!(
        rkyv_count(&version_dir(&cache_root, "trees")),
        2,
        "the previous tree archive stays until eviction"
    );
    assert!(
        cache
            .blob_path(
                "rust",
                &reviewable_model::blob_id(shared.as_bytes(), reviewable_model::ObjectHash::Sha1)
            )
            .exists()
    );
}

fn version_dir(root: &std::path::Path, kind: &str) -> PathBuf {
    root.join("code")
        .join(reviewable_model::cache::FORMAT_VERSION)
        .join(kind)
}

fn rkyv_count(root: &std::path::Path) -> usize {
    let mut count = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rkyv") {
                count += 1;
            }
        }
    }
    count
}

fn line_of(source: &str, needle: &str) -> u32 {
    let at = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}"));
    u32::try_from(source[..at].bytes().filter(|byte| *byte == b'\n').count()).unwrap() + 1
}

fn line_text(source: &str, line: u32) -> &str {
    source.lines().nth(crate::idx(line) - 1).unwrap()
}

fn field_col(line: &str, name: &str) -> u32 {
    let dotted = format!(".{name}");
    let at = line
        .find(&dotted)
        .unwrap_or_else(|| panic!("missing {dotted}"));
    u32::try_from(at + 1).unwrap()
}

fn value_col(line: &str, name: &str) -> u32 {
    let bytes = line.as_bytes();
    let needle = name.as_bytes();
    let mut index = 0usize;
    while index + needle.len() <= bytes.len() {
        let end = index + needle.len();
        let matched = &bytes[index..end] == needle;
        let prev_ok = index == 0 || !super::call_sites::is_ident_byte(bytes[index - 1]);
        let next_ok = end == bytes.len() || !super::call_sites::is_ident_byte(bytes[end]);
        let not_field = index == 0 || bytes[index - 1] != b'.';
        if matched && prev_ok && next_ok && not_field {
            return u32::try_from(index).unwrap();
        }
        index += 1;
    }
    panic!("missing value {name} in {line}");
}

#[test]
fn definition_name_byte_stays_that_definition_when_other_files_reuse_it() {
    let temp = temp_dir();
    fs::create_dir_all(temp.join("src")).unwrap();
    let app = "\
struct App;
impl App {
    fn ui(&mut self, ui: i32) {
        let _ = ui;
    }
}
";
    fs::write(temp.join("src/app.rs"), app).unwrap();
    fs::write(
        temp.join("src/gallery.rs"),
        "fn ui(ui: i32) { let _ = ui; }\n",
    )
    .unwrap();
    let index = index_repo(&temp);
    let signature = "    fn ui(&mut self, ui: i32) {";
    let line = line_of(app, signature);
    let name_col = value_col(signature, "ui");
    let param_at = signature.find("self, ui").unwrap() + "self, ".len();
    let param_col = u32::try_from(param_at).unwrap();
    let resolved = index
        .resolve_at_byte("ui", "src/app.rs", line, name_col)
        .unwrap();
    assert!(resolved.unique);
    assert_eq!(resolved.best.kind, "function");
    assert_eq!(resolved.best.path, "src/app.rs");
    assert!(resolved.best.address.contains("src/app.rs"));
    assert!(resolved.best.address.contains("/fn:ui@"));
    assert!(!resolved.best.address.contains("/var:"));
    let other = index
        .symbols
        .iter()
        .find(|symbol| {
            symbol.path == "src/gallery.rs" && symbol.name == "ui" && symbol.kind == "function"
        })
        .unwrap();
    assert_ne!(resolved.best.address, other.address);
    assert!(
        resolved
            .alternatives
            .iter()
            .any(|symbol| symbol.address == other.address)
    );
    let role = index.role_at("src/app.rs", line, name_col);
    assert!(index.shows_toolbar("ui", "src/app.rs", Some(line), Some(name_col), role));
    assert!(!index.shows_toolbar(
        "ui",
        "src/app.rs",
        Some(line),
        Some(param_col),
        index.role_at("src/app.rs", line, param_col)
    ));
}

#[test]
fn ambiguous_reference_does_not_offer_a_hover_jump() {
    let temp = temp_dir();
    let source = "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
";
    fs::write(temp.join("Box.java"), source).unwrap();
    let index = index_repo(&temp);
    let call = "    void run() { put(1); }";
    let line = line_of(source, call);
    let column = value_col(call, "put");
    let resolved = index
        .resolve_at_byte("put", "Box.java", line, column)
        .unwrap();
    assert!(!resolved.unique);
    assert!(!index.shows_toolbar(
        "put",
        "Box.java",
        Some(line),
        Some(column),
        index.role_at("Box.java", line, column)
    ));
}

#[test]
fn pub_in_crate_path_opens_the_module_file() {
    let lib = "\
pub mod ui;
pub(in crate::ui) fn secret() {}
fn ui() {}
";
    let temp = TempDir::with_files(
        "mod-path",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", lib),
            ("src/ui.rs", "pub fn widget() {}\n"),
        ],
    );
    let index = index_repo(&temp);
    let path_line = "pub(in crate::ui) fn secret() {}";
    let line = line_of(lib, path_line);
    let hit = index
        .resolve_at_byte("ui", "src/lib.rs", line, value_col(path_line, "ui"))
        .expect("ui in pub(in crate::ui)");
    assert!(hit.unique);
    assert_eq!(hit.best.kind, "module");
    assert_eq!(hit.best.path, "src/ui.rs");
    assert_eq!(hit.best.start_line, 1);
    assert!(
        !index.shows_toolbar(
            "ui",
            "src/lib.rs",
            Some(line),
            Some(value_col(path_line, "ui")),
            NameRole::Value
        ),
        "a module path is not a call"
    );

    let crate_col = u32::try_from(path_line.find("crate::").unwrap()).unwrap();
    let crate_hit = index
        .resolve_at_byte("crate", "src/lib.rs", line, crate_col)
        .expect("crate in the visibility path");
    assert!(crate_hit.unique);
    assert_eq!(crate_hit.best.path, "src/lib.rs");
    assert_eq!(crate_hit.best.start_line, 1);
    assert!(
        !index.shows_toolbar(
            "crate",
            "src/lib.rs",
            Some(line),
            Some(crate_col),
            NameRole::Value
        ),
        "a module keyword is not a call"
    );

    let fn_line = "fn ui() {}";
    let fn_hit = index
        .resolve_at_byte(
            "ui",
            "src/lib.rs",
            line_of(lib, fn_line),
            value_col(fn_line, "ui"),
        )
        .expect("the function named ui");
    assert!(fn_hit.unique);
    assert_eq!(fn_hit.best.kind, "function");
    assert_eq!(fn_hit.best.path, "src/lib.rs");
}

#[test]
fn rust_receiver_hover_excludes_module_keywords_and_literals() {
    let source = r#"use self::nested::{self, Item};
pub(self) fn local() {}
impl Item {
    fn take(self: Box<Self>) { consume(self); }
    fn update(&mut self) { self::local(); log("self"); }
    fn show(&self) { dbg!(self.field); }
}
macro_rules! m { (self) => {}; ($(self),*) => {} }"#;
    let dir = TempDir::with_files("rust-self", &[("lib.rs", source)]);
    let index = index_repo(&dir);
    for (row, text) in source.lines().enumerate() {
        for (column, _) in text.match_indices("self") {
            let line = u32::try_from(row + 1).unwrap();
            let byte = u32::try_from(column).unwrap();
            let receiver =
                matches!(line, 4 | 6) || (line == 5 && text[..column].ends_with("&mut "));
            assert_eq!(
                index.rust_receiver_at("lib.rs", line, byte),
                receiver,
                "{text} at {byte}"
            );
        }
    }
}

#[test]
fn visibility_shorthand_is_not_a_module_path() {
    let outer = "\
pub(crate) fn hidden() {}
pub(super) fn up() {}
pub(self) fn local() {}
pub(in super) fn via_in() {}
";
    let temp = TempDir::with_files(
        "vis-shorthand",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "mod outer;\n"),
            ("src/outer.rs", outer),
        ],
    );
    let index = index_repo(&temp);
    for (name, line_text) in [
        ("crate", "pub(crate) fn hidden() {}"),
        ("super", "pub(super) fn up() {}"),
        ("self", "pub(self) fn local() {}"),
    ] {
        let line = line_of(outer, line_text);
        let col = u32::try_from(line_text.find(name).unwrap()).unwrap();
        assert!(
            index
                .resolve_at_byte(name, "src/outer.rs", line, col)
                .is_none(),
            "{name} in {line_text} is visibility, not a path"
        );
        assert!(!index.shows_toolbar(name, "src/outer.rs", Some(line), Some(col), NameRole::Value));
    }
    let via = "pub(in super) fn via_in() {}";
    let line = line_of(outer, via);
    let col = u32::try_from(via.find("super").unwrap()).unwrap();
    let hit = index
        .resolve_at_byte("super", "src/outer.rs", line, col)
        .expect("pub(in super)");
    assert_eq!(hit.best.path, "src/lib.rs");
    assert!(!index.shows_toolbar(
        "super",
        "src/outer.rs",
        Some(line),
        Some(col),
        NameRole::Value
    ));
}

#[test]
fn path_attribute_opens_the_named_file() {
    let lib = "\
#[path = \"renamed_file.rs\"]
mod via_path;
pub(in crate::via_path) fn secret() {}
";
    let temp = TempDir::with_files(
        "mod-path-attr",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", lib),
            ("src/renamed_file.rs", "pub fn inside() {}\n"),
        ],
    );
    let index = index_repo(&temp);
    let path_line = "pub(in crate::via_path) fn secret() {}";
    let hit = index
        .resolve_at_byte(
            "via_path",
            "src/lib.rs",
            line_of(lib, path_line),
            value_col(path_line, "via_path"),
        )
        .expect("via_path");
    assert_eq!(hit.best.path, "src/renamed_file.rs");
    assert_eq!(hit.best.start_line, 1);
}

#[test]
fn pub_in_super_opens_the_parent_module() {
    let outer = "pub(in super) fn inside() {}\n";
    let temp = TempDir::with_files(
        "mod-super",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "mod outer;\n"),
            ("src/outer.rs", outer),
        ],
    );
    let index = index_repo(&temp);
    let col = u32::try_from(outer.find("super").unwrap()).unwrap();
    let hit = index
        .resolve_at_byte("super", "src/outer.rs", 1, col)
        .expect("super");
    assert_eq!(hit.best.path, "src/lib.rs");
    assert_eq!(hit.best.start_line, 1);
}

#[test]
fn visibility_path_does_not_follow_a_use_alias() {
    let lib = "\
pub mod ui;
use ui as renamed;
pub(in crate::renamed) fn secret() {}
";
    let temp = TempDir::with_files(
        "mod-alias",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", lib),
            ("src/ui.rs", "pub fn widget() {}\n"),
        ],
    );
    let index = index_repo(&temp);
    let path_line = "pub(in crate::renamed) fn secret() {}";
    let hit = index.resolve_at_byte(
        "renamed",
        "src/lib.rs",
        line_of(lib, path_line),
        value_col(path_line, "renamed"),
    );
    assert!(hit.as_ref().is_none_or(|hit| hit.best.path != "src/ui.rs"));
}

#[test]
fn semantic_hit_overrides_the_module_walk() {
    let lib = "use crate::ui::widget;\n";
    let temp = TempDir::with_files(
        "mod-semantic",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", lib),
            ("src/ui.rs", "pub fn widget() {}\n"),
        ],
    );
    let mut index = index_repo(&temp);
    let start = u32::try_from(lib.find("widget").unwrap()).unwrap();
    index.replace_semantic(
        crate::analysis::AnalyzerKind::Rust,
        vec![super::SemanticLink {
            file: "src/lib.rs".to_owned(),
            start,
            end: start + 6,
            target_file: "src/ui.rs".to_owned(),
            target_utf16: None,
            target_line: 1,
            target_name: "widget".to_owned(),
        }],
    );
    let hit = index
        .resolve_at_byte("widget", "src/lib.rs", 1, start)
        .expect("widget");
    assert_eq!(hit.best.path, "src/ui.rs");
    assert_eq!(hit.best.name, "widget");
    assert!(
        index
            .semantic_queries()
            .iter()
            .any(|query| query.name == "widget")
    );
}

#[test]
fn provider_targets_require_one_exact_indexed_declaration() {
    let file = "src/lib.rs";
    let source = "fn caller() { run(); }\nfn rerun() {}\n// run\nfn run() {} fn run() {}\n";
    let temp = TempDir::with_files("provider-false-target", &[(file, source)]);
    let mut index = index_repo(&temp);
    let start = u32::try_from(source.find("run").unwrap()).unwrap();
    for line in 1..=5 {
        index.replace_semantic(
            crate::analysis::AnalyzerKind::Rust,
            vec![super::SemanticLink {
                file: file.to_owned(),
                start,
                end: start + 3,
                target_file: file.to_owned(),
                target_utf16: None,
                target_line: line,
                target_name: "run".to_owned(),
            }],
        );
        assert!(
            index.semantic_spans().is_empty(),
            "unexpected target at line {line}"
        );
    }
}

#[test]
fn replacing_swift_links_retains_rust_results() {
    let temp = TempDir::with_files(
        "semantic-merge",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "use crate::ui::widget;\n"),
            ("src/ui.rs", "pub fn widget() {}\n"),
            ("Package.swift", "// swift-tools-version: 6.1\n"),
            (
                "Sources/Demo/main.swift",
                "func ping() {}\nfunc run() { ping() }\n",
            ),
        ],
    );
    let mut index = index_repo(&temp);
    let rust = "use crate::ui::widget;\n";
    let rust_start = u32::try_from(rust.find("widget").unwrap()).unwrap();
    index.replace_semantic(
        crate::analysis::AnalyzerKind::Rust,
        vec![super::SemanticLink {
            file: "src/lib.rs".to_owned(),
            start: rust_start,
            end: rust_start + 6,
            target_file: "src/ui.rs".to_owned(),
            target_utf16: None,
            target_line: 1,
            target_name: "widget".to_owned(),
        }],
    );
    assert!(index.has_swift_sources());
    assert!(!index.has_swift_links());
    let swift = "func ping() {}\nfunc run() { ping() }\n";
    let swift_start = u32::try_from(swift.rfind("ping").unwrap()).unwrap();
    let swift_col = u32::try_from(swift.lines().nth(1).unwrap().find("ping").unwrap()).unwrap();
    index.replace_semantic(
        crate::analysis::AnalyzerKind::Swift,
        vec![super::SemanticLink {
            file: "Sources/Demo/main.swift".to_owned(),
            start: swift_start,
            end: swift_start + 4,
            target_file: "Sources/Demo/main.swift".to_owned(),
            target_utf16: None,
            target_line: 1,
            target_name: "ping".to_owned(),
        }],
    );
    assert!(index.has_swift_links());
    let rust_hit = index
        .resolve_at_byte("widget", "src/lib.rs", 1, rust_start)
        .expect("rust widget");
    assert_eq!(rust_hit.best.path, "src/ui.rs");
    let swift_hit = index
        .resolve_at_byte("ping", "Sources/Demo/main.swift", 2, swift_col)
        .expect("swift ping");
    assert_eq!(swift_hit.best.path, "Sources/Demo/main.swift");
    assert_eq!(swift_hit.best.name, "ping");
    assert!(
        index
            .swift_queries()
            .iter()
            .any(|query| query.name == "ping"),
        "swift call sites should be harvested"
    );
    assert_eq!(index.semantic_spans().len(), 2);
    index.replace_semantic(crate::analysis::AnalyzerKind::Swift, Vec::new());
    assert!(!index.has_swift_links());
    assert_eq!(index.semantic_spans().len(), 1);
    assert_eq!(index.semantic_spans()[0].file, "src/lib.rs");
    index.replace_semantic(crate::analysis::AnalyzerKind::Rust, Vec::new());
    assert!(index.semantic_spans().is_empty());
}

#[test]
fn index_repo_reports_progress_and_stops_promptly_when_cancelled() {
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;

    let mut files = Vec::new();
    for i in 0..40 {
        files.push((
            format!("src/mod_{i:02}.rs"),
            format!("pub fn func_{i}() -> usize {{ {i} }}\n"),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect();
    let temp = TempDir::with_files("index-cancel", &refs);

    let cancel = AtomicBool::new(false);
    let mut stages = Vec::new();
    let outcome = super::index_repo_cached_with_progress(&temp, None, &cancel, |progress| {
        stages.push(progress.stage);
    });
    match outcome {
        super::IndexOutcome::Ready(index) => {
            assert_eq!(index.files_indexed, 40);
        }
        super::IndexOutcome::Cancelled => panic!("un-cancelled index must complete"),
    }
    assert!(stages.contains(&super::IndexStage::Collecting));
    assert!(stages.contains(&super::IndexStage::Indexing));
    assert!(stages.contains(&super::IndexStage::BuildingTree));
    assert!(stages.contains(&super::IndexStage::ResolvingModules));

    // Pre-cancelled stops immediately before doing any work.
    let pre_cancel = AtomicBool::new(true);
    let mut pre_stages = Vec::new();
    let pre_outcome =
        super::index_repo_cached_with_progress(&temp, None, &pre_cancel, |progress| {
            pre_stages.push(progress.stage);
        });
    assert!(matches!(pre_outcome, super::IndexOutcome::Cancelled));
    assert_eq!(pre_stages, []);

    // Cancelling mid-indexing stops promptly before BuildingTree or ResolvingModules.
    let mid_cancel = AtomicBool::new(false);
    let mut mid_stages = Vec::new();
    let mid_outcome =
        super::index_repo_cached_with_progress(&temp, None, &mid_cancel, |progress| {
            mid_stages.push(progress.stage);
            if progress.stage == super::IndexStage::Indexing {
                mid_cancel.store(true, Ordering::Relaxed);
            }
        });
    assert!(matches!(mid_outcome, super::IndexOutcome::Cancelled));
    assert!(!mid_stages.contains(&super::IndexStage::BuildingTree));
    assert!(!mid_stages.contains(&super::IndexStage::ResolvingModules));
}

// Assert exact lines so shadowed or ambiguous receivers cannot silently add edges.
fn assert_receiver_sites(source: &str, cases: &[(&str, &[u32])]) {
    let root = TempDir::with_files("receiver-sites", &[("src/lib.rs", source)]);
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    for (method, expected) in cases {
        let target = symbol(&index, method, "src/lib.rs");
        let sites = super::sites_for_edge(&index, &run.address, &target.address);
        assert_eq!(
            sites.iter().map(|s| s.line).collect::<Vec<_>>(),
            *expected,
            "{method}"
        );
    }
}

#[test]
fn receiver_sites_local_items_and_grouped_bindings() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Other; fn other() -> Other { Other }
fn make() -> App { App }
fn single() -> (App,) { (App,) }
fn run() {
    { make().apply(); const make: fn() -> Other = other; }
    { static make: fn() -> Other = other; make().apply(); }
    let (a) = single(); a.apply();
    let (b,) = single(); b.apply();
}",
        &[("apply", &[9])],
    );
}

#[test]
fn receiver_sites_imported_return() {
    let root = TempDir::with_files(
        "imported-result",
        &[
            (
                "src/lib.rs",
                "mod app; use app::make; fn run() { make().apply(); }",
            ),
            (
                "src/app.rs",
                "pub struct App; impl App { pub fn apply(&self) {} } pub fn make() -> App { App }",
            ),
        ],
    );
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    let target = symbol(&index, "apply", "src/app.rs");
    assert_eq!(
        super::sites_for_edge(&index, &run.address, &target.address).len(),
        1
    );
}

#[test]
fn receiver_sites_free_return() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
fn make() -> App { App }
fn pair() -> (u8, App) { (0, App) }
async fn later() -> App { App }
fn run() {
    let a = make(); a.apply();
    let (_, mut b) = pair(); b.apply();
    let future = later(); future.apply();
    let make = || 0; make().apply();
}",
        &[("apply", &[6, 7])],
    );
}

#[test]
fn receiver_sites_inherent_default_shadows_derive() {
    assert_receiver_sites(
        "#[derive(Default)]
struct App; impl App { fn apply(&self) {} }
struct Other; impl Other { fn other(&self) {} }
mod child { impl super::App { pub fn default() -> super::Other { super::Other } } }
fn run() {
    App::default().other();
    App::default().apply();
}",
        &[("apply", &[]), ("other", &[6])],
    );
}

#[test]
fn receiver_sites_associated_constant_shadows_derive() {
    assert_receiver_sites(
        "#[derive(Default)]
struct App; impl App { fn apply(&self) {} const default: fn() -> Other = || Other; }
struct Other;
fn run() { App::default().apply(); }",
        &[("apply", &[])],
    );
}

#[test]
fn receiver_sites_associated_return() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Builder; impl Builder { fn finish() -> App { App } }
impl Default for App { fn default() -> Self { App } }
struct Other; impl Other { fn default() -> u8 { 0 } }
fn run() {
    let a = Builder::finish(); a.apply();
    let b = App::default(); b.apply();
    Other::default().apply();
}",
        &[("apply", &[6, 7])],
    );
}

#[test]
fn receiver_sites_derived_default() {
    assert_receiver_sites(
        "#[derive(Debug, Default)]
struct Model;
impl Model { fn show(&self) {} }
fn run() {
    let view = Model::default(); view.show();
    let other = Default::default(); other.show();
}",
        &[("show", &[5])],
    );
}

#[test]
fn receiver_sites_field_alias_keeps_the_declaration() {
    let root = TempDir::with_files(
        "field-alias",
        &[
            (
                "src/lib.rs",
                "mod data; mod wrong; use data::State as Alias;
impl Alias { fn open(&self) {} }
struct Other; struct Shell { state: Alias }
fn run(shell: Shell) { shell.state.open(); }",
            ),
            ("src/data.rs", "pub struct State;"),
            (
                "src/wrong.rs",
                "use super::Other as State; impl State { pub fn open(&self) {} }",
            ),
        ],
    );
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    for (file, count) in [("src/wrong.rs", 0), ("src/lib.rs", 1)] {
        let target = symbol(&index, "open", file);
        assert_eq!(
            super::sites_for_edge(&index, &run.address, &target.address).len(),
            count
        );
    }
}

#[test]
fn receiver_sites_qualified_optional_field() {
    assert_receiver_sites(
        "struct Option; struct App; impl App { fn apply(&self) {} }
struct Shell { app: std::option::Option<App> }
fn run(shell: Shell) { if let Some(a) = shell.app { a.apply(); } }",
        &[("apply", &[3])],
    );
}

#[test]
fn receiver_sites_field_retains_unique_trait_method() {
    assert_receiver_sites(
        "struct App; impl Clone for App { fn clone(&self) -> Self { App } }
struct Shell { app: App }
fn run(s: Shell) { let _ = s.app.clone(); }",
        &[("clone", &[3])],
    );
}

#[test]
fn receiver_sites_nested_fields() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Session { app: Option<App> }
struct Shell { session: Session }
struct Other { app: Option<u8> }
fn run(shell: Shell, other: Other) {
    if let Some(app) = shell.session.app { app.apply(); }
    shell.session.app.apply();
    if let Some(app) = other.app { app.apply(); }
}",
        &[("apply", &[6])],
    );
}

#[test]
fn receiver_sites_field_owner_selects_the_right_module() {
    let root = TempDir::with_files(
        "module-field",
        &[
            (
                "src/lib.rs",
                "mod pulls; mod other;
struct App { pulls: pulls::State }
impl App { fn run(&self) { self.pulls.open(); } }",
            ),
            ("src/pulls.rs", "mod commands; pub struct State;"),
            (
                "src/pulls/commands.rs",
                "use super::State; impl State { pub fn open(&self) {} }",
            ),
            (
                "src/other.rs",
                "pub struct State; impl State { pub fn open(&self) {} }",
            ),
        ],
    );
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    for (file, count) in [("src/pulls/commands.rs", 1), ("src/other.rs", 0)] {
        let target = symbol(&index, "open", file);
        assert_eq!(
            super::sites_for_edge(&index, &run.address, &target.address).len(),
            count
        );
    }
}

#[test]
fn receiver_sites_collection_preserves_extension_method() {
    let source = "struct App; impl App { fn apply(&self) {} }
trait Refresh { fn refresh(&self); }
impl Refresh for Vec<App> { fn refresh(&self) {} }
fn run(items: Vec<App>) {
    items.refresh();
    for a in &items { a.apply(); }
}";
    let root = TempDir::with_files("vec-method", &[("src/lib.rs", source)]);
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    let target = index
        .symbols
        .iter()
        .find(|s| s.name == "refresh" && s.start_line == 3)
        .unwrap();
    let sites = super::sites_for_edge(&index, &run.address, &target.address);
    assert_eq!(sites.iter().map(|site| site.line).collect::<Vec<_>>(), [5]);
    assert_receiver_sites(source, &[("apply", &[6])]);
}

#[test]
fn receiver_sites_custom_iterator_stays_with_analyzer() {
    let src = "struct App; impl App { fn apply(&self){} }
struct Other; impl Other { fn apply(&self){} }
trait Custom { fn iter(&self) -> std::iter::Once<Other>; }
impl Custom for Vec<App> { fn iter(&self) -> std::iter::Once<Other> { std::iter::once(Other) } }
fn run(v: Vec<App>) { v.iter().for_each(|x| x.apply()); }";
    let root = TempDir::with_files("custom-iter", &[("src/lib.rs", src)]);
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    let app = index
        .symbols
        .iter()
        .find(|s| s.name == "apply" && s.start_line == 1)
        .unwrap();
    assert_eq!(
        super::sites_for_edge(&index, &run.address, &app.address),
        []
    );
    assert!(
        index
            .semantic_queries()
            .iter()
            .any(|q| q.name == "apply" && crate::idx(q.start) == src.rfind("apply").unwrap())
    );
}

#[test]
fn receiver_sites_iterators() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
fn run(items: &[App], others: &[u8]) {
    for item in items { item.apply(); }
    items.iter().for_each(|item| item.apply());
    let _ = items.iter().map(|item| item.apply());
    others.iter().for_each(|item| item.apply());
    items.iter().map(|_| 0).for_each(|item| item.apply());
}",
        &[("apply", &[3, 4, 5])],
    );
}

#[test]
fn receiver_sites_standard_import_and_opaque_payload() {
    assert_receiver_sites(
        "use std::option::Option;
struct App; impl App { fn apply(&self) {} }
fn run(value: Option<App>) {
    if let Some(a) = value.filter(|_| true) { a.apply(); }
}",
        &[("apply", &[4])],
    );
}

#[test]
fn receiver_sites_generic_payload_is_not_a_concrete_namesake() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
fn run<App>(value: Option<App>) {
    match value { Some(a) => a.apply(), _ => () }
}",
        &[("apply", &[])],
    );
}

#[test]
fn receiver_sites_renamed_result_variants_defer_to_analyzer() {
    assert_receiver_sites(
        "use std::result::Result::{Err as Ok, Ok as Err};
struct App; impl App { fn apply(&self) {} }
struct Other;
fn run(value: Result<App, Other>) { if let Ok(a) = value { a.apply(); } }",
        &[("apply", &[])],
    );
}

#[test]
fn receiver_sites_optional_self() {
    assert_receiver_sites(
        "struct App;
impl App {
    fn apply(&self) {}
    fn run(value: Option<Self>) { if let Some(a) = value { a.apply(); } }
}",
        &[("apply", &[4])],
    );
}

#[test]
fn receiver_sites_variant_bindings() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Fault; impl Fault { fn log(&self) {} }
fn run(value: Result<App, Fault>, maybe: Option<App>) {
    if let Ok(a) = &value { a.apply(); }
    match value {
        Ok(a) => a.apply(),
        Err(e) => e.log(),
    }
    match maybe { Some(a) => a.apply(), None => () }
    if let Err(a) = value { a.apply(); }
}",
        &[("apply", &[4, 6, 9]), ("log", &[7])],
    );
}

#[test]
fn receiver_sites_imported_option_is_not_the_standard_wrapper() {
    let src = "mod fake; use fake::Option; use fake::Option::Some;
struct App; impl App { fn apply(&self) {} }
fn run(item: Option<App>) { match item { Some(value) => value.apply(), _ => () } }";
    let root = TempDir::with_files(
        "imported-option",
        &[
            ("src/lib.rs", src),
            (
                "src/fake.rs",
                "pub enum Option<T> { Some(Other), Value(T) } pub struct Other; impl Other { pub fn apply(&self) {} }",
            ),
        ],
    );
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    let app = symbol(&index, "apply", "src/lib.rs");
    assert_eq!(
        super::sites_for_edge(&index, &run.address, &app.address),
        []
    );
}

#[test]
fn receiver_sites_chained_expressions() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Session; impl Session { fn active(&self) -> App { App } }
fn run(items: &[App], maybe: Option<App>, session: Session) -> Option<()> {
    items[0].apply();
    (maybe?).apply();
    session.active().apply();
    maybe.apply();
    Some(())
}",
        &[("apply", &[4, 5, 6])],
    );
}

#[test]
fn receiver_sites_try_index_and_unknown_transformations() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Other;
struct Factory; impl Factory {
    fn app(&self) -> App { App }
    async fn later(&self) -> App { App }
}
fn run(result: Result<App, Other>, items: &[App], f: Factory) -> Result<(), Other> {
    result?.apply();
    (f.app()).apply();
    items[0..1].apply();
    f.later().apply();
    Ok(())
}",
        &[("apply", &[8, 9])],
    );
}

#[test]
fn receiver_sites_verified_method_inputs_and_indices() {
    assert_receiver_sites(
        "struct App; impl App { fn apply(&self) {} }
struct Session; impl Session { fn active(&self) -> App { App } }
fn make() -> Session { Session }
fn run(items: &[App], i: usize, session: &Session) {
    items[i].apply();
    let j: usize = 0; items[j].apply();
    session.active().apply();
    make().active().apply();
}",
        &[("apply", &[5, 6, 7, 8])],
    );
}

#[test]
fn receiver_sites_static_function_is_not_a_method() {
    let src = "struct App; impl App { fn apply(&self) {} }
struct Session; impl Session { fn active() -> App { App } }
trait Active { fn active(&self) -> u8; }
impl Active for Session { fn active(&self) -> u8 { 0 } }
fn run(session: Session) { session.active().apply(); }";
    let root = TempDir::with_files("static-method", &[("src/lib.rs", src)]);
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    for (name, line) in [("apply", 1), ("active", 2)] {
        let target = index
            .symbols
            .iter()
            .find(|s| s.name == name && s.start_line == line)
            .unwrap();
        assert_eq!(
            super::sites_for_edge(&index, &run.address, &target.address),
            []
        );
        assert!(
            index
                .semantic_queries()
                .iter()
                .any(|q| q.name == name && crate::idx(q.start) == src.rfind(name).unwrap())
        );
    }
}

#[test]
fn rust_self_factory_excludes_external_namesakes_and_async_results() {
    let root = TempDir::with_files(
        "external-factory",
        &[
            (
                "src/lib.rs",
                "mod local;
use std::time::Instant;
fn tick() { Instant::now().elapsed(); }
use std::future::IntoFuture;
struct Job;
impl Job {
    async/* gap */unsafe fn new() -> Self { Self }
    fn into_future(&self) {}
}
unsafe fn launch() { let future = Job::new(); let _ = future.into_future(); }",
            ),
            (
                "src/local.rs",
                "pub struct Instant; impl Instant {
    pub fn now() -> Self { Self }
    pub fn elapsed(&self) {}
}",
            ),
        ],
    );
    let index = index_repo(&root);
    for (name, file) in [("into_future", "src/lib.rs"), ("elapsed", "src/local.rs")] {
        let path = index.call_path_for(&symbol(&index, name, file).address);
        assert!(path.chains.is_empty(), "{path:?}");
    }
}

#[test]
fn rust_self_factory_uses_the_declared_type_behind_an_impl_alias() {
    let root = TempDir::with_files(
        "factory-alias",
        &[
            (
                "src/lib.rs",
                "mod child; mod unrelated; pub struct App;
impl App { fn apply(&self) {} }
fn run() { App::new().apply(); }",
            ),
            (
                "src/child.rs",
                "use super::App as Alias; impl Alias { pub fn new() -> Self { Self } }",
            ),
            (
                "src/unrelated.rs",
                "pub struct Alias; impl Alias { pub fn apply(&self) {} }",
            ),
        ],
    );
    let index = index_repo(&root);
    let run = symbol(&index, "run", "src/lib.rs");
    for (file, expected) in [("src/unrelated.rs", 0), ("src/lib.rs", 1)] {
        let apply = symbol(&index, "apply", file);
        let sites = super::sites_for_edge(&index, &run.address, &apply.address);
        assert_eq!(sites.len(), expected, "{file}");
    }
}

#[test]
fn rust_self_factory_can_be_implemented_in_a_child_module() {
    let root = TempDir::with_files(
        "child-impl",
        &[
            ("src/lib.rs", "mod app; mod commands; pub struct ReviewApp;"),
            (
                "src/app.rs",
                "impl super::ReviewApp { pub fn new() -> Self { Self } }",
            ),
            (
                "src/commands.rs",
                "use crate::ReviewApp;
impl ReviewApp { fn apply(&self) {} }
fn run() { let app = ReviewApp::new(); app.apply(); }",
            ),
        ],
    );
    let index = index_repo(&root);
    let apply = symbol(&index, "apply", "src/commands.rs");
    let run = symbol(&index, "run", "src/commands.rs");
    let sites = super::sites_for_edge(&index, &run.address, &apply.address);
    assert_eq!(sites.iter().map(|s| s.line).collect::<Vec<_>>(), [3]);
}

#[test]
fn rust_self_returning_factory_supplies_the_method_receiver() {
    let root = TempDir::with_files(
        "constructor-caller",
        &[
            (
                "src/lib.rs",
                "mod app; mod unrelated;
use crate::app::ReviewApp;
fn run() {
    let mut app = ReviewApp::new();
    app.apply();
    ReviewApp::new().apply();
}
fn other() {
    let app = ReviewApp::build_other();
    app.apply();
}
",
            ),
            (
                "src/app.rs",
                "pub struct ReviewApp;
impl ReviewApp {
    pub fn new() -> Self { Self }
    pub fn apply(&mut self) {}
    pub fn build_other() -> crate::unrelated::Other { crate::unrelated::Other }
}",
            ),
            (
                "src/unrelated.rs",
                "pub struct Other; impl Other { pub fn apply(&self) {} }",
            ),
        ],
    );
    let index = index_repo(&root);
    let apply = symbol(&index, "apply", "src/app.rs");
    let run = symbol(&index, "run", "src/lib.rs");
    let unrelated = symbol(&index, "apply", "src/unrelated.rs");
    let path = index.call_path_for(&apply.address);
    assert_eq!(path.chains.len(), 1, "{path:?}");
    assert!(chain_has(&path.chains[0], run));
    let sites = super::sites_for_edge(&index, &run.address, &apply.address);
    assert_eq!(sites.iter().map(|s| s.line).collect::<Vec<_>>(), [5, 6]);
    assert_eq!(
        super::sites_for_edge(&index, &run.address, &unrelated.address),
        []
    );
}

#[test]
fn typed_closure_and_struct_field_method_calls_appear_in_call_path() {
    let state = "\
pub struct NavState;
impl NavState {
    pub fn on_g_press(&mut self, _now: f64) {}
}
";
    let story = "\
use crate::state::NavState;
struct Fixture {
    nav: NavState,
}
impl Fixture {
    fn apply_g(&mut self, now: f64) {
        let _effect = self.with_ctx(|nav, _ctx| nav.on_g_press(now));
    }
    fn with_ctx<R>(&mut self, f: impl FnOnce(&mut NavState, &()) -> R) -> R {
        f(&mut self.nav, &())
    }
    fn direct_field(&mut self, now: f64) {
        self.nav.on_g_press(now);
    }
}
fn unknown_receiver(other: u32, now: f64) {
    other.on_g_press(now);
}
fn option_receiver(opt: Option<NavState>, now: f64) {
    opt.on_g_press(now);
}
";
    let temp = TempDir::with_files(
        "call-path-closure-field",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod state;\nmod story;\n"),
            ("src/state.rs", state),
            ("src/story.rs", story),
        ],
    );
    let index = index_repo_cached(&temp, None);
    let on_g = symbol(&index, "on_g_press", "src/state.rs");
    let apply_g = symbol(&index, "apply_g", "src/story.rs");
    let direct = symbol(&index, "direct_field", "src/story.rs");
    let unknown = symbol(&index, "unknown_receiver", "src/story.rs");
    let option_fn = symbol(&index, "option_receiver", "src/story.rs");

    let path = index.call_path_for(&on_g.address);
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, apply_g) && chain_ends(chain, on_g)),
        "closure parameter typed via FnOnce must list apply_g as caller, got {path:?}"
    );
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, direct) && chain_ends(chain, on_g)),
        "self.nav struct field call must list direct_field as caller, got {path:?}"
    );
    assert!(
        path.chains
            .iter()
            .all(|chain| !chain_has(chain, unknown) && !chain_has(chain, option_fn)),
        "unknown or wrapper receivers must not falsely attach to NavState::on_g_press, got {path:?}"
    );

    let apply_sites = super::sites_for_edge(&index, &apply_g.address, &on_g.address);
    assert!(
        apply_sites
            .iter()
            .any(|site| site.text == "nav.on_g_press(" && site.path == "src/story.rs"),
        "expected nav.on_g_press( call site, got {apply_sites:?}"
    );
    let field_sites = super::sites_for_edge(&index, &direct.address, &on_g.address);
    assert!(
        field_sites
            .iter()
            .any(|site| site.text == "self.nav.on_g_press(" && site.path == "src/story.rs"),
        "expected self.nav.on_g_press( call site, got {field_sites:?}"
    );

    let call_line = line_of(
        story,
        "let _effect = self.with_ctx(|nav, _ctx| nav.on_g_press(now));",
    );
    let call_text = "        let _effect = self.with_ctx(|nav, _ctx| nav.on_g_press(now));";
    let col = u32::try_from(call_text.find("on_g_press").unwrap()).unwrap();
    let hit = index
        .resolve_at_byte("on_g_press", "src/story.rs", call_line, col)
        .expect("nav.on_g_press resolves");
    assert_eq!(hit.best.address, on_g.address);
    assert!(index.shows_toolbar(
        "on_g_press",
        "src/story.rs",
        Some(call_line),
        Some(col),
        NameRole::Method
    ));
}

#[test]
fn semantic_links_feed_call_path_edge_sites_and_toolbar_for_unresolved_receivers() {
    let state = "\
pub struct NavState;
impl NavState {
    pub fn on_g_press(&mut self) {}
}
";
    let caller = "\
fn dynamic_caller() {
    let items = vec![1, 2].clone();
    let _ = items.iter().count();
    make_nav().on_g_press();
}
";
    let temp = TempDir::with_files(
        "semantic-call-path",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod state;\nmod caller;\n"),
            ("src/state.rs", state),
            ("src/caller.rs", caller),
        ],
    );
    let mut index = index_repo_cached(&temp, None);
    let on_g = symbol(&index, "on_g_press", "src/state.rs").clone();
    let dyn_caller = symbol(&index, "dynamic_caller", "src/caller.rs").clone();

    assert!(
        index.call_path_for(&on_g.address).chains.is_empty(),
        "unknown return receiver stays unresolved before rust-analyzer runs"
    );
    assert!(
        index
            .semantic_queries()
            .iter()
            .any(|q| q.file == "src/caller.rs" && q.name == "on_g_press"),
        "unresolved repo method call is queued for rust-analyzer"
    );
    assert!(
        index
            .semantic_queries()
            .iter()
            .all(|q| q.name != "clone" && q.name != "iter"),
        "stdlib method calls with no indexed repo function do not waste semantic query budget"
    );

    let start = u32::try_from(caller.find("on_g_press").unwrap()).unwrap();
    let end = start + u32::try_from("on_g_press".len()).unwrap();
    index.replace_semantic(
        crate::analysis::AnalyzerKind::Rust,
        vec![super::SemanticLink {
            file: "src/caller.rs".to_owned(),
            start,
            end,
            target_file: "src/state.rs".to_owned(),
            target_utf16: None,
            target_line: on_g.start_line,
            target_name: "on_g_press".to_owned(),
        }],
    );

    let path = index.call_path_for(&on_g.address);
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, &dyn_caller) && chain_ends(chain, &on_g)),
        "semantic link must feed caller into call_path_for, got {path:?}"
    );
    let sites = super::sites_for_edge(&index, &dyn_caller.address, &on_g.address);
    assert!(
        sites
            .iter()
            .any(|site| site.path == "src/caller.rs" && site.callee == "on_g_press"),
        "semantic link must produce call site for edge cycling, got {sites:?}"
    );

    let line = line_of(caller, "make_nav().on_g_press();");
    let col = u32::try_from("    make_nav().on_g_press();".find("on_g_press").unwrap()).unwrap();
    let resolved = index
        .resolve_at_byte("on_g_press", "src/caller.rs", line, col)
        .expect("semantic resolve");
    assert_eq!(resolved.best.address, on_g.address);
    assert!(resolved.best.is_function());
    assert!(index.shows_toolbar(
        "on_g_press",
        "src/caller.rs",
        Some(line),
        Some(col),
        NameRole::Method
    ));

    index.clear_semantic();
    assert!(
        index.call_path_for(&on_g.address).chains.is_empty(),
        "clear_semantic removes semantic call edges"
    );
}

#[test]
fn rust_callback_forms_and_comments_resolve_typed_method_calls() {
    let state = "pub struct NavState;\nimpl NavState { pub fn on_g_press(&mut self) {} }\n";
    let helpers = "\
use crate::state::NavState;
pub trait Runner { fn run(&self, f: impl Fn(&mut NavState)); }
pub struct Helper;
impl Helper { pub fn with_nav(f: impl FnOnce(&mut NavState)) { f(&mut NavState); } }
pub fn free_with_nav(f: impl FnOnce(&mut NavState)) { f(&mut NavState); }
pub fn generic_bound<F: FnMut(&mut NavState)>(mut f: F) { f(&mut NavState); }
pub fn where_bound<F>(f: F) where F: Fn(&mut NavState) { f(&mut NavState); }
pub fn dyn_cb(f: &mut dyn FnMut(&mut NavState)) { f(&mut NavState); }
pub fn fn_ptr(f: fn(&mut NavState)) { f(&mut NavState); }
";
    let callers = "\
use crate::helpers::{self, Helper, dyn_cb, fn_ptr, free_with_nav, generic_bound, where_bound};
use crate::state::NavState;
fn call_generic() { generic_bound(|nav| nav.on_g_press()); }
fn call_where() { where_bound(|nav| nav.on_g_press()); }
fn call_dyn() { dyn_cb(&mut |nav| nav.on_g_press()); }
fn call_fn_ptr() { fn_ptr(|nav| nav.on_g_press()); }
fn call_free() { free_with_nav(|nav| nav.on_g_press()); }
fn call_mod_qualified() { helpers::free_with_nav(|nav| nav.on_g_press()); }
fn call_associated() { Helper::with_nav(|nav| nav.on_g_press()); }
fn call_explicit_closure() { let _ = |nav: &mut NavState| nav.on_g_press(); }
fn call_with_comments() {
    free_with_nav(
        // comment before closure
        |/* leading */ nav| nav.on_g_press(),
    );
}
fn run(_f: impl FnOnce(u32)) {}
fn call_trait_name_collision() { run(|x| x.on_g_press()); }
";
    let temp = TempDir::with_files(
        "rust-types-callbacks",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "src/lib.rs",
                "pub mod state;\npub mod helpers;\nmod callers;\n",
            ),
            ("src/state.rs", state),
            ("src/helpers.rs", helpers),
            ("src/callers.rs", callers),
        ],
    );
    let index = index_repo_cached(&temp, None);
    let on_g = symbol(&index, "on_g_press", "src/state.rs");
    let path = index.call_path_for(&on_g.address);

    for name in [
        "call_generic",
        "call_where",
        "call_dyn",
        "call_fn_ptr",
        "call_free",
        "call_mod_qualified",
        "call_associated",
        "call_explicit_closure",
        "call_with_comments",
    ] {
        let caller = symbol(&index, name, "src/callers.rs");
        let sites = super::sites_for_edge(&index, &caller.address, &on_g.address);
        assert!(
            sites.iter().any(|site| site.callee == "on_g_press"),
            "expected {name} to have a resolved call site to on_g_press, got {sites:?}"
        );
    }
    assert!(path.chains.len() >= 8, "got {path:?}");

    let collision = symbol(&index, "call_trait_name_collision", "src/callers.rs");
    assert!(
        super::sites_for_edge(&index, &collision.address, &on_g.address).is_empty()
            && path.chains.iter().all(|chain| !chain_has(chain, collision)),
        "trait Runner::run must not leak NavState into free fn run"
    );
}

#[test]
fn rust_receivers_self_turbofish_let_else_and_nested_fields_resolve() {
    let state = "\
pub struct NavState;
impl NavState {
    pub fn on_g_press<T>(&self) {}
    pub fn ping(&self) {}
    pub fn other_self(&self, other: &Self) {
        other.ping();
    }
    pub fn with_self(&self, f: impl FnOnce(&Self)) {
        f(self);
    }
    pub fn call_with_self(&self) {
        self.with_self(|s| s.ping());
    }
}
pub struct Inner {
    pub nav: NavState,
}
pub struct Outer {
    pub inner: Inner,
}
impl Outer {
    pub fn via_nested_and_turbofish(&self) {
        self.inner.nav.on_g_press::<u32>();
    }
    pub fn via_let_else(&self, opt: Option<u32>) {
        let Some(_) = opt else {
            (&self.inner.nav).ping();
            return;
        };
    }
}
";
    let callers = "\
use crate::state::NavState;
pub trait Marker {}
fn via_let_and_literal(mut p: NavState, opt: Option<&dyn Marker>) {
    let local: NavState = p;
    local.ping();
    let lit = NavState {};
    lit.ping();
    let _ = opt;
    // Explicit non-nominal type annotation must NOT fall back to RHS `NavState`.
    let dyn_ref: &dyn Marker = &lit;
    dyn_ref.ping();
    let _ = &mut p;
}
";
    let temp = TempDir::with_files(
        "rust-types-receivers",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod state;\nmod callers;\n"),
            ("src/state.rs", state),
            ("src/callers.rs", callers),
        ],
    );
    let index = index_repo_cached(&temp, None);
    let on_g = symbol(&index, "on_g_press", "src/state.rs");
    let ping = symbol(&index, "ping", "src/state.rs");

    let on_g_path = index.call_path_for(&on_g.address);
    let turbo = symbol(&index, "via_nested_and_turbofish", "src/state.rs");
    assert!(
        on_g_path
            .chains
            .iter()
            .any(|chain| chain_has(chain, turbo) && chain_ends(chain, on_g)),
        "nested field + turbofish method call must resolve, got {on_g_path:?}"
    );

    let ping_path = index.call_path_for(&ping.address);
    for (name, file) in [
        ("other_self", "src/state.rs"),
        ("call_with_self", "src/state.rs"),
        ("via_let_else", "src/state.rs"),
        ("via_let_and_literal", "src/callers.rs"),
    ] {
        let caller = symbol(&index, name, file);
        assert!(
            ping_path
                .chains
                .iter()
                .any(|chain| chain_has(chain, caller) && chain_ends(chain, ping)),
            "expected {name} in call path for ping, got {ping_path:?}"
        );
    }

    // Confirm `dyn_ref.ping()` was NOT attributed to `NavState::ping`.
    let caller_fn = symbol(&index, "via_let_and_literal", "src/callers.rs");
    let sites = super::sites_for_edge(&index, &caller_fn.address, &ping.address);
    assert!(
        sites.iter().all(|site| !site.text.contains("dyn_ref")),
        "explicit &dyn Marker annotation must not fall back to RHS NavState, got {sites:?}"
    );
    assert_eq!(sites.len(), 2, "only local.ping() and lit.ping() resolve");
}

#[test]
fn rust_pattern_and_nested_fn_shadowing_prevent_false_method_callers() {
    let state = "pub struct NavState;\nimpl NavState { pub fn on_g_press(&self) {} }\n";
    let shadowing = "\
use crate::state::NavState;
fn shadow_tuple(nav: NavState) { let (nav, _) = (1u32, 2u32); nav.on_g_press(); }
fn shadow_for(nav: NavState, items: &[u32]) { for nav in items { nav.on_g_press(); } let _ = nav; }
fn shadow_if_let(nav: NavState, opt: Option<u32>) {
    if let Some(nav) = opt { nav.on_g_press(); }
    let _ = nav;
}
fn shadow_if_let_else_keeps_outer(nav: NavState, opt: Option<u32>) {
    if let Some(nav) = opt { let _ = nav; } else { nav.on_g_press(); }
}
fn shadow_while_let(nav: NavState, opt: Option<u32>) {
    while let Some(nav) = opt { nav.on_g_press(); break; }
    let _ = nav;
}
fn shadow_match(nav: NavState, opt: Option<u32>) {
    match opt { Some(nav) => nav.on_g_press(), None => {} }
    let _ = nav;
}
fn shadow_nested_fn(nav: NavState) {
    fn inner() { let nav = 0u32; nav.on_g_press(); }
    fn inner_without_local() { nav.on_g_press(); }
    let _ = (nav, inner, inner_without_local);
}
";
    let temp = TempDir::with_files(
        "rust-types-shadow",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod state;\nmod shadowing;\n"),
            ("src/state.rs", state),
            ("src/shadowing.rs", shadowing),
        ],
    );
    let index = index_repo_cached(&temp, None);
    let on_g = symbol(&index, "on_g_press", "src/state.rs");
    let path = index.call_path_for(&on_g.address);

    for shadowed in [
        "shadow_tuple",
        "shadow_for",
        "shadow_if_let",
        "shadow_while_let",
        "shadow_match",
        "shadow_nested_fn",
        "inner",
        "inner_without_local",
    ] {
        let func = symbol(&index, shadowed, "src/shadowing.rs");
        assert!(
            path.chains.iter().all(|chain| !chain_has(chain, func)),
            "{shadowed} must not falsely resolve shadowed/out-of-scope nav, got {path:?}"
        );
    }

    let else_keeps = symbol(&index, "shadow_if_let_else_keeps_outer", "src/shadowing.rs");
    assert!(
        path.chains
            .iter()
            .any(|chain| chain_has(chain, else_keeps) && chain_ends(chain, on_g)),
        "else branch of if-let keeps outer nav: NavState binding, got {path:?}"
    );
}

#[test]
fn ambiguous_type_name_refuses_cross_file_method_resolution() {
    let ambig_a = "\
pub struct Dup;
impl Dup { pub fn unique_method(&self) {} }
pub fn same_file_dup(d: Dup) { d.unique_method(); }
";
    let ambig_b = "pub struct Dup;\n";
    let ambig_caller =
        "use crate::ambig_a::Dup;\npub fn cross_file_dup(d: Dup) { d.unique_method(); }\n";
    let temp = TempDir::with_files(
        "rust-types-ambig",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "src/lib.rs",
                "pub mod ambig_a;\npub mod ambig_b;\nmod ambig_caller;\n",
            ),
            ("src/ambig_a.rs", ambig_a),
            ("src/ambig_b.rs", ambig_b),
            ("src/ambig_caller.rs", ambig_caller),
        ],
    );
    let index = index_repo_cached(&temp, None);
    let dup_method = symbol(&index, "unique_method", "src/ambig_a.rs");
    let dup_path = index.call_path_for(&dup_method.address);
    let same_file = symbol(&index, "same_file_dup", "src/ambig_a.rs");
    let cross_file = symbol(&index, "cross_file_dup", "src/ambig_caller.rs");
    assert!(
        dup_path
            .chains
            .iter()
            .any(|chain| chain_has(chain, same_file) && chain_ends(chain, dup_method)),
        "same-file call on Dup resolves"
    );
    assert!(
        dup_path
            .chains
            .iter()
            .all(|chain| !chain_has(chain, cross_file)),
        "cross-file call on ambiguous type name Dup must stay unresolved, got {dup_path:?}"
    );
}

#[test]
fn semantic_non_function_span_overrides_syntax_resolved_call() {
    let state = "\
pub struct NavState;
impl NavState {
    pub fn on_g_press(&self) {}
}
pub struct TargetType;
";
    let caller = "\
use crate::state::NavState;
fn run(nav: NavState) {
    nav.on_g_press();
}
";
    let temp = TempDir::with_files(
        "semantic-overrides-syntax",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", "pub mod state;\nmod caller;\n"),
            ("src/state.rs", state),
            ("src/caller.rs", caller),
        ],
    );
    let mut index = index_repo_cached(&temp, None);
    let on_g = symbol(&index, "on_g_press", "src/state.rs").clone();
    let target_type = index
        .symbols
        .iter()
        .find(|sym| sym.name == "TargetType" && sym.path == "src/state.rs")
        .expect("TargetType indexed")
        .clone();
    assert!(
        !index.call_path_for(&on_g.address).chains.is_empty(),
        "syntax pass resolves nav.on_g_press() before semantic override"
    );

    let start = u32::try_from(caller.find("on_g_press").unwrap()).unwrap();
    let end = start + u32::try_from("on_g_press".len()).unwrap();
    index.replace_semantic(
        crate::analysis::AnalyzerKind::Rust,
        vec![super::SemanticLink {
            file: "src/caller.rs".to_owned(),
            start,
            end,
            target_file: "src/state.rs".to_owned(),
            target_utf16: None,
            target_line: target_type.start_line,
            target_name: "TargetType".to_owned(),
        }],
    );
    assert!(
        index.call_path_for(&on_g.address).chains.is_empty(),
        "semantic non-function resolution must override syntax call edge"
    );
}

#[test]
fn indexed_call_graph_queries_match_cross_file_direct_value_and_legacy_ids() {
    let temp = TempDir::with_files(
        "indexed-call-graph",
        &[
            (
                "src/leaf.rs",
                "pub fn leaf_target() {}\npub fn leaf_other() {}\n",
            ),
            (
                "src/mid.rs",
                "\
pub fn direct_caller() {
    leaf_target();
    leaf_target();
}

pub fn value_only_caller(items: &[i32]) {
    let _ = items.iter().map(leaf_target);
}

pub fn mixed_caller(items: &[i32]) {
    let _ = items.iter().map(leaf_target);
    leaf_target();
}
",
            ),
            (
                "src/entry.rs",
                "pub fn entry() {\n    direct_caller();\n}\n",
            ),
        ],
    );
    let index = index_repo(&temp);
    let target = index
        .symbol_at("src/leaf.rs", 1, "leaf_target")
        .expect("leaf_target");
    let direct = index
        .symbol_at("src/mid.rs", 1, "direct_caller")
        .expect("direct_caller");
    let value_only = index
        .symbol_at("src/mid.rs", 6, "value_only_caller")
        .expect("value_only_caller");
    let mixed = index
        .symbol_at("src/mid.rs", 10, "mixed_caller")
        .expect("mixed_caller");

    let path = index.call_path_for(&target.address);
    assert_eq!(path.target, "leaf_target");
    assert_eq!(path.definitions, 1);
    let chain_names: Vec<Vec<&str>> = path
        .chains
        .iter()
        .map(|chain| chain.iter().map(|site| site.name.as_str()).collect())
        .collect();
    assert!(chain_names.contains(&vec!["entry", "direct_caller", "leaf_target"]));
    assert!(chain_names.contains(&vec!["value_only_caller", "leaf_target"]));
    assert!(chain_names.contains(&vec!["mixed_caller", "leaf_target"]));

    // Callees on direct_caller include leaf_target via cross-file index.
    let direct_path = index.call_path_for(&direct.address);
    assert!(
        direct_path
            .callees
            .iter()
            .any(|callee| callee.address == target.address)
    );

    // Edge kinds: direct, value-only, mixed (direct wins), and legacy path:line:name id.
    assert_eq!(
        index.call_edge_kind(&direct.address, &target.address),
        super::CallEdgeKind::Direct
    );
    assert_eq!(
        index.call_edge_kind(&value_only.address, &target.address),
        super::CallEdgeKind::Value
    );
    assert_eq!(
        index.call_edge_kind(&mixed.address, &target.address),
        super::CallEdgeKind::Direct
    );
    let legacy_value = format!(
        "{}:{}:{}",
        value_only.path, value_only.start_line, value_only.name
    );
    let legacy_target = format!("{}:{}:{}", target.path, target.start_line, target.name);
    assert_eq!(
        index.call_edge_kind(&legacy_value, &legacy_target),
        super::CallEdgeKind::Value
    );

    // Indexed sites_for_edge returns both call sites in source order for address and legacy ids.
    let sites = super::sites_for_edge(&index, &direct.address, &target.address);
    assert_eq!(sites.len(), 2);
    assert_eq!(sites[0].line, 2);
    assert_eq!(sites[1].line, 3);
    let legacy_direct = format!("{}:{}:{}", direct.path, direct.start_line, direct.name);
    assert_eq!(
        super::sites_for_edge(&index, &legacy_direct, &legacy_target),
        sites
    );
    assert_eq!(
        super::sites_for_edge(&index, &value_only.address, &target.address).len(),
        1
    );
}

#[test]
fn a_config_key_is_not_a_call_path() {
    let temp = temp_dir();
    let caller = "fn caller() { source(); }\n";
    let call_at = u32::try_from(caller.find("source").expect("call")).expect("column");
    fs::write(temp.join("lib.rs"), "fn source() {}\n").unwrap();
    fs::write(temp.join("other.rs"), caller).unwrap();
    fs::write(
        temp.join("Cargo.lock"),
        "source = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
    )
    .unwrap();
    fs::write(temp.join("README.md"), "See source for the function.\n").unwrap();
    fs::write(temp.join("config.yaml"), "source: registry\n").unwrap();
    let index = index_repo(&temp);
    assert!(
        index.shows_toolbar("source", "lib.rs", Some(1), Some(3), NameRole::Value),
        "the function itself stays a call path"
    );
    assert!(
        index.shows_toolbar(
            "source",
            "other.rs",
            Some(1),
            Some(call_at),
            NameRole::Value
        ),
        "a call in another code file still resolves"
    );
    for path in ["Cargo.lock", "README.md", "config.yaml"] {
        assert!(
            !index.shows_toolbar("source", path, Some(1), Some(0), NameRole::Value),
            "{path} offered call path"
        );
        assert!(
            !index.offers_references("source", path, Some(1), Some(0), NameRole::Value),
            "{path} offered references"
        );
        assert!(
            index.resolve_at_byte("source", path, 1, 0).is_none(),
            "{path} jumped"
        );
        assert!(
            !index.shows_toolbar_named("source", path),
            "{path} offered a removed-line call path"
        );
    }
}

#[test]
fn swift_function_offers_call_path_before_sourcekit() {
    let source = "func ping() {}\nfunc run() { ping() }\n";
    let temp = TempDir::with_files(
        "swift-call-path",
        &[
            ("Package.swift", "// swift-tools-version: 6.1\n"),
            ("Sources/Demo/main.swift", source),
        ],
    );
    let index = index_repo(&temp);
    let call_col = u32::try_from(source.lines().nth(1).unwrap().find("ping").unwrap()).unwrap();
    assert!(index.shows_toolbar(
        "ping",
        "Sources/Demo/main.swift",
        Some(1),
        Some(5),
        NameRole::Value
    ));
    assert!(index.shows_toolbar(
        "ping",
        "Sources/Demo/main.swift",
        Some(2),
        Some(call_col),
        NameRole::Value
    ));
}

#[test]
fn swift_queries_keep_a_later_file_when_an_earlier_file_fills_the_cap() {
    let mut early = String::from("func ping() {}\nfunc run() {\n");
    for _ in 0..2_100 {
        early.push_str("    ping()\n");
    }
    early.push_str("}\n");
    let temp = TempDir::with_files(
        "swift-query-cap",
        &[
            ("A.swift", &early),
            ("Z.swift", "func later() {}\nfunc use() { later() }\n"),
        ],
    );
    let index = index_repo(&temp);
    assert!(
        index
            .swift_queries()
            .iter()
            .any(|query| query.file == "Z.swift" && query.name == "later"),
        "a later Swift file must still be queried after an earlier file fills the call cap"
    );
}

#[test]
fn retention_marks_cover_the_cross_file_type_and_variant_qualifier() {
    let temp = temp_dir();
    temp.write("src/lib.rs", "mod git; mod symbols;");
    temp.write("src/git/mod.rs", "pub mod review;");
    temp.write("src/git/review.rs", "pub enum Retention { Persistent }");
    temp.write("src/symbols/mod.rs", "mod index_files;");
    let path = "src/symbols/index_files.rs";
    let source = "\
fn review_tree(
    retention: crate::git::review::Retention,
) {
    let _ = retention == crate::git::review::Retention::Persistent;
    let _ = \"Retention\";
    // Retention
}
";
    temp.write(path, source);
    let index = index_repo(&temp);
    let expected = [2, 4].map(|line| {
        let start = line_text(source, line).find("Retention").unwrap();
        super::SymbolMark {
            line,
            start,
            end: start + "Retention".len(),
        }
    });
    for mark in expected {
        let column = u32::try_from(mark.start).unwrap();
        let address = index
            .symbol_address(path, mark.line, column, "Retention")
            .unwrap();
        assert_eq!(
            index.symbol_by_address(&address).unwrap().path,
            "src/git/review.rs"
        );
        assert_eq!(
            index.occurrence_marks(path, mark.line, column, "Retention"),
            expected
        );
        assert_eq!(index.marks_for_address(path, &address), expected);
    }
}

#[test]
fn a_type_annotation_does_not_highlight_a_same_named_function() {
    let dir = temp_dir();
    dir.write(
        "src/lib.rs",
        "mod review;\nfn Retention() {}\nfn check(_: review::Retention) { Retention(); }\n",
    );
    dir.write("src/review.rs", "pub enum Retention { Persistent }");
    let index = index_repo(&dir);
    let path = "src/lib.rs";
    let line = index.line_text(path, 3).unwrap();
    let start = line.find("Retention").unwrap();
    let column = u32::try_from(start).unwrap();
    assert_eq!(
        index.occurrence_marks(path, 3, column, "Retention"),
        [super::SymbolMark {
            line: 3,
            start,
            end: start + "Retention".len()
        }]
    );
    assert_eq!(
        index
            .resolve_at_byte("Retention", path, 3, column)
            .unwrap()
            .best
            .path,
        "src/review.rs"
    );
}

#[test]
fn a_variant_does_not_highlight_a_same_named_constant() {
    let dir = temp_dir();
    dir.write("src/lib.rs", "mod defs; mod jobs;");
    dir.write("src/defs.rs", "pub const LIMIT: u8 = 1;");
    let path = "src/jobs.rs";
    let line = "fn f() { let x = Value::LIMIT; let _ = crate::defs::LIMIT; }";
    dir.write(path, &format!("enum Value {{ LIMIT }}\n{line}"));
    let index = index_repo(&dir);
    let start = line.rfind("LIMIT").unwrap();
    let column = u32::try_from(start).unwrap();
    assert_eq!(
        index.occurrence_marks(path, 2, column, "LIMIT"),
        [super::SymbolMark {
            line: 2,
            start,
            end: start + "LIMIT".len()
        }]
    );
    let variant = u32::try_from(line.find("LIMIT").unwrap()).unwrap();
    assert_eq!(
        index
            .occurrence_marks(path, 2, variant, "LIMIT")
            .iter()
            .map(|m| (m.line, m.start))
            .collect::<Vec<_>>(),
        [(1, 13), (2, 24)]
    );
}

#[test]
fn ambiguous_type_mentions_keep_type_candidates_only() {
    let dir = temp_dir();
    dir.write("a.rs", "pub enum Mode { A }");
    dir.write("b.rs", "pub enum Mode { B }");
    dir.write("c.rs", "fn Mode() {}\nfn f(_: Mode) {}");
    let index = index_repo(&dir);
    let hit = index.resolve_at_byte("Mode", "c.rs", 2, 8).unwrap();
    assert!(!hit.unique);
    assert_eq!(hit.best.kind, "enum");
    assert_eq!(hit.alternatives.len(), 1);
    assert_eq!(hit.alternatives[0].kind, "enum");
    assert_eq!(index.occurrence_marks("c.rs", 2, 8, "Mode"), Vec::new());
}

#[test]
fn rust_conditional_pair_pins_only_its_pattern_and_body() {
    let temp = temp_dir();
    let path = "modules.rs";
    let src = "fn build_modules() {
    if let Some(pair) = enums.resolve(raw, &mods, info) {
        spans.extend(pair);
    }
    while let Some(pair) = iter.next() {
        output.extend(pair);
    }
}";
    fs::write(temp.join(path), src).unwrap();
    let index = index_repo(&temp);
    let address = |line| {
        let column = value_col(line_text(src, line), "pair");
        index
            .symbol_address(path, line, column, "pair")
            .expect("pinnable pair")
    };
    for line in [2, 5] {
        let pin = address(line);
        assert_eq!(address(line + 1), pin);
        let marks = index.marks_for_address(path, &pin);
        assert_eq!(
            marks.iter().map(|m| m.line).collect::<Vec<_>>(),
            [line, line + 1]
        );
    }
    assert_ne!(address(2), address(5));
}

#[test]
fn grouped_import_starts_in_its_own_module() {
    let temp = temp_dir();
    let path = "src/lib.rs";
    temp.write(
        path,
        "\
mod a { pub enum Event { Stop(u8) } }
mod nested {
    mod a { pub enum Event { Stop(u32) } }
    use a::{Event};
    fn f() { let _ = Event::Stop(12345u32); }
}
",
    );
    let index = index_repo(&temp);
    let target = index.symbol_address(path, 3, 29, "Stop").unwrap();
    let list = index.references_for_address(&target).unwrap();
    assert_eq!(
        list.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [5]
    );
}

#[test]
fn grouped_self_alias_shadows_an_outer_enum() {
    let temp = temp_dir();
    let path = "src/lib.rs";
    temp.write(
        path,
        "\
mod a { pub enum Event { Stop(u8) } }
mod b { pub enum Event { Stop(u32) } }
use a::{Event as E};
fn f() {
    use crate::b::Event::{self as E, Stop};
    let _ = E::Stop(12345u32);
}
",
    );
    let index = index_repo(&temp);
    let target = index.symbol_address(path, 2, 25, "Stop").unwrap();
    assert_eq!(index.symbol_address(path, 6, 15, "Stop"), Some(target));
}

#[test]
fn grouped_import_links_tuple_variant_constructor_and_pattern() {
    let temp = temp_dir();
    temp.write("src/lib.rs", "mod pulls; enum Event { CancelChanges(u64) }");
    temp.write(
        "src/pulls/mod.rs",
        "\
mod view;
pub struct State;
pub enum Event { CancelChanges(u64) }
fn handle(e: Event) { match e { Event::CancelChanges(_) => {} } }
",
    );
    let path = "src/pulls/view.rs";
    temp.write(
        path,
        "\
use super::{State, Event};
fn loading_changes(_: &State, generation: u64) -> Option<Event> {
    true.then_some(Event::CancelChanges(generation))
}
fn other() {
    use crate::{Event};
    let _ = Event::CancelChanges(1);
}
",
    );
    let index = index_repo(&temp);
    let target = index
        .symbol_address("src/pulls/mod.rs", 3, 17, "CancelChanges")
        .unwrap();
    let list = index.references_for_address(&target).unwrap();
    assert_eq!(
        list.sites
            .iter()
            .map(|site| (site.path.as_str(), site.line))
            .collect::<Vec<_>>(),
        [("src/pulls/mod.rs", 4), (path, 3)]
    );
    assert_eq!(
        index.symbol_address(path, 3, 26, "CancelChanges"),
        Some(target)
    );
}

#[test]
fn grouped_enum_aliases_keep_their_module_and_scope() {
    let temp = temp_dir();
    let path = "src/lib.rs";
    temp.write(
        path,
        "\
mod a { pub enum Event { Stop } }
mod b { pub enum Event { Stop } }
use crate::{a::{Event as E}, b::{Event as Other}};
fn outer() {
    let _ = E::Stop;
    { use crate::b::{Event as E}; let _ = E::Stop; }
    let _ = Other::Stop;
}
",
    );
    let index = index_repo(&temp);
    for (line, expected) in [(1, vec![5]), (2, vec![6, 7])] {
        let address = index.symbol_address(path, line, 25, "Stop").unwrap();
        let list = index.references_for_address(&address).unwrap();
        assert_eq!(
            list.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn typed_parameter_links_field_to_imported_struct() {
    let temp = temp_dir();
    temp.write("src/lib.rs", "mod pulls; struct State { generation: u64 }");
    temp.write(
        "src/pulls/mod.rs",
        "mod view; pub enum Event {}\npub struct State { generation: u64 }",
    );
    let path = "src/pulls/view.rs";
    temp.write(
        path,
        "\
use super::{State, Event};
fn changed(s: &State) -> u64 {
    let value = s.generation;
    let s = unknown();
    value + s.generation
}
",
    );
    let index = index_repo(&temp);
    let target = index
        .symbol_address("src/pulls/mod.rs", 2, 19, "generation")
        .unwrap();
    assert_eq!(
        index.symbol_address(path, 3, 18, "generation").as_ref(),
        Some(&target)
    );
    assert_eq!(index.symbol_address(path, 5, 14, "generation"), None);
    let list = index.references_for_address(&target).unwrap();
    assert_eq!(
        list.sites
            .iter()
            .map(|site| (site.path.as_str(), site.line))
            .collect::<Vec<_>>(),
        [(path, 3)]
    );
}

#[test]
fn self_field_navigation_preserves_same_named_method_calls() {
    let temp = temp_dir();
    let path = "src/lib.rs";
    temp.write(
        path,
        r"struct Other { active: bool }
struct View<T> { active: T }
impl<T> View<T> {
    fn active(&self) -> &T { &self.active }
    fn check(&self) {
        struct Inner { active: bool }
        impl Inner {
            fn read(&self) -> bool { self.active }
        }
        self.active();
        let _ = &self.active;
    }
}
",
    );
    let index = index_repo(&temp);
    for (line, target) in [(4, 2), (8, 6), (10, 4), (11, 2)] {
        let text = index.line_text(path, line).unwrap();
        let byte_col = u32::try_from(text.rfind("active").unwrap()).unwrap();
        let jump = index
            .resolve_at_byte("active", path, line, byte_col)
            .unwrap();
        assert!(jump.unique);
        assert_eq!(jump.best.start_line, target);
    }
}

#[test]
fn field_binding_distinguishes_methods_and_shadowed_types() {
    let temp = temp_dir();
    let path = "src/lib.rs";
    temp.write(
        path,
        "\
struct A { generation: u64 }
struct B { generation: u64 }
impl B { fn generation(&self) {} }
fn change(s: &mut B) {
    s.generation = 1;
    s.generation();
}
fn generic<B>(s: &B) { let _ = s.generation; }
",
    );
    let index = index_repo(&temp);
    let target = index.symbol_address(path, 2, 11, "generation").unwrap();
    assert_eq!(
        index.symbol_address(path, 5, 6, "generation").as_ref(),
        Some(&target)
    );
    let list = index.references_for_address(&target).unwrap();
    assert_eq!(
        list.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [5]
    );
    assert_eq!(
        index
            .resolve_at_byte("generation", path, 6, 6)
            .unwrap()
            .best
            .start_line,
        3
    );
}

#[test]
fn parameter_type_module_alias_does_not_jump_to_hidden_module() {
    let temp = temp_dir();
    let path = "src/lib.rs";
    temp.write(
        path,
        "\
mod m;
mod other;
fn outer() {
    use crate::other as m;
    fn f(s: &m::State) { let _ = s.generation; }
}
",
    );
    for file in ["src/m.rs", "src/other.rs"] {
        temp.write(file, "pub struct State { pub generation: u64 }");
    }
    let index = index_repo(&temp);
    let expected = index
        .symbol_address("src/other.rs", 1, 24, "generation")
        .unwrap();
    assert_eq!(
        index.symbol_address(path, 5, 35, "generation"),
        Some(expected)
    );
}

#[test]
fn field_receiver_cannot_reuse_another_functions_parameter() {
    let temp = temp_dir();
    temp.write("src/a.rs", "pub struct A { pub generation: u64 }");
    temp.write(
        "src/b.rs",
        "pub struct B { pub generation: u64 } pub static VALUE: B = B { generation: 1 };",
    );
    let path = "src/lib.rs";
    temp.write(
        path,
        "\
mod a; mod b;
fn one(s: &a::A) {}
fn two() { use b::VALUE as s; let _ = s.generation; }
",
    );
    let index = index_repo(&temp);
    assert_eq!(index.symbol_address(path, 3, 41, "generation"), None);
}

#[test]
fn rust_call_paths_keep_qualified_callbacks_across_modules() {
    // A qualified callback can disappear before its defining file is indexed,
    // or get attributed to a different function with the same spelling.
    let temp = TempDir::with_files(
        "qualified-callback",
        &[
            ("src/lib.rs", "mod diff; mod ui;"),
            (
                "src/diff.rs",
                "pub fn parse(line: &str) -> usize { line.len() }",
            ),
            (
                "src/ui.rs",
                r"
use crate::diff;
fn parse(_: &str) -> usize { 0 }
fn index(patch: Option<&str>) {
    patch.map(crate::diff::parse);
    patch.map(super::diff::parse);
    patch.map(diff::parse);
    patch.map(self::parse);
}
",
            ),
        ],
    );
    let index = index_repo(&temp);
    let caller = symbol(&index, "index", "src/ui.rs");
    for (path, expected) in [
        (
            "src/diff.rs",
            vec!["crate::diff::parse", "super::diff::parse", "diff::parse"],
        ),
        ("src/ui.rs", vec!["self::parse"]),
    ] {
        let target = symbol(&index, "parse", path);
        let sites = super::sites_for_edge(&index, &caller.address, &target.address);
        assert_eq!(
            sites
                .iter()
                .map(|site| site.text.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            index.call_edge_kind(&caller.address, &target.address),
            super::CallEdgeKind::Value
        );
        let refs = index.references_for_address(&target.address).unwrap();
        assert_eq!(
            refs.sites
                .iter()
                .map(|site| site.access)
                .collect::<Vec<_>>(),
            vec![super::ReferenceAccess::Value; expected.len()]
        );
    }
}

#[test]
fn rust_call_paths_see_turbofish_without_calling_the_type_argument() {
    // An explicit type argument wraps the callee in a generic_function node.
    let temp = TempDir::with_files(
        "generic-calls",
        &[(
            "src/lib.rs",
            r"
struct Input;
fn build<T>() {}
impl Input {
    fn load<T>(&self) {}
    fn run(&self) {
        build::<Input>();
        self.load::<Input>();
        Some(build::<Input>);
    }
}
",
        )],
    );
    let index = index_repo(&temp);
    let caller = symbol(&index, "run", "src/lib.rs");
    for (name, expected) in [
        (
            "build",
            vec![super::ReferenceAccess::Call, super::ReferenceAccess::Value],
        ),
        ("load", vec![super::ReferenceAccess::Call]),
    ] {
        let target = symbol(&index, name, "src/lib.rs");
        let path = index.call_path_for(&target.address);
        assert!(path.chains.iter().any(|chain| chain_has(chain, caller)));
        assert_eq!(
            index.call_edge_kind(&caller.address, &target.address),
            super::CallEdgeKind::Direct
        );
        let refs = index.references_for_address(&target.address).unwrap();
        assert_eq!(
            refs.sites
                .iter()
                .map(|site| site.access)
                .collect::<Vec<_>>(),
            expected
        );
    }
    assert_eq!(index.call_path_for(&caller.address).callees.len(), 2);
}

#[test]
fn rust_call_paths_keep_enum_arguments_as_reads() {
    // A unit variant inside Some has the same path syntax as a callback.
    let temp = TempDir::with_files(
        "variant-argument",
        &[(
            "src/lib.rs",
            "enum Event { Retry }\nfn show() { let _ = Some(Event::Retry); }\nfn Retry() {}",
        )],
    );
    let index = index_repo(&temp);
    let variant = index
        .symbols
        .iter()
        .find(|item| item.name == "Retry" && item.is_field())
        .unwrap();
    let refs = index.references_for_address(&variant.address).unwrap();
    assert_eq!(refs.sites.len(), 1);
    assert_eq!(refs.sites[0].access, super::ReferenceAccess::Read);
    assert_eq!(refs.sites[0].enclosing, "show");
    assert!(index.textual_call_path("Retry").chains.is_empty());
}

#[test]
fn rust_call_paths_follow_the_innermost_module_alias() {
    // A block import can redirect a call away from the outer module.
    let temp = TempDir::with_files(
        "call-module-import",
        &[(
            "src/lib.rs",
            r"
mod api { pub fn show() {} }
mod view { pub fn show() {} }
fn run() {
    api::show();
    { use crate::view as api; api::show(); }
}
",
        )],
    );
    let index = index_repo(&temp);
    let caller = symbol(&index, "run", "src/lib.rs");
    for (module, line) in [("api", 5), ("view", 6)] {
        let target = function_named(&index, "show", "src/lib.rs", Some(module));
        let sites = super::sites_for_edge(&index, &caller.address, &target.address);
        assert_eq!(
            sites.iter().map(|s| s.line).collect::<Vec<_>>(),
            [line],
            "{module}"
        );
    }
}

#[test]
fn rust_call_paths_preserve_qualified_constant_reads() {
    // A qualified constant argument looks like a callback until its owner is known.
    let temp = TempDir::with_files(
        "qualified-constant",
        &[(
            "src/lib.rs",
            "const LIMIT: u8 = 1;\nfn run() { consume(crate::LIMIT); consume(external::LIMIT); }",
        )],
    );
    let index = index_repo(&temp);
    let limit = index
        .symbols
        .iter()
        .find(|item| item.name == "LIMIT" && item.kind == "const")
        .unwrap();
    let refs = index.references_for_address(&limit.address).unwrap();
    assert_eq!(refs.sites.len(), 1);
    assert_eq!(refs.sites[0].access, super::ReferenceAccess::Read);
    assert_eq!(refs.sites[0].start, "fn run() { consume(crate::".len());
    assert_eq!(refs.sites[0].enclosing, "run");
}

#[test]
fn rust_call_paths_follow_repeated_super_in_callbacks() {
    // A second super is a path segment even though it is a keyword.
    let temp = TempDir::with_files(
        "super-callback",
        &[(
            "src/lib.rs",
            "fn f() {}\nmod a { mod b { fn run() { consume(super::super::f); } } }",
        )],
    );
    let index = index_repo(&temp);
    let caller = symbol(&index, "run", "src/lib.rs");
    let target = symbol(&index, "f", "src/lib.rs");
    let sites = super::sites_for_edge(&index, &caller.address, &target.address);
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].text, "super::super::f");
    assert_eq!(
        index.call_edge_kind(&caller.address, &target.address),
        super::CallEdgeKind::Value
    );
}

#[test]
fn rust_call_paths_absolute_extern_skips_a_local_alias() {
    // A leading :: bypasses even a block-local alias for the same module spelling.
    let temp = TempDir::with_files(
        "absolute-extern",
        &[(
            "src/lib.rs",
            "mod local { pub mod mem { pub fn drop(_: u8) {} } }
fn run() {
    use crate::local as std;
    ::std::mem::drop(1);
    std::mem::drop(2);
}",
        )],
    );
    let index = index_repo(&temp);
    let caller = symbol(&index, "run", "src/lib.rs");
    let target = symbol(&index, "drop", "src/lib.rs");
    let sites = super::sites_for_edge(&index, &caller.address, &target.address);
    assert_eq!(sites.iter().map(|site| site.line).collect::<Vec<_>>(), [5]);
    let refs = index.references_for_address(&target.address).unwrap();
    assert_eq!(
        refs.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [5]
    );
}

#[test]
fn external_rust_calls_do_not_target_unrelated_free_functions() {
    // A repository's only "now" is unrelated to Instant::now. An unresolved
    // module must not pick a free function in the same file, either.
    let code = "use std::time::Instant;
fn read() {}
fn caller() {
    Instant::now();
    std::fs::read(\"input\");
}";
    let temp = TempDir::with_files(
        "foreign-qualifier",
        &[("src/lib.rs", code), ("src/auth.rs", "pub fn now() {}")],
    );
    let index = index_repo(&temp);
    let path = index.textual_call_path("caller");
    assert!(path.callees.is_empty(), "{:?}", path.callees);
    for (name, line, file) in [("now", 4, "src/auth.rs"), ("read", 5, "src/lib.rs")] {
        let target = symbol(&index, name, file);
        let refs = index.references_for_address(&target.address).unwrap();
        assert!(refs.sites.is_empty(), "{name}: {:?}", refs.sites);
        let text = index.line_text("src/lib.rs", line).unwrap();
        let col = value_col(text, name);
        assert!(
            index
                .resolve_at_byte(name, "src/lib.rs", line, col)
                .is_none(),
            "{name}"
        );
    }
}

#[test]
fn qualified_rust_calls_keep_their_owner_despite_a_free_function_collision() {
    // A same-named function in the calling file must not override an
    // associated function defined elsewhere.
    let code = "mod view;
use crate::view::Request;
fn row() {}
fn caller() {
    Request::row();
    crate::view::Request::row();
    let _ = Some(Request::row);
}";
    let temp = TempDir::with_files(
        "qualified-type",
        &[
            ("src/lib.rs", code),
            (
                "src/view.rs",
                "pub struct Request; impl Request { pub fn row() {} }",
            ),
        ],
    );
    let index = index_repo(&temp);
    let caller = symbol(&index, "caller", "src/lib.rs");
    let row = symbol(&index, "row", "src/view.rs");
    let sites = super::sites_for_edge(&index, &caller.address, &row.address);
    assert_eq!(sites.iter().map(|s| s.line).collect::<Vec<_>>(), [5, 6, 7]);
    let unrelated = symbol(&index, "row", "src/lib.rs");
    assert!(index.call_path_for(&unrelated.address).chains.is_empty());
    for line in [5, 6, 7] {
        let text = index.line_text("src/lib.rs", line).unwrap();
        let hit = index
            .resolve_at_byte("row", "src/lib.rs", line, value_col(text, "row"))
            .unwrap();
        assert!(hit.unique);
        assert_eq!(hit.best.address, row.address);
    }
}

#[test]
fn bare_rust_calls_inside_an_impl_do_not_recurse_into_the_method() {
    // The method and the helper have the same name. Only a qualified call
    // can refer back to the method.
    let code = "fn dependency() {}
struct Sources;
impl Sources {
    fn dependency(&self) {
        dependency();
    }
    fn run(&self) { self.dependency(); }
}";
    let temp = TempDir::with_files("method-helper", &[("src/lib.rs", code)]);
    let index = index_repo(&temp);
    let helper = function_named(&index, "dependency", "src/lib.rs", None);
    let method = function_named(&index, "dependency", "src/lib.rs", Some("Sources"));
    let refs = index.references_for_address(&helper.address).unwrap();
    assert_eq!(
        refs.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [5]
    );
    let refs = index.references_for_address(&method.address).unwrap();
    assert_eq!(
        refs.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [7]
    );
    let path = index.call_path_for(&method.address);
    assert_eq!(path.callees.len(), 1);
    assert_eq!(path.callees[0].address, helper.address);
    let hit = index
        .resolve_at_byte("dependency", "src/lib.rs", 5, 8)
        .unwrap();
    assert_eq!(hit.best.address, helper.address);
}

#[test]
fn unresolved_qualified_rust_callbacks_do_not_offer_a_local_function() {
    // A qualified callback can have no call edge and still incorrectly
    // fall back to the local name on a click or References lookup.
    let line = "fn run() { let _ = Some(std::time::Instant::now); }";
    let code = format!("fn now() {{}}\n{line}");
    let temp = TempDir::with_files("external-callback", &[("src/lib.rs", &code)]);
    let index = index_repo(&temp);
    let col = value_col(line, "now");
    assert!(index.resolve_at_byte("now", "src/lib.rs", 2, col).is_none());
    assert!(!index.offers_references("now", "src/lib.rs", Some(2), Some(col), NameRole::Value));
    assert!(index.textual_call_path("now").chains.is_empty());
}

#[test]
fn bare_rust_helper_honors_a_block_import() {
    // The imported function shadows the root helper inside the impl.
    let code = "fn load() {}
mod disk { pub fn load() {} }
struct S;
impl S {
    fn load() {
        use crate::disk::load;
        load();
    }
}";
    let temp = TempDir::with_files("imported-helper", &[("src/lib.rs", code)]);
    let index = index_repo(&temp);
    let imported = function_named(&index, "load", "src/lib.rs", Some("disk"));
    let method = function_named(&index, "load", "src/lib.rs", Some("S"));
    let path = index.call_path_for(&method.address);
    assert_eq!(path.callees.len(), 1);
    assert_eq!(path.callees[0].address, imported.address);
    let hit = index.resolve_at_byte("load", "src/lib.rs", 7, 8).unwrap();
    assert_eq!(hit.best.address, imported.address);
}

#[test]
fn rejected_rust_calls_are_eligible_for_semantic_lookup() {
    // The provisional bare-name edge hides this call from the initial queue.
    let src = "fn now() {} fn caller() { Instant::now(); }";
    let temp = TempDir::with_files("rejected-semantic", &[("src/lib.rs", src)]);
    let index = index_repo(&temp);
    let byte = u32::try_from(src.rfind("now").unwrap()).unwrap();
    assert!(
        index
            .semantic_queries()
            .iter()
            .any(|q| q.file == "src/lib.rs" && q.start == byte && q.name == "now")
    );
}

#[test]
fn rust_method_parameters_do_not_become_the_receiver() {
    // A first explicit parameter can share a method name with its enclosing
    // impl. Neither a turbofish nor a regular call should imply recursion.
    let src = "struct Source;
impl Source {
    fn parse(url: &str) {
        let _ = url.parse::<u32>();
    }
    fn len(&self, text: &str) -> usize {
        text.len()
    }
    fn size(&self) -> usize { self.len(\"\") }
}";
    let temp = TempDir::with_files("rust-first-parameter", &[("src/lib.rs", src)]);
    let index = index_repo(&temp);
    for (line, name, expected) in [(4, "parse", vec![]), (7, "len", vec![9])] {
        let target = symbol(&index, name, "src/lib.rs");
        let path = index.call_path_for(&target.address);
        assert!(path.callees.is_empty(), "{name}: {:?}", path.callees);
        let refs = index.references_for_address(&target.address).unwrap();
        assert_eq!(
            refs.sites.iter().map(|r| r.line).collect::<Vec<_>>(),
            expected
        );
        let text = index.line_text("src/lib.rs", line).unwrap();
        let col = u32::try_from(text.find(name).unwrap()).unwrap();
        assert!(
            index
                .resolve_at_byte(name, "src/lib.rs", line, col)
                .is_none()
        );
    }
}

#[test]
fn rust_first_parameter_does_not_call_another_files_impl() {
    // Matching impl names in different files must not turn str::get into
    // a call to a separate cache's get method.
    let temp = TempDir::with_files(
        "rust-cross-impl-parameter",
        &[
            (
                "src/lib.rs",
                "mod avatar; struct Cache; impl Cache { fn prefix(&self, id: &str) { id.get(..2); } }",
            ),
            (
                "src/avatar.rs",
                "struct Cache; impl Cache { fn get(&self) {} }",
            ),
        ],
    );
    let index = index_repo(&temp);
    let get = symbol(&index, "get", "src/avatar.rs");
    let callers = index.call_path_for(&get.address);
    assert!(callers.chains.is_empty(), "{:?}", callers.chains);
}

#[test]
fn rust_shadowed_owner_generic() {
    assert_no_owner_edge(
        "mod T { pub fn run() {} }
trait Job { fn run(); }
fn caller<T: Job>() { T::run(); }",
        "run",
    );
}

#[test]
fn rust_shadowed_owner_absolute_use() {
    assert_no_owner_edge(
        "mod mem { pub fn drop(_: u8) {} }
fn caller() { use ::std::mem; mem::drop(1u8); }",
        "drop",
    );
}

#[test]
fn rust_shadowed_owner_alias() {
    assert_no_owner_edge(
        "mod unrelated { pub struct Sources; impl Sources { pub fn new() -> Self { Self } } }
type Sources = std::collections::BTreeMap<String, String>;
fn caller() { let _ = Sources::new(); }",
        "new",
    );
}

fn assert_no_owner_edge(code: &str, name: &str) {
    let temp = TempDir::with_files("shadowed-owner", &[("src/lib.rs", code)]);
    let index = index_repo(&temp);
    let path = index.textual_call_path("caller");
    assert!(path.callees.is_empty(), "{:?}", path.callees);
    let line = u32::try_from(code.lines().count()).unwrap();
    let col = value_col(code.lines().last().unwrap(), name);
    assert!(
        index
            .resolve_at_byte(name, "src/lib.rs", line, col)
            .is_none()
    );
}

#[test]
fn rust_shadowed_owner_imported_type() {
    let code = "mod Request { pub fn row() {} }
mod view;
fn caller() { use crate::view::Request; Request::row(); }";
    let temp = TempDir::with_files(
        "shadowed-type",
        &[
            ("src/lib.rs", code),
            (
                "src/view.rs",
                "pub struct Request; impl Request { pub fn row() {} }",
            ),
        ],
    );
    let index = index_repo(&temp);
    let hit = index
        .resolve_at_byte(
            "row",
            "src/lib.rs",
            3,
            value_col(code.lines().last().unwrap(), "row"),
        )
        .unwrap();
    assert_eq!(
        hit.best.address,
        symbol(&index, "row", "src/view.rs").address
    );
}

#[test]
fn rust_shadowed_owner_absolute_variant() {
    let code = "mod fake { pub mod option { pub enum Option { Some(u8) } } }
fn caller() { use crate::fake as std; let _ = ::std::option::Option::Some(1); }";
    let temp = TempDir::with_files("absolute-variant", &[("src/lib.rs", code)]);
    let index = index_repo(&temp);
    let target = index
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Some")
        .unwrap();
    let refs = index.references_for_address(&target.address).unwrap();
    assert!(refs.sites.is_empty(), "{:?}", refs.sites);
}

#[test]
fn rust_shadowed_owner_private_parent_import() {
    let code = "mod a { pub fn work() {} }
use crate::a::work as task;
mod b { fn caller() { super::task(); let _ = Some(super::task); } }";
    let temp = TempDir::with_files("private-parent-import", &[("src/lib.rs", code)]);
    let index = index_repo(&temp);
    let work = symbol(&index, "work", "src/lib.rs");
    let refs = index.references_for_address(&work.address).unwrap();
    assert_eq!(refs.sites.iter().filter(|site| site.line == 3).count(), 2);
}

#[test]
fn rust_shadowed_owner_keeps_generic_impl() {
    let code = "struct Wrap<T>(T);
impl<T> Wrap<T> { fn new(v:T)->Self { Self(v) } }
fn caller(){ let _=Wrap::new(1); }";
    let temp = TempDir::with_files("generic-owner", &[("src/lib.rs", code)]);
    let index = index_repo(&temp);
    assert_eq!(index.textual_call_path("caller").callees.len(), 1);
}

#[test]
fn rust_shadowed_owner_keeps_split_impl() {
    let code = "mod methods;
struct Wrap;
fn caller(){ let _=Wrap::new(); }";
    let temp = TempDir::with_files(
        "split-owner",
        &[
            ("src/lib.rs", code),
            (
                "src/methods.rs",
                "use crate::Wrap; impl Wrap { pub fn new() -> Self { Self } }",
            ),
        ],
    );
    let index = index_repo(&temp);
    assert_eq!(index.textual_call_path("caller").callees.len(), 1);
}

#[test]
fn rust_shadowed_owner_grouped_absolute_use() {
    assert_no_owner_edge(
        "mod std { pub mod mem { pub fn drop(_: u8) {} } }
fn caller() { use {::std::mem}; mem::drop(1u8); }",
        "drop",
    );
}

#[test]
fn assertion_only_tests_reach_the_same_helper_as_direct_calls() {
    let temp = temp_dir();
    fs::write(
        temp.join("list.rs"),
        "
fn click() -> bool { true }
#[test] fn menu() { assert_eq!(click(), true); }
#[test] fn direct() { click(); }
fn quoted() { stringify!(click()); }
",
    )
    .unwrap();
    let index = index_repo(&temp);
    let click = symbol(&index, "click", "list.rs");
    let path = index.call_path_for(&click.address);
    assert_eq!(path.chains.len(), 2);
    for name in ["menu", "direct"] {
        let caller = symbol(&index, name, "list.rs");
        assert!(
            path.chains
                .iter()
                .any(|chain| chain_has(chain, caller) && chain_ends(chain, click))
        );
    }
}

#[test]
fn custom_macro_call_needs_semantic_confirmation() {
    let src = "macro_rules! verify { ($e:expr) => { assert!($e) } }
macro_rules! quote_only { ($e:expr) => { stringify!($e) } }
fn click() -> bool { true }
#[test] fn menu() { verify!(click /* comment */ ()); }
fn quoted() { quote_only!(click()); }
fn value() { let _ = click; }
";
    let temp = TempDir::with_files("custom-macro", &[("src/lib.rs", src)]);
    let mut index = index_repo_cached(&temp, None);
    let click = symbol(&index, "click", "src/lib.rs").clone();
    let menu = symbol(&index, "menu", "src/lib.rs").clone();
    assert!(index.call_path_for(&click.address).chains.is_empty());
    let candidates: Vec<_> = index
        .semantic_queries()
        .iter()
        .filter(|q| q.name == "click")
        .map(|q| q.start)
        .collect();
    let at = |needle| u32::try_from(src.find(needle).unwrap()).unwrap();
    let start = at("click /*");
    assert_eq!(candidates, [start, at("click());")]);
    let link = |byte| super::SemanticLink {
        file: "src/lib.rs".into(),
        start: byte,
        end: byte + 5,
        target_file: click.path.clone(),
        target_utf16: None,
        target_line: click.start_line,
        target_name: click.name.clone(),
    };
    index.replace_semantic(
        crate::analysis::AnalyzerKind::Rust,
        vec![link(start), link(at("click;"))],
    );
    let path = index.call_path_for(&click.address);
    assert_eq!(path.chains.len(), 1);
    assert!(chain_has(&path.chains[0], &menu));
    assert!(index.production_call_path(&path).chains.is_empty());
    assert_eq!(
        super::sites_for_edge(&index, &menu.address, &click.address).len(),
        1
    );
    let refs = index.references_for_address(&click.address).unwrap();
    assert_eq!(
        refs.sites
            .iter()
            .filter(|s| s.access == super::ReferenceAccess::Call)
            .map(|s| s.line)
            .collect::<Vec<_>>(),
        [4]
    );
    index.clear_semantic();
    assert!(index.call_path_for(&click.address).chains.is_empty());
}

#[test]
fn macro_queries_keep_generic_calls_and_skip_callback_values() {
    let src = "fn check<T>() -> bool { true }
fn run() { custom!(check::<Vec<u8>>(), check::<bool>, other::check::<u32>()); }
";
    let temp = TempDir::with_files("macro-generics", &[("src/lib.rs", src)]);
    let index = index_repo_cached(&temp, None);
    let offsets: Vec<_> = index
        .semantic_queries()
        .iter()
        .filter(|q| q.macro_call)
        .map(|q| q.start)
        .collect();
    let at = |needle| u32::try_from(src.find(needle).unwrap()).unwrap();
    assert_eq!(offsets, [at("check::<Vec"), at("check::<u32")]);
}

#[test]
fn semantic_queries_reach_calls_beyond_the_old_budget() {
    // A legacy environment setting must not silently omit later callers.
    if std::env::var("REVIEWABLE_RA_QUERY_LIMIT").as_deref() != Ok("4000") {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "symbols::tests::semantic_queries_reach_calls_beyond_the_old_budget",
            ])
            .env("REVIEWABLE_RA_QUERY_LIMIT", "4000")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let dir = temp_dir();
    dir.write(
        "a.rs",
        &format!(
            "struct A; impl A {{ fn update(&self) {{}} }}\nfn calls() {{ {} }}",
            "unknown().update();\n".repeat(4_001)
        ),
    );
    dir.write("z.rs", "fn last() { unknown().update(); }");
    let index = index_repo_cached(&dir, None);
    let calls = index.semantic_queries();
    assert!(
        calls.iter().any(|q| q.file == "z.rs" && q.name == "update"),
        "an early file starved a later unresolved method"
    );
    assert_eq!(calls.iter().filter(|q| q.name == "update").count(), 4_002);
}

#[test]
fn loop_bindings_only_collect_references_inside_the_loop() {
    for (path, src) in [
        (
            "a.go",
            "package a\nfunc f(item []int) {\nfor _, item := range item {\nread(item)\n}\nafter(item)\n}",
        ),
        (
            "a.swift",
            "func f(item: [Int]) {\nfor item in item where item > 0 {\nread(item)\n}\nafter(item)\n}",
        ),
        (
            "A.java",
            "class A { void f(int[] xs) {\nfor (int item : xs)\nread(item);\nfor (int item : xs) after(item);\n} }",
        ),
        (
            "a.js",
            "function f(item, xs) {\nfor (let item in xs) {\nread(item);\n}\nafter(item);\n}",
        ),
        (
            "a.ts",
            "function f(item: number, xs: number[]) {\nfor (const item of xs) {\nread(item);\n}\nafter(item);\n}",
        ),
    ] {
        let temp = temp_dir();
        temp.write(path, src);
        let index = index_repo_cached(&temp, None);
        let header = if path == "a.go" { 3 } else { 2 };
        let target = |line| {
            let col = value_col(line_text(src, line), "item");
            index
                .resolve_at_byte("item", path, line, col)
                .filter(|hit| hit.unique)
                .unwrap_or_else(|| panic!("missing item at {path} line {line}"))
                .best
        };
        let binding = target(header + 1);
        assert_eq!(binding.start_line, header, "{path}");
        assert_eq!(target(header).address, binding.address, "{path}");
        let refs = index.references_for_address(&binding.address).unwrap();
        let lines: Vec<_> = refs.sites.iter().map(|site| site.line).collect();
        if path == "a.swift" {
            assert_eq!(lines, [header, header + 1]);
        } else {
            assert_eq!(lines, [header + 1], "{path}");
        }
        if path != "A.java" {
            let outer = target(header - 1);
            assert_eq!(target(header + 3).address, outer.address, "{path}");
            if matches!(path, "a.swift" | "a.go") {
                let iterable = line_text(src, header)
                    .find("item {")
                    .or_else(|| line_text(src, header).find("item where"))
                    .unwrap();
                assert_eq!(
                    index
                        .resolve_at_byte("item", path, header, u32::try_from(iterable).unwrap())
                        .unwrap()
                        .best
                        .address,
                    outer.address
                );
            }
        }
    }
}

#[test]
fn go_range_assignment_and_bare_range_do_not_declare_names() {
    let temp = temp_dir();
    temp.write("a.go", "package a\nfunc f(xs []int, i int) {\nfor i = range xs { read(i) }\nfor range xs { read(xs) }\n}");
    let index = index_repo_cached(&temp, None);
    for name in ["xs", "i"] {
        let lines: Vec<_> = index
            .symbols
            .iter()
            .filter(|s| s.name == name)
            .map(|s| s.start_line)
            .collect();
        assert_eq!(lines, [2], "{name}");
    }
}

#[test]
fn java_bare_static_import_keeps_its_target_but_unknown_receivers_do_not() {
    let temp = temp_dir();
    temp.write(
        "Util.java",
        "package p; class Util { static void checkArgument() {} }",
    );
    let src = "package p; import static p.Util.checkArgument; class A { void f(Other obj) {\ncheckArgument();\nobj.checkArgument();\nUtil.checkArgument();\n} }";
    temp.write("A.java", src);
    let index = index_repo_cached(&temp, None);
    let lookup = |line| {
        let col = u32::try_from(line_text(src, line).find("checkArgument").unwrap()).unwrap();
        index.resolve_at_byte("checkArgument", "A.java", line, col)
    };
    assert_eq!(
        lookup(2).filter(|hit| hit.unique).unwrap().best.path,
        "Util.java"
    );
    assert!(lookup(3).is_none());
    assert_eq!(
        lookup(4).filter(|hit| hit.unique).unwrap().best.path,
        "Util.java"
    );
}

#[test]
fn navigation_evidence_java_owners_and_forwarded_overload() {
    let dir = temp_dir();
    let src = "class Outer {
 int value;
 Outer(Inner other){this.value = other.value;}
 class Inner {
 int value;
 void set(int value){this.value = value;}
 int get(){return value;}
 void pass(String s, String fmt, Object... args){
 pass(s, Block.of(fmt,args));
 }
 void pass(String s, Block code){}
 }
}";
    dir.write("Outer.java", src);
    let index = index_repo_cached(&dir, None);
    for (line, name, expected) in [
        (3, "other.value", 5),
        (6, "this.value", 5),
        (7, "value", 5),
        (9, "pass", 11),
    ] {
        let token = name.split('.').next_back().unwrap();
        let col =
            u32::try_from(line_text(src, line).find(name).unwrap() + name.len() - token.len())
                .unwrap();
        let hit = index
            .resolve_at_byte(token, "Outer.java", line, col)
            .unwrap();
        assert!(hit.unique);
        assert_eq!(hit.best.start_line, expected, "{line}");
        assert!(
            index
                .references_for_address(&hit.best.address)
                .unwrap()
                .sites
                .iter()
                .any(|s| s.line == line)
        );
    }
}

#[test]
fn navigation_evidence_go_package_qualifier_excludes_local_type() {
    let dir = temp_dir();
    let src = "package chi\nimport \"context\"\ntype Context struct{}\nfunc read(ctx context.Context) *Context { return nil }";
    dir.write("ctx.go", src);
    let index = index_repo_cached(&dir, None);
    assert!(index.resolve_at_byte("Context", "ctx.go", 4, 22).is_none());
    let hit = index.resolve_at_byte("Context", "ctx.go", 4, 32).unwrap();
    assert!(hit.unique);
    assert_eq!(
        index
            .references_for_address(&hit.best.address)
            .unwrap()
            .sites
            .len(),
        1
    );
}

#[test]
fn navigation_evidence_unqualified_member_receiver() {
    let dir = temp_dir();
    dir.write(
        "A.java",
        "class A { int value; class B {\nString value;\nint size(){return value.length();}\n} }",
    );
    let index = index_repo_cached(&dir, None);
    let target = index.resolve_at_byte("value", "A.java", 3, 18).unwrap();
    assert_eq!(target.best.start_line, 2);
}

#[test]
fn navigation_evidence_go_factory_receiver() {
    let dir = temp_dir();
    dir.write("ctx.go","package chi\ntype Context struct{}\nfunc makeCtx() *Context { return nil }\nfunc lookup() { if ctx := makeCtx(); ctx != nil {\nctx.lookup()\n} }\nfunc (c *Context) lookup() {}");
    let index = index_repo_cached(&dir, None);
    let hit = index.resolve_at_byte("lookup", "ctx.go", 5, 4).unwrap();
    assert!(hit.unique);
    assert_eq!(hit.best.start_line, 7);
    assert_eq!(
        index
            .references_for_address(&hit.best.address)
            .unwrap()
            .sites
            .len(),
        1
    );
}

#[test]
fn navigation_evidence_rejects_shadowed_factory() {
    let dir = temp_dir();
    dir.write("a.go","package a\ntype A struct{}\ntype B struct{}\nfunc makeCtx() *A {return nil}\nfunc (a *A) lookup() {}\nfunc (b *B) lookup() {}\nfunc run(makeCtx func() *B){ ctx:=makeCtx()\nctx.lookup() }");
    let index = index_repo_cached(&dir, None);
    assert!(
        !index
            .resolve_at_byte("lookup", "a.go", 8, 4)
            .is_some_and(|h| h.unique && h.best.start_line == 5)
    );
}
#[test]
fn navigation_evidence_java_ambiguous_recursion() {
    let dir = temp_dir();
    dir.write(
        "A.java",
        "class A {\nvoid f(String s){\nf(1); }\nvoid f(int n){} }",
    );
    let index = index_repo_cached(&dir, None);
    assert!(
        index
            .resolve_at_byte("f", "A.java", 3, 0)
            .is_some_and(|h| !h.unique && !h.alternatives.is_empty())
    );
}
#[test]
fn navigation_evidence_qualified_generic() {
    let dir = temp_dir();
    dir.write(
        "a.ts",
        "namespace API { export type T = string; }\nfunction run<T>(v: API.T, x: T) {}",
    );
    let index = index_repo_cached(&dir, None);
    assert!(
        index
            .resolve_at_byte("T", "a.ts", 2, 23)
            .is_none_or(|h| h.best.start_line != 2)
    );
}
#[test]
fn navigation_evidence_bare_callback_excludes_methods() {
    for path in ["a.js", "a.ts"] {
        let dir = temp_dir();
        dir.write(
            path,
            "class Other { parse(){} }\nfunction run(xs){ return xs.map(parse); }",
        );
        let index = index_repo_cached(&dir, None);
        let method = index.symbol_at(path, 1, "parse").unwrap();
        assert!(
            index
                .references_for_address(&method.address)
                .is_none_or(|r| r.sites.is_empty())
        );
    }
}

#[test]
fn rust_option_callers_resolve_plain_and_filtered_some_at_each_site() {
    let temp = TempDir::with_files(
        "option-callers",
        &[
            (
                "src/paint.rs",
                "struct Caller;
impl Caller { fn highlight(&self) {} }
struct Canvas;
impl Canvas {
    fn panel(&self, caller: Option<&Caller>) {
        if let Some(caller) = caller.filter(|_| true) {
            caller.highlight();
        }
    }
    fn rows(&self, caller: Option<&Caller>) {
        if let Some(caller) = caller {
            caller.highlight();
        }
        if let Some(caller) = caller.filter(|_| true) {
            caller.highlight();
        }
    }
}",
            ),
            ("src/code.rs", "fn highlight() {}"),
        ],
    );
    let index = &index_repo(&temp);
    let method = symbol(index, "highlight", "src/paint.rs");
    let unrelated = symbol(index, "highlight", "src/code.rs");
    let path = index.call_path_for(&method.address);
    for (name, lines) in [("panel", &[7][..]), ("rows", &[12, 15][..])] {
        let caller = symbol(index, name, "src/paint.rs");
        assert!(
            path.chains.iter().any(|chain| chain_has(chain, caller)),
            "missing {name} in {path:?}"
        );
        let sites = super::sites_for_edge(index, &caller.address, &method.address);
        assert_eq!(sites.iter().map(|s| s.line).collect::<Vec<_>>(), lines);
        assert_eq!(
            super::sites_for_edge(index, &caller.address, &unrelated.address),
            []
        );
    }
}

#[test]
fn rust_option_callers_do_not_guess_through_map_or_unrelated_patterns() {
    let temp = TempDir::with_files(
        "option-shadow",
        &[(
            "src/lib.rs",
            "struct Caller;
impl Caller { fn highlight(&self) {} }
struct Other;
impl Other { fn highlight(&self) {} }
fn changed(caller: Option<Caller>) {
    if let Some(caller) = caller.map(|_| Other) { caller.highlight(); }
}
fn shadowed(caller: Caller, other: Option<Other>) {
    if let Some(caller) = other { caller.highlight(); }
    caller.highlight();
}
fn unrelated(input: Result<Other, Caller>) {
    if let Ok(caller) = input { caller.highlight(); }
}",
        )],
    );
    let index = index_repo(&temp);
    let method = index
        .symbols
        .iter()
        .find(|s| s.name == "highlight" && s.start_line == 2)
        .unwrap();
    let path = index.call_path_for(&method.address);
    for name in ["changed", "unrelated"] {
        let caller = symbol(&index, name, "src/lib.rs");
        assert!(!path.chains.iter().any(|chain| chain_has(chain, caller)));
    }
    let shadowed = symbol(&index, "shadowed", "src/lib.rs");
    let sites = super::sites_for_edge(&index, &shadowed.address, &method.address);
    assert_eq!(sites.iter().map(|s| s.line).collect::<Vec<_>>(), [10]);
}

#[test]
fn rust_option_callers_do_not_unwrap_a_local_option_enum() {
    let temp = TempDir::with_files(
        "local-option",
        &[(
            "src/lib.rs",
            "struct Caller;
impl Caller { fn highlight(&self) {} }
struct Other;
impl Other { fn highlight(&self) {} }
enum Option<T> { Some(Other), None(T) }
use Option::Some;
fn custom(input: Option<Caller>) {
    if let Some(value) = input { value.highlight(); }
}
fn standard(input: std::option::Option<Caller>) {
    if let std::option::Option::Some(value) = input { value.highlight(); }
}",
        )],
    );
    let index = index_repo(&temp);
    let method = symbol(&index, "highlight", "src/lib.rs");
    let path = index.call_path_for(&method.address);
    let custom = symbol(&index, "custom", "src/lib.rs");
    let standard = symbol(&index, "standard", "src/lib.rs");
    assert!(
        !path.chains.iter().any(|chain| chain_has(chain, custom)),
        "{path:?}"
    );
    assert!(
        path.chains.iter().any(|chain| chain_has(chain, standard)),
        "{path:?}"
    );
}

#[test]
fn receiver_sites_borrowed_generic_payload() {
    assert_receiver_sites(
        "struct App<T>(T); impl<T> App<T> { fn apply(&self) {} }
fn run(value: Option<&App<u8>>) {
    if let Some(a) = value { a.apply(); }
}",
        &[("apply", &[3])],
    );
}

#[test]
fn fixture_text_does_not_navigate_to_a_real_method() {
    let path = "src/tests.rs";
    let src = r##"fn test() {
    let _ = "struct App;
async fn later() -> App { App }
fn run() { later(); }";
    let _ = r#"later"#;
    // later
    strip.later();
}"##;
    let dir = TempDir::with_files(
        "fixture",
        &[
            (path, src),
            (
                "src/history.rs",
                "struct Strip; impl Strip { fn later(&self) {} }",
            ),
        ],
    );
    let index = index_repo_cached(&dir, None);
    for (line, col) in [(3, 9), (4, 11), (5, 15), (6, 7)] {
        let role = index.role_at(path, line, col);
        assert_eq!(
            (
                index.shows_toolbar("later", path, Some(line), Some(col), role),
                index.offers_references("later", path, Some(line), Some(col), role),
                index.resolve_at_byte("later", path, line, col).is_some()
            ),
            (false, false, false),
            "line {line}"
        );
        assert_eq!(index.occurrence_marks(path, line, col, "later"), Vec::new());
    }
    assert!(index.shows_toolbar(
        "later",
        "src/history.rs",
        Some(1),
        Some(30),
        NameRole::Value
    ));
}

#[test]
fn template_navigation_only_resolves_interpolated_identifiers() {
    for (path, source) in [
        (
            "example.js",
            "function ping() {}\nconst s = `ping ${ping()}`;",
        ),
        ("example.py", "def ping(): pass\ns = f'ping {ping()}'"),
        ("example.rb", "def ping; end\ns = \"ping #{ping()}\""),
    ] {
        let dir = TempDir::with_files("interpolation", &[(path, source)]);
        let index = index_repo_cached(&dir, None);
        let line = source.lines().nth(1).unwrap();
        let text = u32::try_from(line.find("ping").unwrap()).unwrap();
        let call = u32::try_from(line.rfind("ping").unwrap()).unwrap();
        assert!(
            index.resolve_at_byte("ping", path, 2, text).is_none(),
            "{path}"
        );
        assert!(
            index.shows_toolbar("ping", path, Some(2), Some(call), NameRole::Value),
            "{path}"
        );
        assert!(
            index.offers_references("ping", path, Some(2), Some(call), NameRole::Value),
            "{path}"
        );
    }
}

#[test]
fn navigation_ignores_every_byte_inside_a_multibyte_character_literal() {
    let source = "fn later() {}\nfn render() { TextWrapping { max_rows: 1, break_anywhere: true, overflow_character: Some('…') }; later(); }";
    let dir = TempDir::with_files("utf8", &[("lib.rs", source)]);
    let index = index_repo_cached(&dir, None);
    let line = source.lines().nth(1).unwrap();
    let offset = u32::try_from(line.find('…').unwrap()).unwrap();
    for col in offset..offset + 3 {
        assert!(index.resolve_at_byte("later", "lib.rs", 2, col).is_none());
    }
    let call = u32::try_from(line.find("later").unwrap()).unwrap();
    assert!(index.resolve_at_byte("later", "lib.rs", 2, call).is_some());
}

#[test]
fn typed_function_value_keeps_navigation_on_its_annotation() {
    let path = "example.ts";
    let source = "type Handler = () => void;\nconst run: Handler = () => {};";
    let dir = TempDir::with_files("annotation", &[(path, source)]);
    let index = index_repo_cached(&dir, None);
    let hit = index.resolve_at_byte("Handler", path, 2, 11).unwrap();
    assert!(hit.unique);
    assert_eq!(hit.best.start_line, 1);
    assert!(index.offers_references("Handler", path, Some(2), Some(11), NameRole::Value));
}

#[test]
fn explicit_rust_import_selects_the_free_function_among_namesakes() {
    let root = TempDir::with_files(
        "imported-caller",
        &[
            ("src/lib.rs", "mod tools; mod other; mod calls;"),
            ("src/tools.rs", "pub fn git() {}"),
            ("src/other.rs", "pub fn git() {}"),
            (
                "src/calls.rs",
                "use crate::tools::git;
fn run() {
    git();
    git();
}
fn shadow(git: fn()) { git(); }
fn nested() { use crate::other::git; git(); }",
            ),
        ],
    );
    let index = index_repo(&root);
    for (file, expected, lines) in [
        ("src/tools.rs", "run", &[3, 4][..]),
        ("src/other.rs", "nested", &[7][..]),
    ] {
        let target = symbol(&index, "git", file);
        let path = index.call_path_for(&target.address);
        let caller = symbol(&index, expected, "src/calls.rs");
        assert_eq!(path.chains.len(), 1, "{path:?}");
        assert!(chain_has(&path.chains[0], caller), "{path:?}");
        let sites = super::sites_for_edge(&index, &caller.address, &target.address);
        assert_eq!(sites.iter().map(|s| s.line).collect::<Vec<_>>(), lines);
    }
}

#[test]
fn local_callable_items_shadow_an_import_alias() {
    let root = TempDir::with_files(
        "callable-items",
        &[
            (
                "src/lib.rs",
                "mod tools;
use crate::tools::run as ACTION;
fn other() {}
fn direct() { ACTION(); }
fn shadow() { const ACTION: fn() = other; ACTION(); }
fn global() { static ACTION: fn() = other; ACTION(); }",
            ),
            ("src/tools.rs", "pub fn run() {}"),
        ],
    );
    let index = index_repo(&root);
    let target = symbol(&index, "run", "src/tools.rs");
    let path = index.call_path_for(&target.address);
    assert_eq!(path.chains.len(), 1, "{path:?}");
    assert!(chain_has(
        &path.chains[0],
        symbol(&index, "direct", "src/lib.rs")
    ));
}

#[test]
fn rust_impl_references_link_to_the_type_declaration() {
    let path = "src/lib.rs";
    let dir = TempDir::with_files(
        "impl-reference",
        &[(path, "struct Document {}\nimpl Document {}\n")],
    );
    let index = index_repo_cached(&dir, None);
    let super::ReferenceLookup::Ready(list) =
        index.references_at("Document", path, Some(2), Some(5), NameRole::Value)
    else {
        panic!("expected references for Document");
    };
    assert_eq!((list.kind.as_str(), list.line), ("struct", 1));
    assert_eq!(
        index.symbol_address(path, 2, 5, "Document").as_deref(),
        Some(list.address.as_str())
    );
}

#[test]
fn rust_associated_constants_resolve_arguments_and_reads_by_owner() {
    let dir = temp_dir();
    dir.write("src/lib.rs", "mod interaction; mod toolbar; mod story;");
    dir.write(
        "src/interaction.rs",
        r"pub struct ExplainTarget;
impl ExplainTarget {
    pub(crate) const SYMBOL: Self = Self;
}
fn local() { consume(ExplainTarget::SYMBOL); }
",
    );
    dir.write(
        "src/toolbar.rs",
        r"pub(crate) use crate::interaction::ExplainTarget;
struct Other;
impl Other { const SYMBOL: Self = Self; }
fn read() { let _ = ExplainTarget::SYMBOL; }
fn unrelated() { consume(Other::SYMBOL); }
mod tests {
    fn nested() { consume(super::ExplainTarget::SYMBOL); }
}
",
    );
    dir.write(
        "src/story.rs",
        "fn story() { consume(crate::toolbar::ExplainTarget::SYMBOL); }",
    );
    let index = index_repo(&dir);
    let super::ReferenceLookup::Ready(list) = index.references_at(
        "SYMBOL",
        "src/interaction.rs",
        Some(3),
        Some(21),
        NameRole::Value,
    ) else {
        panic!("expected references for ExplainTarget::SYMBOL");
    };
    assert_eq!((list.kind.as_str(), list.line), ("const", 3));
    assert_eq!(
        list.sites
            .iter()
            .map(|site| (site.path.as_str(), site.line, site.access))
            .collect::<Vec<_>>(),
        [
            ("src/interaction.rs", 5, super::ReferenceAccess::Read),
            ("src/story.rs", 1, super::ReferenceAccess::Read),
            ("src/toolbar.rs", 4, super::ReferenceAccess::Read),
            ("src/toolbar.rs", 7, super::ReferenceAccess::Read),
        ]
    );
}

#[test]
fn rust_associated_constant_does_not_claim_unknown_owners() {
    let dir = temp_dir();
    dir.write(
        "src/lib.rs",
        r"struct Config;
impl Config {
    const LIMIT: usize = 1;
    fn value() -> usize { Self::LIMIT }
}
fn read() -> usize { Config::LIMIT }
fn unrelated() -> usize { external::Config::LIMIT }
",
    );
    let index = index_repo(&dir);
    let constant = index.symbol_at("src/lib.rs", 3, "LIMIT").unwrap();
    let refs = index.references_for_address(&constant.address).unwrap();
    assert_eq!(
        refs.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [4, 6]
    );
}

#[test]
fn rust_associated_constants_keep_generic_impl_reads() {
    let dir = temp_dir();
    dir.write(
        "src/lib.rs",
        r"struct Wrap<T>(T);
impl<T> Wrap<T> {
    const LIMIT: usize = 1;
    fn read() -> usize { Self::LIMIT }
    fn pass() { consume(Self::LIMIT); }
}
fn outside() -> usize { Wrap::<u8>::LIMIT }
",
    );
    let index = index_repo(&dir);
    let constant = index.symbol_at("src/lib.rs", 3, "LIMIT").unwrap();
    let refs = index.references_for_address(&constant.address).unwrap();
    assert_eq!(
        refs.sites.iter().map(|site| site.line).collect::<Vec<_>>(),
        [4, 5, 7]
    );
}

#[test]
fn rust_associated_constant_argument_displaces_a_shadowed_function() {
    let dir = temp_dir();
    dir.write(
        "src/lib.rs",
        r"mod origin;
struct Config;
impl Config { fn LIMIT() {} }
fn caller() { use crate::origin::Remote as Config; consume(Config::LIMIT); }
",
    );
    dir.write(
        "src/origin.rs",
        "pub struct Remote; impl Remote { pub const LIMIT: u8 = 1; }",
    );
    let index = index_repo(&dir);
    let constant = index.symbol_at("src/origin.rs", 1, "LIMIT").unwrap();
    let refs = index.references_for_address(&constant.address).unwrap();
    assert_eq!(
        refs.sites
            .iter()
            .map(|s| (s.line, s.access))
            .collect::<Vec<_>>(),
        [(4, super::ReferenceAccess::Read)]
    );
    let unrelated = symbol(&index, "LIMIT", "src/lib.rs");
    assert!(index.call_path_for(&unrelated.address).chains.is_empty());
}

#[test]
fn rust_associated_constants_do_not_claim_specialized_methods() {
    let dir = temp_dir();
    dir.write(
        "src/lib.rs",
        r"struct Wrap<T>(T);
impl Wrap<u8> { const LIMIT: u8 = 1; }
impl Wrap<u16> { fn LIMIT() {} }
fn run() { Wrap::<u16>::LIMIT(); }
",
    );
    let index = index_repo(&dir);
    let constant = index.symbol_at("src/lib.rs", 2, "LIMIT").unwrap();
    let refs = index.references_for_address(&constant.address).unwrap();
    assert!(refs.sites.is_empty(), "{:?}", refs.sites);
}
