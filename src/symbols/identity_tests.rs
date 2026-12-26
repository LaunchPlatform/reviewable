//! Programs whose call graphs fail if two symbols that share a display name
//! become one node.
//!
//! Each language is its own tree. A list that is merely non-empty is not a
//! passing result: callers, callees, and diagram endpoints are addresses.

use std::collections::HashSet;

use crate::graph::diagram;
use crate::symbols::CallPath;
use crate::symbols::Symbol;
use crate::symbols::SymbolIndex;
use crate::symbols::index_repo;
use crate::symbols::sites_for_edge;
use crate::test_support::TempDir;

fn write_tree(label: &str, files: &[(&str, &str)]) -> TempDir {
    TempDir::with_files(&format!("id-{label}"), files)
}

fn functions<'a>(index: &'a SymbolIndex, name: &str) -> Vec<&'a Symbol> {
    index
        .symbols
        .iter()
        .filter(|symbol| symbol.name == name && symbol.kind == "function")
        .collect()
}

fn require<'a>(funcs: &[&'a Symbol], path: &str, address_has: &str) -> &'a Symbol {
    funcs
        .iter()
        .copied()
        .find(|symbol| symbol.path == path && symbol.address.contains(address_has))
        .unwrap_or_else(|| {
            let have: Vec<_> = funcs
                .iter()
                .map(|symbol| format!("{} {}", symbol.path, symbol.address))
                .collect();
            panic!("missing {path} containing {address_has}, have {have:?}")
        })
}

fn direct_callers(path: &CallPath) -> Vec<String> {
    let mut found = Vec::new();
    for chain in &path.chains {
        let Some(caller) = chain.iter().rev().nth(1) else {
            continue;
        };
        if !found.contains(&caller.address) {
            found.push(caller.address.clone());
        }
    }
    found.sort();
    found
}

fn callee_addresses(path: &CallPath) -> Vec<String> {
    let mut found: Vec<String> = path
        .callees
        .iter()
        .map(|site| site.address.clone())
        .collect();
    found.sort();
    found.dedup();
    found
}

fn addresses_of(symbols: &[&Symbol]) -> Vec<String> {
    let mut found: Vec<String> = symbols
        .iter()
        .map(|symbol| symbol.address.clone())
        .collect();
    found.sort();
    found
}

fn assert_callers(path: &CallPath, expected: &[&Symbol]) {
    assert_eq!(
        direct_callers(path),
        addresses_of(expected),
        "callers of {} {}",
        path.target,
        path.address
    );
}

fn assert_callees(path: &CallPath, expected: &[&Symbol]) {
    assert_eq!(
        callee_addresses(path),
        addresses_of(expected),
        "callees of {} {}",
        path.target,
        path.address
    );
}

fn assert_one_symbol(index: &SymbolIndex, path: &CallPath, target: &Symbol, outsiders: &[&Symbol]) {
    assert_eq!(path.address, target.address);
    assert!(path.address.contains("#sym/"), "{}", path.address);
    for chain in &path.chains {
        assert_eq!(
            chain.last().map(|site| site.address.as_str()),
            Some(target.address.as_str()),
            "chain for {} does not end on that address: {chain:?}",
            target.address
        );
    }
    let banned: HashSet<&str> = outsiders
        .iter()
        .map(|symbol| symbol.address.as_str())
        .collect();
    for chain in &path.chains {
        for site in chain {
            assert!(
                !banned.contains(site.address.as_str()),
                "{} pulled in {}",
                target.address,
                site.address
            );
        }
    }
    for site in &path.callees {
        assert!(
            !banned.contains(site.address.as_str()),
            "callee {} is not {}",
            site.address,
            target.address
        );
    }
    let drawn = diagram(path, index);
    assert!(
        drawn.nodes.iter().any(|node| node.id == target.address),
        "diagram dropped {}",
        target.address
    );
    assert!(
        drawn
            .nodes
            .iter()
            .all(|node| node.id.contains("#sym/") && !banned.contains(node.id.as_str())),
        "diagram nodes {:?} banned {banned:?}",
        drawn.nodes.iter().map(|node| &node.id).collect::<Vec<_>>()
    );
    assert!(
        drawn.edges.iter().all(|edge| {
            !banned.contains(edge.from.as_str()) && !banned.contains(edge.to.as_str())
        }),
        "diagram edges mixed an outsider: {:?}",
        drawn.edges
    );
}

fn assert_two_visits(index: &SymbolIndex, path: &CallPath, target: &Symbol) {
    let drawn = diagram(path, index);
    let visits: Vec<_> = drawn
        .nodes
        .iter()
        .filter(|node| node.id == target.address)
        .collect();
    assert_eq!(
        visits.len(),
        2,
        "a recursive visit is one address and two nodes, got {:?}",
        visits.iter().map(|node| &node.id).collect::<Vec<_>>()
    );
    assert_ne!(
        (visits[0].x, visits[0].y),
        (visits[1].x, visits[1].y),
        "the two visits of {} collapsed",
        target.address
    );
}

fn assert_name_does_not_merge(index: &SymbolIndex, name: &str) {
    let path = index.textual_call_path(name);
    let count = functions(index, name).len();
    assert!(
        count > 1,
        "{name} needs several functions for this check, got {count}"
    );
    assert_eq!(path.definitions, count);
    assert!(
        path.chains.is_empty() && path.callees.is_empty() && path.address.is_empty(),
        "textual_call_path({name}) merged {count} addresses: {path:?}"
    );
}

/// Reference sites the extractor recorded, including reads.
fn uses(lang: &str, src: &str, name: &str) -> Vec<(String, u8)> {
    let language = reviewable_model::by_id(lang).expect(lang);
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language.grammar()).expect("grammar");
    let file = reviewable_model::extract_with(&mut parser, language, src)
        .expect("parsed")
        .file;
    let mut rows = Vec::new();
    for site in &file.sites {
        if file.strings.get(crate::idx(site.name)).map(String::as_str) != Some(name) {
            continue;
        }
        let origin = file
            .symbols
            .get(crate::idx(site.origin))
            .and_then(|symbol| file.strings.get(crate::idx(symbol.name)))
            .cloned()
            .unwrap_or_default();
        rows.push((origin, site.ref_kind));
    }
    rows
}

fn assert_value_is_not_a_call(lang: &str, src: &str, name: &str, value_fn: &str, call_fn: &str) {
    let expected = if matches!(lang, "typescript" | "javascript") {
        reviewable_model::model::REF_VALUE
    } else {
        reviewable_model::model::REF_READ
    };
    let rows = uses(lang, src, name);
    assert!(
        rows.iter()
            .any(|(origin, kind)| origin == call_fn && *kind == reviewable_model::model::REF_CALL),
        "{lang} {call_fn} should record a direct call of {name}, got {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(origin, kind)| origin == value_fn && *kind == expected),
        "{lang} {value_fn} passes {name} by value. Expected {expected:?}, got {rows:?}"
    );
    assert!(
        rows.iter()
            .all(|(origin, kind)| origin != value_fn || *kind != reviewable_model::model::REF_CALL),
        "{lang} {value_fn} must not record a call edge for {name}, got {rows:?}"
    );
}

fn assert_dynamic_unresolved(lang: &str, src: &str, name: &str, dynamic_fn: &str) {
    let rows = uses(lang, src, name);
    assert!(
        rows.iter().all(
            |(origin, kind)| origin != dynamic_fn || *kind != reviewable_model::model::REF_CALL
        ),
        "{dynamic_fn} is an unresolvable dynamic call (computed property, getattr, or subscript). It must not bind to a function named {name}. {lang} recorded {rows:?}"
    );
}

fn assert_distinct(symbols: &[&Symbol]) {
    let mut seen = HashSet::new();
    for symbol in symbols {
        assert!(
            symbol.address.contains("#sym/"),
            "address is the parent chain and name byte, got {}",
            symbol.address
        );
        assert!(
            seen.insert(symbol.address.as_str()),
            "two symbols collapsed to {}",
            symbol.address
        );
    }
}

fn ref_is_not_the_definition(index: &SymbolIndex, caller: &Symbol, target: &Symbol) {
    let sites = sites_for_edge(index, &caller.address, &target.address);
    assert!(
        !sites.is_empty(),
        "no call site from {} to {}",
        caller.address,
        target.address
    );
    assert!(target.address.contains("#sym/"));
    for site in &sites {
        assert!(
            site.address.contains("#ref@"),
            "a call use is a reference address, got {}",
            site.address
        );
        assert_ne!(site.address, target.address);
        assert_ne!(site.address, caller.address);
    }
}

const RUST_HOST: &str = "\
struct Host;
impl Host {
    fn show(&self) {}
    fn paint(&self) {
        self.show();
    }
}
struct Window;
impl Window {
    fn show(&self) {}
    fn picker_window(&self) {
        self.show();
    }
}
fn show() {
    show();
}
fn bare() {
    show();
}
fn typed() {
    Host::show();
}
fn passed() {
    let _kept = show;
}
fn shadowed() {
    let show = 1;
    show();
}
mod inner {
    pub fn show() {}
    pub fn run() {
        show();
    }
}
fn foreign() {
    let panel = 1;
    panel.show();
}
";

const RUST_FIND: &str = "\
pub fn show() {
    marker();
}
fn marker() {}
fn show_open() {
    show();
}
fn collect_find_events() {
    super::show();
}
";

#[test]
fn rust_show_graphs_keep_each_address() {
    let host = RUST_HOST;
    let find = RUST_FIND;
    assert_value_is_not_a_call("rust", host, "show", "passed", "bare");
    let temp = write_tree("rust", &[("host.rs", host), ("find.rs", find)]);
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let host_free = require(&shows, "host.rs", "#sym/fn:show@");
    let host_method = require(&shows, "host.rs", "/impl:Host@");
    let window = require(&shows, "host.rs", "/impl:Window@");
    let nested = require(&shows, "host.rs", "/mod:inner@");
    let find_show = require(&shows, "find.rs", "#sym/fn:show@");
    assert_distinct(&[host_free, host_method, window, nested, find_show]);
    assert!(!host_free.address.contains("/impl:") && !host_free.address.contains("/mod:"));
    let paint = require(&functions(&index, "paint"), "host.rs", "/impl:Host@");
    let picker = require(
        &functions(&index, "picker_window"),
        "host.rs",
        "/impl:Window@",
    );
    let bare = require(&functions(&index, "bare"), "host.rs", "#sym/fn:bare@");
    let typed = require(&functions(&index, "typed"), "host.rs", "#sym/fn:typed@");
    let passed = require(&functions(&index, "passed"), "host.rs", "#sym/fn:passed@");
    let shadowed = require(
        &functions(&index, "shadowed"),
        "host.rs",
        "#sym/fn:shadowed@",
    );
    let run = require(&functions(&index, "run"), "host.rs", "/mod:inner@");
    let foreign = require(&functions(&index, "foreign"), "host.rs", "#sym/fn:foreign@");
    let show_open = require(
        &functions(&index, "show_open"),
        "find.rs",
        "#sym/fn:show_open@",
    );
    let collect = require(
        &functions(&index, "collect_find_events"),
        "find.rs",
        "#sym/fn:collect_find_events@",
    );
    let marker = require(&functions(&index, "marker"), "find.rs", "#sym/fn:marker@");
    let outsiders = [host_method, window, nested, find_show];
    let free_path = index.call_path_for(&host_free.address);
    assert_one_symbol(&index, &free_path, host_free, &outsiders);
    assert_callers(&free_path, &[host_free, bare]);
    assert_callees(&free_path, &[host_free]);
    assert_two_visits(&index, &free_path, host_free);
    for skipped in [
        passed, shadowed, foreign, paint, picker, run, show_open, collect,
    ] {
        assert!(
            !direct_callers(&free_path).contains(&skipped.address),
            "{} is not a caller of the root show",
            skipped.name
        );
    }
    let method_path = index.call_path_for(&host_method.address);
    assert_one_symbol(
        &index,
        &method_path,
        host_method,
        &[host_free, window, nested, find_show],
    );
    assert_callers(&method_path, &[paint, typed]);
    assert_callees(&method_path, &[]);
    let window_path = index.call_path_for(&window.address);
    assert_one_symbol(
        &index,
        &window_path,
        window,
        &[host_free, host_method, nested, find_show],
    );
    assert_callers(&window_path, &[picker]);
    let nested_path = index.call_path_for(&nested.address);
    assert_one_symbol(
        &index,
        &nested_path,
        nested,
        &[host_free, host_method, window, find_show],
    );
    assert_callers(&nested_path, &[run]);
    let find_path = index.call_path_for(&find_show.address);
    assert_one_symbol(
        &index,
        &find_path,
        find_show,
        &[host_free, host_method, window, nested],
    );
    assert_callers(&find_path, &[show_open, collect]);
    assert_callees(&find_path, &[marker]);
    ref_is_not_the_definition(&index, show_open, find_show);
    assert_name_does_not_merge(&index, "show");
}

const PYTHON_UI: &str = "\
def show():
    show()

def bare():
    show()

def passed(cb):
    cb(show)

def shadowed():
    show = 1
    show()

class Ui:
    def show(self):
        return 1

class Host:
    def show(self):
        return 1

    def paint(self, ui):
        self.show()
        ui.show()

def dynamic(obj, name):
    getattr(obj, \"show\")()
    getattr(obj, name)()
    obj[name]()
";

const PYTHON_OTHER: &str = "\
def show():
    return 1

def other():
    show()
";

#[test]
fn python_show_graphs_keep_each_address() {
    let ui = PYTHON_UI;
    assert_value_is_not_a_call("python", ui, "show", "passed", "bare");
    assert_dynamic_unresolved("python", ui, "show", "dynamic");
    let temp = write_tree("python", &[("ui.py", ui), ("other.py", PYTHON_OTHER)]);
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let free = require(&shows, "ui.py", "#sym/fn:show@");
    let ui_method = require(&shows, "ui.py", "/class:Ui@");
    let host = require(&shows, "ui.py", "/class:Host@");
    let other_show = require(&shows, "other.py", "#sym/fn:show@");
    assert_distinct(&[free, ui_method, host, other_show]);
    assert!(!free.address.contains("/class:"));
    let bare = require(&functions(&index, "bare"), "ui.py", "#sym/fn:bare@");
    let passed = require(&functions(&index, "passed"), "ui.py", "#sym/fn:passed@");
    let shadowed = require(&functions(&index, "shadowed"), "ui.py", "#sym/fn:shadowed@");
    let paint = require(&functions(&index, "paint"), "ui.py", "/class:Host@");
    let dynamic = require(&functions(&index, "dynamic"), "ui.py", "#sym/fn:dynamic@");
    let other = require(&functions(&index, "other"), "other.py", "#sym/fn:other@");
    let free_path = index.call_path_for(&free.address);
    assert_one_symbol(&index, &free_path, free, &[ui_method, host, other_show]);
    assert_callers(&free_path, &[free, bare]);
    assert_callees(&free_path, &[free]);
    assert_two_visits(&index, &free_path, free);
    for skipped in [passed, shadowed, paint, dynamic, other] {
        assert!(!direct_callers(&free_path).contains(&skipped.address));
    }
    let host_path = index.call_path_for(&host.address);
    assert_one_symbol(&index, &host_path, host, &[free, ui_method, other_show]);
    assert_callers(&host_path, &[paint]);
    assert_callees(&host_path, &[]);
    let ui_path = index.call_path_for(&ui_method.address);
    assert_one_symbol(&index, &ui_path, ui_method, &[free, host, other_show]);
    assert_callers(&ui_path, &[]);
    let other_path = index.call_path_for(&other_show.address);
    assert_one_symbol(&index, &other_path, other_show, &[free, ui_method, host]);
    assert_callers(&other_path, &[other]);
    ref_is_not_the_definition(&index, bare, free);
    assert_name_does_not_merge(&index, "show");
}

const JS_UI: &str = "\
function show() {
  show();
}
function bare() {
  show();
}
function passed(cb) {
  cb(show);
}
function shadowed() {
  let show = 1;
  show();
}
class Ui {
  show() {}
}
class Host {
  show() {}
  paint(ui) {
    this.show();
    ui.show();
  }
}
function dynamic(obj, key) {
  obj[key]();
  obj[\"show\"]();
  obj[show]();
}
";

const JS_OTHER: &str = "\
function show() {}
function other() {
  show();
}
";

#[test]
fn javascript_show_graphs_keep_each_address() {
    let ui = JS_UI;
    assert_value_is_not_a_call("javascript", ui, "show", "passed", "bare");
    assert_dynamic_unresolved("javascript", ui, "show", "dynamic");
    let temp = write_tree("javascript", &[("ui.js", ui), ("other.js", JS_OTHER)]);
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let free = require(&shows, "ui.js", "#sym/fn:show@");
    let ui_method = require(&shows, "ui.js", "/class:Ui@");
    let host = require(&shows, "ui.js", "/class:Host@");
    let other_show = require(&shows, "other.js", "#sym/fn:show@");
    assert_distinct(&[free, ui_method, host, other_show]);
    let bare = require(&functions(&index, "bare"), "ui.js", "#sym/fn:bare@");
    let passed = require(&functions(&index, "passed"), "ui.js", "#sym/fn:passed@");
    let shadowed = require(&functions(&index, "shadowed"), "ui.js", "#sym/fn:shadowed@");
    let paint = require(&functions(&index, "paint"), "ui.js", "/class:Host@");
    let dynamic = require(&functions(&index, "dynamic"), "ui.js", "#sym/fn:dynamic@");
    let other = require(&functions(&index, "other"), "other.js", "#sym/fn:other@");
    let free_path = index.call_path_for(&free.address);
    assert_one_symbol(&index, &free_path, free, &[ui_method, host, other_show]);
    assert_callers(&free_path, &[free, bare, passed]);
    assert_callees(&free_path, &[free]);
    assert_two_visits(&index, &free_path, free);
    for skipped in [shadowed, paint, dynamic, other] {
        assert!(!direct_callers(&free_path).contains(&skipped.address));
    }
    let host_path = index.call_path_for(&host.address);
    assert_one_symbol(&index, &host_path, host, &[free, ui_method, other_show]);
    assert_callers(&host_path, &[paint]);
    let ui_path = index.call_path_for(&ui_method.address);
    assert_one_symbol(&index, &ui_path, ui_method, &[free, host, other_show]);
    assert_callers(&ui_path, &[]);
    let other_path = index.call_path_for(&other_show.address);
    assert_one_symbol(&index, &other_path, other_show, &[free, ui_method, host]);
    assert_callers(&other_path, &[other]);
    ref_is_not_the_definition(&index, other, other_show);
    assert_name_does_not_merge(&index, "show");
}

const TS_METHODS: &str = "\
function show(): void {
  show();
}
function bare(): void {
  show();
}
function passed(cb: (fn: () => void) => void): void {
  cb(show);
}
function shadowed(): void {
  let show = 1;
  show();
}
class Ui {
  show(): void {}
}
class Host {
  show(): void {}
  paint(ui: Ui): void {
    this.show();
    ui.show();
  }
}
function dynamic(obj: Record<string, () => void>, key: string): void {
  obj[key]();
  obj[\"show\"]();
  obj[show]();
}
";

const TS_OVERLOADS: &str = "\
function show(n: number): void;
function show(s: string): void;
function show(value: number | string): void {}
function run(): void {
  show(1);
}
";

const TS_OTHER: &str = "\
function show(): void {}
function other(): void {
  show();
}
";

#[test]
fn typescript_overloads_do_not_collapse_show() {
    let methods = TS_METHODS;
    assert_value_is_not_a_call("typescript", methods, "show", "passed", "bare");
    assert_dynamic_unresolved("typescript", methods, "show", "dynamic");
    let temp = write_tree(
        "typescript",
        &[
            ("methods.ts", methods),
            ("overloads.ts", TS_OVERLOADS),
            ("other.ts", TS_OTHER),
        ],
    );
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let passed = require(
        &functions(&index, "passed"),
        "methods.ts",
        "#sym/fn:passed@",
    );
    let free = require(&shows, "methods.ts", "#sym/fn:show@");
    let ui_method = require(&shows, "methods.ts", "/class:Ui@");
    let host = require(&shows, "methods.ts", "/class:Host@");
    let other_show = require(&shows, "other.ts", "#sym/fn:show@");
    let overloads: Vec<&Symbol> = shows
        .iter()
        .copied()
        .filter(|symbol| symbol.path == "overloads.ts")
        .collect();
    assert!(
        overloads.len() >= 2,
        "TypeScript overload signatures stay separate symbols, got {:?}",
        overloads
            .iter()
            .map(|symbol| &symbol.address)
            .collect::<Vec<_>>()
    );
    assert_distinct(
        &shows
            .iter()
            .copied()
            .filter(|symbol| {
                symbol.path == "methods.ts"
                    || symbol.path == "other.ts"
                    || symbol.path == "overloads.ts"
            })
            .collect::<Vec<_>>(),
    );
    let bare = require(&functions(&index, "bare"), "methods.ts", "#sym/fn:bare@");
    let paint = require(&functions(&index, "paint"), "methods.ts", "/class:Host@");
    let dynamic = require(
        &functions(&index, "dynamic"),
        "methods.ts",
        "#sym/fn:dynamic@",
    );
    let run = require(&functions(&index, "run"), "overloads.ts", "#sym/fn:run@");
    let other = require(&functions(&index, "other"), "other.ts", "#sym/fn:other@");
    let mut outsiders = vec![ui_method, host, other_show];
    outsiders.extend(overloads.iter().copied());
    let free_path = index.call_path_for(&free.address);
    assert_one_symbol(&index, &free_path, free, &outsiders);
    assert_callers(&free_path, &[free, bare, passed]);
    assert_callees(&free_path, &[free]);
    assert_two_visits(&index, &free_path, free);
    assert!(!direct_callers(&free_path).contains(&dynamic.address));
    let host_path = index.call_path_for(&host.address);
    assert_callers(&host_path, &[paint]);
    let mut host_outsiders = vec![free, ui_method, other_show];
    host_outsiders.extend(overloads.iter().copied());
    assert_one_symbol(&index, &host_path, host, &host_outsiders);
    let other_path = index.call_path_for(&other_show.address);
    assert_callers(&other_path, &[other]);
    let mut other_outsiders = vec![free, ui_method, host];
    other_outsiders.extend(overloads.iter().copied());
    assert_one_symbol(&index, &other_path, other_show, &other_outsiders);
    for overload in &overloads {
        let path = index.call_path_for(&overload.address);
        assert_eq!(path.address, overload.address);
        assert!(
            direct_callers(&path).is_empty(),
            "show(1) stays unresolved. The parse cannot pick an overload, so it does not attach to {}. callers {:?}",
            overload.address,
            direct_callers(&path)
        );
        assert!(
            !direct_callers(&path).contains(&run.address),
            "run is not a caller of {}",
            overload.address
        );
    }
    assert_name_does_not_merge(&index, "show");
}

const GO_HOST: &str = "\
package demo

type Ui struct{}

func (u Ui) show() {}

type Host struct{}

func (h Host) show() {}

func (h Host) paint(ui Ui) {
	h.show()
	ui.show()
}

func show() {
	show()
}

func bare() {
	show()
}

func passed() {
	var cb func()
	cb = show
}

func shadowed() {
	show := 0
	show()
}

func dynamic(obj map[string]func(), key string) {
	obj[key]()
}
";

const GO_OTHER: &str = "\
package other

func show() {}

func other() {
	show()
}
";

#[test]
fn go_receivers_do_not_share_a_show_node() {
    let host = GO_HOST;
    assert_value_is_not_a_call("go", host, "show", "passed", "bare");
    assert_dynamic_unresolved("go", host, "show", "dynamic");
    let temp = write_tree("go", &[("host.go", host), ("other.go", GO_OTHER)]);
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let free = require(&shows, "host.go", "#sym/fn:show@");
    let ui_method = require(&shows, "host.go", "Ui@");
    let host_method = require(&shows, "host.go", "Host@");
    let other_show = require(&shows, "other.go", "#sym/fn:show@");
    assert_ne!(ui_method.address, host_method.address);
    assert!(
        ui_method.address.contains("/fn:show@") && host_method.address.contains("/fn:show@"),
        "method addresses keep the receiver type: {} {}",
        ui_method.address,
        host_method.address
    );
    assert!(!free.address.contains("Host@") && !free.address.contains("Ui@"));
    assert_distinct(&[free, ui_method, host_method, other_show]);
    let bare = require(&functions(&index, "bare"), "host.go", "#sym/fn:bare@");
    let passed = require(&functions(&index, "passed"), "host.go", "#sym/fn:passed@");
    let shadowed = require(
        &functions(&index, "shadowed"),
        "host.go",
        "#sym/fn:shadowed@",
    );
    let paint = require(&functions(&index, "paint"), "host.go", "Host@");
    let dynamic = require(&functions(&index, "dynamic"), "host.go", "#sym/fn:dynamic@");
    let other = require(&functions(&index, "other"), "other.go", "#sym/fn:other@");
    let free_path = index.call_path_for(&free.address);
    assert_one_symbol(
        &index,
        &free_path,
        free,
        &[ui_method, host_method, other_show],
    );
    assert_callers(&free_path, &[free, bare]);
    assert_callees(&free_path, &[free]);
    assert_two_visits(&index, &free_path, free);
    for skipped in [passed, shadowed, paint, dynamic, other] {
        assert!(!direct_callers(&free_path).contains(&skipped.address));
    }
    let host_path = index.call_path_for(&host_method.address);
    assert_one_symbol(
        &index,
        &host_path,
        host_method,
        &[free, ui_method, other_show],
    );
    assert_callers(&host_path, &[paint]);
    let ui_path = index.call_path_for(&ui_method.address);
    assert_one_symbol(
        &index,
        &ui_path,
        ui_method,
        &[free, host_method, other_show],
    );
    assert_callers(&ui_path, &[]);
    let other_path = index.call_path_for(&other_show.address);
    assert_one_symbol(
        &index,
        &other_path,
        other_show,
        &[free, ui_method, host_method],
    );
    assert_callers(&other_path, &[other]);
    ref_is_not_the_definition(&index, bare, free);
    assert_name_does_not_merge(&index, "show");
}

const JAVA_BOX: &str = "\
class Box {
    void show(int n) {}
    void show(String s) {}
    void run() { show(1); }
    void other(Box box) { box.show(1); }
}
class Bag {
    void show() { show(); }
    void run() { this.show(); }
    void pass() { Runnable r = this::show; }
}
class Shadow {
    void show() {}
    void hide() {
        int show = 1;
        show();
    }
}
";

const JAVA_OTHER: &str = "\
class Other {
    void show() {}
    void call() { show(); }
}
";

#[test]
fn java_overloads_stay_unresolved_and_distinct() {
    let box_src = JAVA_BOX;
    assert_value_is_not_a_call("java", box_src, "show", "pass", "run");
    let temp = write_tree("java", &[("Box.java", box_src), ("Other.java", JAVA_OTHER)]);
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let overloads: Vec<&Symbol> = shows
        .iter()
        .copied()
        .filter(|symbol| symbol.path == "Box.java" && symbol.address.contains("/class:Box@"))
        .collect();
    assert_eq!(
        overloads.len(),
        2,
        "Box.show overloads are two addresses, got {:?}",
        overloads
            .iter()
            .map(|symbol| &symbol.address)
            .collect::<Vec<_>>()
    );
    assert_distinct(&overloads);
    let bag = require(&shows, "Box.java", "/class:Bag@");
    let shadow = require(&shows, "Box.java", "/class:Shadow@");
    let other_show = require(&shows, "Other.java", "/class:Other@");
    assert_distinct(&[overloads[0], overloads[1], bag, shadow, other_show]);
    let bag_run = require(&functions(&index, "run"), "Box.java", "/class:Bag@");
    let box_run = require(&functions(&index, "run"), "Box.java", "/class:Box@");
    let box_other = require(&functions(&index, "other"), "Box.java", "/class:Box@");
    let pass = require(&functions(&index, "pass"), "Box.java", "/class:Bag@");
    let hide = require(&functions(&index, "hide"), "Box.java", "/class:Shadow@");
    let call = require(&functions(&index, "call"), "Other.java", "/class:Other@");
    for overload in &overloads {
        let path = index.call_path_for(&overload.address);
        assert_eq!(path.address, overload.address);
        assert!(
            direct_callers(&path).is_empty(),
            "show(1) and box.show(1) stay unresolved. Neither overload wins by name. {} callers {:?}",
            overload.address,
            direct_callers(&path)
        );
        assert!(!direct_callers(&path).contains(&box_run.address));
        assert!(!direct_callers(&path).contains(&box_other.address));
    }
    let bag_path = index.call_path_for(&bag.address);
    assert_one_symbol(
        &index,
        &bag_path,
        bag,
        &[overloads[0], overloads[1], shadow, other_show],
    );
    assert_callers(&bag_path, &[bag, bag_run]);
    assert_callees(&bag_path, &[bag]);
    assert_two_visits(&index, &bag_path, bag);
    assert!(!direct_callers(&bag_path).contains(&pass.address));
    let shadow_path = index.call_path_for(&shadow.address);
    assert_one_symbol(
        &index,
        &shadow_path,
        shadow,
        &[overloads[0], overloads[1], bag, other_show],
    );
    // Java resolves the method invocation independently of the local named show.
    assert_callers(&shadow_path, &[hide]);
    let other_path = index.call_path_for(&other_show.address);
    assert_one_symbol(
        &index,
        &other_path,
        other_show,
        &[overloads[0], overloads[1], bag, shadow],
    );
    assert_callers(&other_path, &[call]);
    ref_is_not_the_definition(&index, call, other_show);
    assert_name_does_not_merge(&index, "show");
}

const C_A: &str = "\
void show(void) {
    show();
}
void run(void) {
    show();
}
void hide(void) {
    int show;
    show();
}
void take(void (*fp)(void)) {
    fp();
}
void pass(void) {
    take(show);
}
struct Box {
    int unused;
};
void method(struct Box *box) {
    box->show();
}
";

const C_B: &str = "\
void show(void) {}
void other(void) {
    show();
}
";

#[test]
fn c_files_do_not_share_a_show_node() {
    let a = C_A;
    assert_value_is_not_a_call("c", a, "show", "pass", "run");
    let temp = write_tree("c", &[("a.c", a), ("b.c", C_B)]);
    let index = index_repo(&temp);
    let shows = functions(&index, "show");
    let a_show = require(&shows, "a.c", "#sym/fn:show@");
    let b_show = require(&shows, "b.c", "#sym/fn:show@");
    assert_distinct(&[a_show, b_show]);
    assert_ne!(a_show.address, b_show.address);
    let run = require(&functions(&index, "run"), "a.c", "#sym/fn:run@");
    let hide = require(&functions(&index, "hide"), "a.c", "#sym/fn:hide@");
    let pass = require(&functions(&index, "pass"), "a.c", "#sym/fn:pass@");
    let method = require(&functions(&index, "method"), "a.c", "#sym/fn:method@");
    let other = require(&functions(&index, "other"), "b.c", "#sym/fn:other@");
    let a_path = index.call_path_for(&a_show.address);
    assert_one_symbol(&index, &a_path, a_show, &[b_show]);
    assert_callers(&a_path, &[a_show, run]);
    assert_callees(&a_path, &[a_show]);
    assert_two_visits(&index, &a_path, a_show);
    for skipped in [hide, pass, method, other] {
        assert!(
            !direct_callers(&a_path).contains(&skipped.address),
            "{} must not call a.c show",
            skipped.name
        );
    }
    let b_path = index.call_path_for(&b_show.address);
    assert_one_symbol(&index, &b_path, b_show, &[a_show]);
    assert_callers(&b_path, &[other]);
    assert!(
        b_path
            .callees
            .iter()
            .all(|site| site.address != a_show.address)
    );
    ref_is_not_the_definition(&index, run, a_show);
    assert_name_does_not_merge(&index, "show");
}

#[test]
fn rust_module_calls_reach_the_backend_instead_of_the_wrapper() {
    let dir = write_tree(
        "commit-id",
        &[
            (
                "src/lib.rs",
                "mod git; fn resolve() { crate::git::commit_id(); }",
            ),
            (
                "src/git/mod.rs",
                "mod cli; mod oxide; pub fn commit_id() -> Option<()> { oxide::commit_id().or_else(|| cli::commit_id()) }",
            ),
            (
                "src/git/cli.rs",
                "pub(super) fn commit_id() -> Option<()> { None }",
            ),
            (
                "src/git/oxide.rs",
                "pub(super) fn commit_id() -> Option<()> { None }",
            ),
        ],
    );
    let index = index_repo(&dir);
    let defs = functions(&index, "commit_id");
    let wrapper = require(&defs, "src/git/mod.rs", "");
    let cli = require(&defs, "src/git/cli.rs", "");
    let oxide = require(&defs, "src/git/oxide.rs", "");
    for backend in [cli, oxide] {
        assert_callers(&index.call_path_for(&backend.address), &[wrapper]);
    }
    let path = index.call_path_for(&wrapper.address);
    assert_callers(&path, &functions(&index, "resolve"));
    assert_callees(&path, &[cli, oxide]);
    // Only the declaration belongs to the wrapper in its own file.
    assert_eq!(
        index
            .marks_for_address(&wrapper.path, &wrapper.address)
            .len(),
        1
    );
    for backend in [cli, oxide] {
        assert_eq!(
            index
                .marks_for_address(&wrapper.path, &backend.address)
                .len(),
            1
        );
        let refs = index.references_for_address(&backend.address).unwrap();
        assert_eq!(refs.sites.len(), 1);
        assert_eq!(refs.sites[0].path, wrapper.path);
    }
}

#[test]
fn rust_inline_modules_keep_self_super_and_recursion_distinct() {
    let dir = write_tree(
        "self-super",
        &[(
            "src/lib.rs",
            "
fn run() {}
mod nested {
    pub fn run() { self::run(); super::run(); }
    fn start() { self::run(); }
}
",
        )],
    );
    let index = index_repo(&dir);
    let root = index.symbol_at("src/lib.rs", 2, "run").unwrap();
    let inner = index.symbol_at("src/lib.rs", 4, "run").unwrap();
    let start = index.symbol_at("src/lib.rs", 5, "start").unwrap();
    assert_callers(&index.call_path_for(&root.address), &[inner]);
    assert_callers(&index.call_path_for(&inner.address), &[inner, start]);
    assert_callees(&index.call_path_for(&inner.address), &[root, inner]);
}

#[test]
#[ignore = "requires the original commit from PR #97"]
fn commit_id_on_original_review_commit() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let oid = "2bb72f5369cdd2ae2c358237787bd48c3e4e6390";
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let super::IndexOutcome::Ready(index) =
        super::index_cached(root, Some(oid), None, &cancel, |_| {}).unwrap()
    else {
        panic!("index cancelled")
    };
    let defs = functions(&index, "commit_id");
    let wrapper = require(&defs, "src/git/mod.rs", "");
    let resolve = require(
        &functions(&index, "resolve_revision"),
        "src/ui/app/session.rs",
        "",
    );
    for file in ["src/git/cli.rs", "src/git/oxide.rs"] {
        let backend = require(&defs, file, "");
        let path = index.call_path_for(&backend.address);
        assert_callers(&path, &[wrapper]);
        assert!(
            path.chains
                .iter()
                .any(|chain| chain.first().unwrap().address == resolve.address)
        );
        let sites = sites_for_edge(&index, &wrapper.address, &backend.address);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].line, 687);
    }
    assert_eq!(
        sites_for_edge(&index, &wrapper.address, &wrapper.address),
        []
    );
}

#[test]
fn rust_status_call_follows_grouped_reexport() {
    let dir = write_tree(
        "status-reexport",
        &[
            ("src/lib.rs", "mod ui; fn status() {}"),
            ("src/ui/mod.rs", "mod pulls; mod events;"),
            (
                "src/ui/events.rs",
                "fn pull_status() { crate::ui::pulls::status(); }",
            ),
            (
                "src/ui/pulls/mod.rs",
                "mod view; pub(super) use view::{page, status};",
            ),
            (
                "src/ui/pulls/view.rs",
                "pub(in crate::ui) fn status() {} pub(in crate::ui) fn page() {}",
            ),
        ],
    );
    let index = index_repo(&dir);
    let defs = functions(&index, "status");
    let target = require(&defs, "src/ui/pulls/view.rs", "");
    let other = require(&defs, "src/lib.rs", "");
    let caller = functions(&index, "pull_status")[0];
    assert_callers(&index.call_path_for(&target.address), &[caller]);
    assert_callers(&index.call_path_for(&other.address), &[]);
    assert_callees(&index.call_path_for(&caller.address), &[target]);
    assert_eq!(
        sites_for_edge(&index, &caller.address, &target.address).len(),
        1
    );
}

#[test]
fn rust_reexport_aliases_follow_chains_but_stop_on_cycles_and_conflicts() {
    let dir = write_tree(
        "reexport-alias",
        &[(
            "src/lib.rs",
            "
mod api {
    mod inner {
        pub mod view { pub fn status() {} }
        pub use self::view::status as render;
    }
    pub use inner::{render as show};
    pub use self::loop_b as loop_a;
    pub use self::loop_a as loop_b;
    #[cfg(a)] pub use self::inner::render as choose;
    #[cfg(b)] pub use crate::other::status as choose;
    fn local() { use self::inner::render as hidden; }
}
mod other { pub fn status() {} }
fn caller() { api::show(); }
fn unresolved() { api::loop_a(); api::choose(); api::hidden(); }
",
        )],
    );
    let index = index_repo(&dir);
    let target = index.symbol_at("src/lib.rs", 4, "status").unwrap();
    let caller = functions(&index, "caller")[0];
    assert_callers(&index.call_path_for(&target.address), &[caller]);
    assert_callees(&index.call_path_for(&caller.address), &[target]);
    let unresolved = functions(&index, "unresolved")[0];
    assert_callees(&index.call_path_for(&unresolved.address), &[]);
}

#[test]
fn rust_type_exports_do_not_shadow_functions() {
    let dir = write_tree(
        "export-namespaces",
        &[(
            "src/lib.rs",
            "
mod api {
    mod types { pub enum State {} }
    mod view { pub fn render() {} }
    pub use types::State as status;
    pub fn status() {}
    pub use types::State as show;
    pub use view::render as show;
}
fn caller() { api::status(); api::show(); }
",
        )],
    );
    let index = index_repo(&dir);
    let caller = functions(&index, "caller")[0];
    let status = functions(&index, "status")[0];
    let render = functions(&index, "render")[0];
    assert_callees(&index.call_path_for(&caller.address), &[status, render]);
}

#[test]
fn rust_local_modules_and_aliases_do_not_leak_reexports() {
    let dir = write_tree(
        "export-scopes",
        &[(
            "src/lib.rs",
            "
mod api {
    mod view { pub fn status() {} }
    pub use view::status;
}
mod other { pub fn status() {} }
fn helper() { mod local { pub use crate::other::status as hidden; } }
fn caller() { use crate::other as api; api::status(); }
fn missing() { crate::hidden(); }
fn direct() { api::status(); }
",
        )],
    );
    let index = index_repo(&dir);
    let view = index.symbol_at("src/lib.rs", 3, "status").unwrap();
    assert_callers(
        &index.call_path_for(&view.address),
        &functions(&index, "direct"),
    );
    let missing = functions(&index, "missing")[0];
    assert_callees(&index.call_path_for(&missing.address), &[]);
}

#[test]
fn rust_binary_calls_its_package_library() {
    let main = "fn run_gui() { let diagnostics = reviewable::diagnostics::start(); }";
    let dir = write_tree(
        "package-library",
        &[
            (
                "Cargo.toml",
                "[package]\nname = 'reviewable'\nedition = '2024'\n[[bin]]\nname = 'storybook'",
            ),
            ("src/main.rs", main),
            ("src/bin/storybook.rs", "fn main() {}"),
            ("src/lib.rs", "pub mod diagnostics; mod worker;"),
            ("src/diagnostics.rs", "pub fn start() {}"),
            ("src/worker.rs", "pub fn start() {}"),
        ],
    );
    let index = index_repo(&dir);
    let defs = functions(&index, "start");
    let target = require(&defs, "src/diagnostics.rs", "");
    let col = u32::try_from(main.find("start").unwrap()).unwrap();
    let path = "src/main.rs";
    let hit = index.resolve_at_byte("start", path, 1, col);
    assert_eq!(
        hit.filter(|hit| hit.unique).map(|hit| &hit.best.address),
        Some(&target.address)
    );
    assert!(index.shows_toolbar(
        "start",
        path,
        Some(1),
        Some(col),
        index.role_at(path, 1, col)
    ));
    assert_callers(
        &index.call_path_for(&target.address),
        &functions(&index, "run_gui"),
    );
}

#[test]
fn rust_binary_calls_respect_local_modules_and_library_names() {
    let dir = write_tree(
        "renamed-library",
        &[
            (
                "app/Cargo.toml",
                "[package]\nname = 'my-app'\nedition = '2021'\n[lib]\nname = 'api'\npath = 'lib/root.rs'\n[[bin]]\nname = 'app'\npath = 'cli.rs'",
            ),
            (
                "app/cli.rs",
                "fn external() { api::start(); } mod nested { mod api { pub fn start() {} } fn local() { api::start(); } }",
            ),
            ("app/lib/root.rs", "pub fn start() {}"),
            (
                "other/Cargo.toml",
                "[package]\nname = 'other'\n[lib]\nname = 'api'",
            ),
            ("other/src/lib.rs", "pub fn start() {}"),
        ],
    );
    let index = index_repo(&dir);
    let defs = functions(&index, "start");
    for (file, caller) in [("app/lib/root.rs", "external"), ("app/cli.rs", "local")] {
        let target = require(&defs, file, "");
        assert_callers(
            &index.call_path_for(&target.address),
            &functions(&index, caller),
        );
    }
}

#[test]
fn rust_binary_calls_distinguish_absolute_paths_and_block_shadowing() {
    let dir = write_tree(
        "library-shadowing",
        &[
            ("Cargo.toml", "[package]\nname = 'my-api'\nedition = '2021'"),
            ("src/lib.rs", "pub fn start() {}"),
            (
                "src/main.rs",
                "mod my_api { pub fn start() {} } fn absolute() { ::my_api::start(); } fn relative() { my_api::start(); }",
            ),
            (
                "src/bin/grouped.rs",
                "mod other { pub fn start() {} } use crate::{other as my_api}; fn grouped() { my_api::start(); }",
            ),
            (
                "src/bin/tool.rs",
                "fn shadowed() { mod my_api { pub fn start() {} } my_api::start(); }",
            ),
        ],
    );
    let index = index_repo(&dir);
    let defs = functions(&index, "start");
    let lib = require(&defs, "src/lib.rs", "");
    let local = require(&defs, "src/main.rs", "");
    assert_callers(
        &index.call_path_for(&lib.address),
        &functions(&index, "absolute"),
    );
    assert_callers(
        &index.call_path_for(&local.address),
        &functions(&index, "relative"),
    );
}

#[test]
fn rust_binary_calls_handle_incomplete_and_disabled_targets() {
    let dir = write_tree(
        "manifest-discovery",
        &[
            ("bad/Cargo.toml", "[package]\nname = "),
            (
                "bad/src/main.rs",
                "mod other; fn run() { crate::other::start(); }",
            ),
            ("bad/src/other.rs", "pub fn start() {}"),
            (
                "off/Cargo.toml",
                "[package]\nname = 'off'\nedition = '2024'\nautobins = false",
            ),
            ("off/src/main.rs", "fn ignored() { off::start(); }"),
            ("off/src/lib.rs", "pub fn start() {}"),
        ],
    );
    let index = index_repo(&dir);
    let defs = functions(&index, "start");
    assert_callers(
        &index.call_path_for(&require(&defs, "bad/src/other.rs", "").address),
        &functions(&index, "run"),
    );
    assert_callers(
        &index.call_path_for(&require(&defs, "off/src/lib.rs", "").address),
        &[],
    );
}
