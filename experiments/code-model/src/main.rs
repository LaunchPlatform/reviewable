//! Measure the Reviewable code model on open source repositories.
//!
//! ```text
//! cargo run --release -- /tmp/reviewable-corpora
//! ```
//!
//! The path is a directory of shallow clones. Each subdirectory is one corpus.

mod extract;
mod model;

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use extract::extract_with;
use model::KIND_FN;
use model::KIND_VAR;
use model::Lang;
use model::PackedFile;
use model::REF_CALL;
use model::ROLE_CLOSURE;
use model::ROLE_NESTED;
use model::ROLE_RECEIVER;
use model::address;
use model::archive_len;
use model::filtered_archive_len;
use model::innermost;
use model::innermost_linear;
use model::innermost_scope;
use model::json_len;
use model::kept_call_like;
use model::name_hits;
use model::name_map;
use model::prototype_text_bytes;
use model::resolve_name;
use model::scope_span_order;
use model::tightest_scope;
use serde::Serialize;
use tree_sitter::Parser;

const MAX_FILE_BYTES: u64 = 256 * 1024;
const PROBES: usize = 48;

fn main() {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/reviewable-corpora".to_owned());
    let corpora = [
        ("ripgrep", Lang::Rust),
        ("serde", Lang::Rust),
        ("django", Lang::Python),
        ("zod", Lang::TypeScript),
        ("express", Lang::JavaScript),
        ("cobra", Lang::Go),
        ("gson", Lang::Java),
        ("jq", Lang::C),
    ];
    let mut reports = Vec::new();
    for (name, lang) in corpora {
        let path = Path::new(&root).join(name);
        eprintln!("corpus {name} ({})", lang.name());
        reports.push(measure(&path, name, lang));
    }
    let summary = Summary {
        symbol_struct_bytes: std::mem::size_of::<model::PackedSym>(),
        site_struct_bytes: std::mem::size_of::<model::PackedSite>(),
        corpora: reports,
    };
    println!("{}", serde_json::to_string_pretty(&summary).expect("json"));
}

#[derive(Serialize)]
struct Summary {
    symbol_struct_bytes: usize,
    site_struct_bytes: usize,
    corpora: Vec<CorpusReport>,
}

#[derive(Serialize)]
struct CorpusReport {
    name: String,
    language: String,
    commit: String,
    files: u64,
    skipped_large: u64,
    skipped_binary: u64,
    parse_failures: u64,
    truncated_files: u64,
    source_bytes: u64,
    lines: u64,
    symbols: u64,
    sites: u64,
    kinds: HashMap<String, u64>,
    roles: HashMap<String, u64>,
    refs: HashMap<String, u64>,
    calls: u64,
    calls_resolved_in_file: u64,
    calls_ambiguous_in_file: u64,
    calls_unresolved_in_file: u64,
    unresolved_calls_unique_in_repo: u64,
    unresolved_calls_ambiguous_in_repo: u64,
    unresolved_calls_missing_in_repo: u64,
    fn_names: u64,
    fn_names_defined_once: u64,
    name_byte_collisions: u64,
    address_collisions: u64,
    scope_mismatches: u64,
    collision_samples: Vec<String>,
    address_collision_samples: Vec<String>,
    name_byte_collision_pairs: Vec<(String, u64)>,
    same_parent_kind_name_groups: u64,
    symbols_in_those_groups: u64,
    closures: u64,
    nested_fns: u64,
    max_enclosing_depth: u64,
    depth_hist: HashMap<String, u64>,
    string_pool_bytes: u64,
    name_bytes_if_duplicated: u64,
    prototype_body_bytes: u64,
    rkyv_full_bytes: u64,
    rkyv_without_read_write_bytes: u64,
    rkyv_defs_and_calls_bytes: u64,
    rkyv_no_closure_bytes: u64,
    underscore_groups: u64,
    underscore_symbols: u64,
    json_full_bytes: u64,
    newline_table_bytes: u64,
    tightest_is_var_lines: u64,
    tightest_is_other_lines: u64,
    files_over_2000_symbols: u64,
    max_symbols_in_file: u64,
    max_sites_in_file: u64,
    max_line_bytes: u64,
    symbol_count_p50: u64,
    symbol_count_p95: u64,
    address_chars_p50: u64,
    address_chars_p95: u64,
    address_chars_max: u64,
    enclosure_probes: u64,
    enclosure_mismatches: u64,
    indexed_enclose_ns: u64,
    linear_enclose_ns: u64,
    hashmap_name_ns: u64,
    sorted_name_ns: u64,
    extract_ms: u64,
    top_unhandled: Vec<(String, u64)>,
    large_files: Vec<String>,
}

fn measure(dir: &Path, name: &str, lang: Lang) -> CorpusReport {
    let commit = git_head(dir);
    let mut files = Vec::new();
    collect(dir, lang, &mut files);
    files.sort();
    let mut parser = Parser::new();
    parser.set_language(&lang.grammar()).expect("grammar loads");
    let mut acc = Acc::default();
    let started = Instant::now();
    for path in files {
        let meta = fs::metadata(&path).ok();
        let Some(meta) = meta else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            acc.skipped_large += 1;
            if acc.large_files.len() < 8 {
                acc.large_files
                    .push(format!("{} {}", display_rel(dir, &path), meta.len()));
            }
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.contains(&0) {
            acc.skipped_binary += 1;
            continue;
        }
        let Ok(src) = String::from_utf8(bytes) else {
            acc.skipped_binary += 1;
            continue;
        };
        let file_lang = file_lang(lang, &path);
        if file_lang != lang {
            parser
                .set_language(&file_lang.grammar())
                .expect("grammar loads");
        }
        let Some(extracted) = extract_with(&mut parser, file_lang, &src) else {
            if file_lang != lang {
                parser.set_language(&lang.grammar()).expect("grammar loads");
            }
            acc.parse_failures += 1;
            continue;
        };
        if file_lang != lang {
            parser.set_language(&lang.grammar()).expect("grammar loads");
        }
        if extracted.truncated {
            acc.truncated_files += 1;
        }
        for (kind, count) in extracted.unhandled {
            *acc.unhandled.entry(kind).or_default() += u64::from(count);
        }
        acc.files += 1;
        acc.source_bytes += src.len() as u64;
        acc.lines += extracted.file.newlines.len() as u64;
        acc.max_line_bytes = acc.max_line_bytes.max(max_line_len(&src));
        ingest(&extracted.file, &mut acc);
    }
    acc.extract_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    finish_repo(&mut acc);
    acc.into_report(name, lang, &commit)
}

#[derive(Default)]
struct Acc {
    files: u64,
    skipped_large: u64,
    skipped_binary: u64,
    parse_failures: u64,
    truncated_files: u64,
    source_bytes: u64,
    lines: u64,
    symbols: u64,
    sites: u64,
    kinds: HashMap<String, u64>,
    roles: HashMap<String, u64>,
    refs: HashMap<String, u64>,
    calls: u64,
    calls_resolved_in_file: u64,
    calls_ambiguous_in_file: u64,
    calls_unresolved_in_file: u64,
    repo_unique: u64,
    repo_ambiguous: u64,
    repo_missing: u64,
    fn_defs: HashMap<String, u32>,
    unresolved_calls: HashMap<String, u32>,
    name_byte_collisions: u64,
    address_collisions: u64,
    scope_mismatches: u64,
    collision_samples: Vec<String>,
    address_collision_samples: Vec<String>,
    collision_pairs: HashMap<String, u64>,
    overload_groups: u64,
    overload_symbols: u64,
    underscore_groups: u64,
    underscore_symbols: u64,
    closures: u64,
    nested_fns: u64,
    max_depth: u64,
    depth_hist: HashMap<String, u64>,
    string_pool_bytes: u64,
    duplicated_name_bytes: u64,
    prototype_body_bytes: u64,
    rkyv_full_bytes: u64,
    rkyv_calls_bytes: u64,
    rkyv_defs_bytes: u64,
    rkyv_no_closure_bytes: u64,
    json_full_bytes: u64,
    newline_table_bytes: u64,
    var_lines: u64,
    other_lines: u64,
    files_over_2000: u64,
    max_symbols: u64,
    max_sites: u64,
    max_line_bytes: u64,
    symbol_counts: Vec<u32>,
    address_lens: Vec<u32>,
    enclosure_probes: u64,
    enclosure_mismatches: u64,
    indexed_enclose_ns: u64,
    linear_enclose_ns: u64,
    hashmap_name_ns: u64,
    sorted_name_ns: u64,
    extract_ms: u64,
    unhandled: HashMap<String, u64>,
    large_files: Vec<String>,
}

fn ingest(file: &PackedFile, acc: &mut Acc) {
    let symbol_count = u32::try_from(file.symbols.len()).unwrap_or(u32::MAX);
    let site_count = u32::try_from(file.sites.len()).unwrap_or(u32::MAX);
    acc.symbol_counts.push(symbol_count);
    acc.symbols += u64::from(symbol_count);
    acc.sites += u64::from(site_count);
    acc.max_symbols = acc.max_symbols.max(u64::from(symbol_count));
    acc.max_sites = acc.max_sites.max(u64::from(site_count));
    if symbol_count > 2000 {
        acc.files_over_2000 += 1;
    }
    let mut seen_bytes: HashMap<u32, u32> = HashMap::new();
    let mut addresses: HashSet<String> = HashSet::with_capacity(file.symbols.len());
    let mut groups: HashMap<(u32, u8, u32), u32> = HashMap::new();
    for (index, symbol) in file.symbols.iter().enumerate() {
        let id = u32::try_from(index).unwrap_or(model::NONE);
        *acc.kinds
            .entry(model::kind_name(symbol.kind).to_owned())
            .or_default() += 1;
        *acc.roles
            .entry(model::role_name(symbol.role).to_owned())
            .or_default() += 1;
        if let Some(prev) = seen_bytes.insert(symbol.name_byte, id) {
            acc.name_byte_collisions += 1;
            let pair = format!(
                "{} + {}",
                collision_label(file, prev),
                collision_label(file, id)
            );
            *acc.collision_pairs.entry(pair).or_default() += 1;
            if acc.collision_samples.len() < 8 {
                acc.collision_samples.push(format!(
                    "{} || {}",
                    address(file, prev),
                    address(file, id)
                ));
            }
        }
        let addr = address(file, id);
        if !addresses.insert(addr.clone()) {
            acc.address_collisions += 1;
            if acc.address_collision_samples.len() < 4 {
                acc.address_collision_samples.push(addr);
            }
        }
        *groups
            .entry((symbol.parent, symbol.kind, symbol.name))
            .or_default() += 1;
        if symbol.role == ROLE_CLOSURE {
            acc.closures += 1;
        }
        if symbol.role == ROLE_NESTED {
            acc.nested_fns += 1;
        }
        if symbol.kind == KIND_FN {
            let name = file.strings[symbol.name as usize].clone();
            *acc.fn_defs.entry(name).or_default() += 1;
        }
        let depth = depth_of(file, u32::try_from(index).unwrap_or(model::NONE));
        acc.max_depth = acc.max_depth.max(u64::from(depth));
        let bucket = if depth >= 4 {
            "4+".to_owned()
        } else {
            depth.to_string()
        };
        *acc.depth_hist.entry(bucket).or_default() += 1;
        acc.address_lens.push(address_len(file, index));
        acc.duplicated_name_bytes += file.strings[symbol.name as usize].len() as u64;
    }
    for ((_, _, name), count) in &groups {
        if *count >= 2 {
            acc.overload_groups += 1;
            acc.overload_symbols += u64::from(*count);
            if file.strings.get(*name as usize).map(String::as_str) == Some("_") {
                acc.underscore_groups += 1;
                acc.underscore_symbols += u64::from(*count);
            }
        }
    }
    for site in &file.sites {
        *acc.refs
            .entry(model::ref_name(site.ref_kind).to_owned())
            .or_default() += 1;
        if site.ref_kind != REF_CALL {
            continue;
        }
        acc.calls += 1;
        if resolve_name(file, site.name, site.start).is_some() {
            acc.calls_resolved_in_file += 1;
        } else {
            let defs = name_hits(file, site.name)
                .iter()
                .filter(|(_, id)| file.symbols[*id as usize].kind != KIND_VAR)
                .count();
            if defs > 1 {
                acc.calls_ambiguous_in_file += 1;
            } else {
                acc.calls_unresolved_in_file += 1;
                let name = file.strings[site.name as usize].clone();
                *acc.unresolved_calls.entry(name).or_default() += 1;
            }
        }
    }
    acc.string_pool_bytes += file.strings.iter().map(String::len).sum::<usize>() as u64;
    acc.prototype_body_bytes += prototype_text_bytes(file);
    acc.newline_table_bytes += (file.newlines.len() * std::mem::size_of::<u32>()) as u64;
    acc.rkyv_full_bytes += archive_len(file) as u64;
    acc.rkyv_calls_bytes += filtered_archive_len(file, kept_call_like, |_| true) as u64;
    acc.rkyv_defs_bytes += filtered_archive_len(file, kept_call_like, |symbol| {
        symbol.kind != KIND_VAR && symbol.role != ROLE_CLOSURE && symbol.role != ROLE_RECEIVER
    }) as u64;
    acc.rkyv_no_closure_bytes +=
        filtered_archive_len(file, kept_call_like, |symbol| symbol.role != ROLE_CLOSURE) as u64;
    acc.json_full_bytes += json_len(file) as u64;
    for line in 0..file.newlines.len() {
        let byte = file.newlines[line];
        let Some(id) = innermost(file, byte) else {
            continue;
        };
        if file.symbols[id as usize].kind == KIND_VAR {
            acc.var_lines += 1;
        } else {
            acc.other_lines += 1;
        }
    }
    bench(file, acc);
}

fn bench(file: &PackedFile, acc: &mut Acc) {
    if file.symbols.is_empty() || file.newlines.is_empty() {
        return;
    }
    let limit = file.newlines.last().copied().unwrap_or(1).max(1);
    let mut state = 0x9e37_79b9_u64;
    let mut probes = Vec::with_capacity(PROBES);
    for _ in 0..PROBES {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        probes.push(state % u64::from(limit));
    }
    let scopes = scope_span_order(file);
    let mut sink = 0u32;
    let started = Instant::now();
    for probe in &probes {
        let byte = u32::try_from(*probe).unwrap_or(0);
        sink = sink.wrapping_add(innermost(file, byte).unwrap_or(0));
    }
    acc.indexed_enclose_ns += u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let started = Instant::now();
    for probe in &probes {
        let byte = u32::try_from(*probe).unwrap_or(0);
        sink = sink.wrapping_add(innermost_linear(&file.symbols, byte).unwrap_or(0));
    }
    acc.linear_enclose_ns += u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    for probe in &probes {
        let byte = u32::try_from(*probe).unwrap_or(0);
        let indexed = innermost(file, byte);
        let linear = innermost_linear(&file.symbols, byte);
        acc.enclosure_probes += 1;
        if !same_tightness(file, indexed, linear, byte) {
            acc.enclosure_mismatches += 1;
        }
        let walked = innermost_scope(file, &scopes, byte);
        let tight = tightest_scope(file, byte);
        if !same_scope(file, walked, tight, byte) {
            acc.scope_mismatches += 1;
        }
    }
    let map = name_map(file);
    let started = Instant::now();
    for (step, _) in probes.iter().enumerate() {
        let name = file.symbols[step % file.symbols.len()].name;
        sink = sink.wrapping_add(map.get(&name).map(Vec::len).unwrap_or(0) as u32);
    }
    acc.hashmap_name_ns += started.elapsed().as_nanos() as u64;
    let started = Instant::now();
    for (step, _) in probes.iter().enumerate() {
        let name = file.symbols[step % file.symbols.len()].name;
        sink = sink.wrapping_add(name_hits(file, name).len() as u32);
    }
    acc.sorted_name_ns += started.elapsed().as_nanos() as u64;
    std::hint::black_box(sink);
}

fn collision_label(file: &PackedFile, id: u32) -> String {
    let symbol = &file.symbols[id as usize];
    format!(
        "{}/{}",
        model::kind_name(symbol.kind),
        model::role_name(symbol.role)
    )
}

fn same_scope(file: &PackedFile, indexed: Option<u32>, linear: Option<u32>, byte: u32) -> bool {
    match (indexed, linear) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            let a = &file.symbols[left as usize];
            let b = &file.symbols[right as usize];
            let a_ok = a.span_start <= byte && byte < a.scope_end;
            let b_ok = b.span_start <= byte && byte < b.scope_end;
            a_ok && b_ok && (a.scope_end - a.span_start) == (b.scope_end - b.span_start)
        }
        _ => false,
    }
}

fn same_tightness(file: &PackedFile, indexed: Option<u32>, linear: Option<u32>, byte: u32) -> bool {
    match (indexed, linear) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            let a = &file.symbols[left as usize];
            let b = &file.symbols[right as usize];
            let a_ok = a.span_start <= byte && byte < a.span_end;
            let b_ok = b.span_start <= byte && byte < b.span_end;
            a_ok && b_ok && (a.span_end - a.span_start) == (b.span_end - b.span_start)
        }
        _ => false,
    }
}

fn depth_of(file: &PackedFile, mut id: u32) -> u32 {
    let mut depth = 0u32;
    for _ in 0..64 {
        if id == model::NONE || id as usize >= file.symbols.len() {
            break;
        }
        depth += 1;
        id = file.symbols[id as usize].parent;
    }
    depth
}

fn address_len(file: &PackedFile, index: usize) -> u32 {
    let mut len = 5u32; // "#sym/"
    let mut id = u32::try_from(index).unwrap_or(model::NONE);
    let mut first = true;
    for _ in 0..64 {
        if id == model::NONE || id as usize >= file.symbols.len() {
            break;
        }
        if !first {
            len += 1;
        }
        first = false;
        let symbol = &file.symbols[id as usize];
        let name_len = file.strings[symbol.name as usize].len() as u32;
        len += model::kind_name(symbol.kind).len() as u32 + 1 + name_len + 2;
        len += decimal_digits(symbol.name_byte);
        id = symbol.parent;
    }
    len
}

fn decimal_digits(mut value: u32) -> u32 {
    let mut digits = 1;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

fn finish_repo(acc: &mut Acc) {
    let mut unique = 0u64;
    let mut ambiguous = 0u64;
    let mut missing = 0u64;
    for (name, sites) in &acc.unresolved_calls {
        match acc.fn_defs.get(name).copied().unwrap_or(0) {
            0 => missing += u64::from(*sites),
            1 => unique += u64::from(*sites),
            _ => ambiguous += u64::from(*sites),
        }
    }
    acc.calls_unresolved_in_file = unique + ambiguous + missing;
    // Stash the split in depth_hist keys? No, store on the report in into_report via these fields.
    // Reuse unresolved_calls map counts by writing into dedicated fields added below.
    acc.repo_unique = unique;
    acc.repo_ambiguous = ambiguous;
    acc.repo_missing = missing;
}

fn max_line_len(src: &str) -> u64 {
    src.split('\n')
        .map(|line| line.len() as u64)
        .max()
        .unwrap_or(0)
}

impl Acc {
    fn into_report(self, name: &str, lang: Lang, commit: &str) -> CorpusReport {
        let mut symbol_counts = self.symbol_counts;
        symbol_counts.sort_unstable();
        let mut address_lens = self.address_lens;
        address_lens.sort_unstable();
        let mut unhandled: Vec<(String, u64)> = self.unhandled.into_iter().collect();
        unhandled.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        unhandled.truncate(12);
        let mut collision_pairs: Vec<(String, u64)> = self.collision_pairs.into_iter().collect();
        collision_pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        collision_pairs.truncate(12);
        let fn_names = self.fn_defs.len() as u64;
        let fn_names_defined_once =
            self.fn_defs.values().filter(|count| **count == 1).count() as u64;
        CorpusReport {
            name: name.to_owned(),
            language: lang.name().to_owned(),
            commit: commit.to_owned(),
            files: self.files,
            skipped_large: self.skipped_large,
            skipped_binary: self.skipped_binary,
            parse_failures: self.parse_failures,
            truncated_files: self.truncated_files,
            source_bytes: self.source_bytes,
            lines: self.lines,
            symbols: self.symbols,
            sites: self.sites,
            kinds: self.kinds,
            roles: self.roles,
            refs: self.refs,
            calls: self.calls,
            calls_resolved_in_file: self.calls_resolved_in_file,
            calls_ambiguous_in_file: self.calls_ambiguous_in_file,
            calls_unresolved_in_file: self.calls_unresolved_in_file,
            unresolved_calls_unique_in_repo: self.repo_unique,
            unresolved_calls_ambiguous_in_repo: self.repo_ambiguous,
            unresolved_calls_missing_in_repo: self.repo_missing,
            fn_names,
            fn_names_defined_once,
            name_byte_collisions: self.name_byte_collisions,
            address_collisions: self.address_collisions,
            scope_mismatches: self.scope_mismatches,
            collision_samples: self.collision_samples,
            address_collision_samples: self.address_collision_samples,
            name_byte_collision_pairs: collision_pairs,
            same_parent_kind_name_groups: self.overload_groups,
            symbols_in_those_groups: self.overload_symbols,
            underscore_groups: self.underscore_groups,
            underscore_symbols: self.underscore_symbols,
            closures: self.closures,
            nested_fns: self.nested_fns,
            max_enclosing_depth: self.max_depth,
            depth_hist: self.depth_hist,
            string_pool_bytes: self.string_pool_bytes,
            name_bytes_if_duplicated: self.duplicated_name_bytes,
            prototype_body_bytes: self.prototype_body_bytes,
            rkyv_full_bytes: self.rkyv_full_bytes,
            rkyv_without_read_write_bytes: self.rkyv_calls_bytes,
            rkyv_defs_and_calls_bytes: self.rkyv_defs_bytes,
            rkyv_no_closure_bytes: self.rkyv_no_closure_bytes,
            json_full_bytes: self.json_full_bytes,
            newline_table_bytes: self.newline_table_bytes,
            tightest_is_var_lines: self.var_lines,
            tightest_is_other_lines: self.other_lines,
            files_over_2000_symbols: self.files_over_2000,
            max_symbols_in_file: self.max_symbols,
            max_sites_in_file: self.max_sites,
            max_line_bytes: self.max_line_bytes,
            symbol_count_p50: percentile(&symbol_counts, 0.50),
            symbol_count_p95: percentile(&symbol_counts, 0.95),
            address_chars_p50: percentile(&address_lens, 0.50),
            address_chars_p95: percentile(&address_lens, 0.95),
            address_chars_max: address_lens.last().copied().unwrap_or(0) as u64,
            enclosure_probes: self.enclosure_probes,
            enclosure_mismatches: self.enclosure_mismatches,
            indexed_enclose_ns: self.indexed_enclose_ns,
            linear_enclose_ns: self.linear_enclose_ns,
            hashmap_name_ns: self.hashmap_name_ns,
            sorted_name_ns: self.sorted_name_ns,
            extract_ms: self.extract_ms,
            top_unhandled: unhandled,
            large_files: self.large_files,
        }
    }
}

fn percentile(sorted: &[u32], fraction: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    u64::from(sorted[index.min(sorted.len() - 1)])
}

fn collect(dir: &Path, lang: Lang, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if meta.is_dir() {
            if !skip_dir(name) {
                collect(&path, lang, out);
            }
        } else if meta.is_file() && matches_lang(&path, lang) {
            out.push(path);
        }
    }
}

fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | "dist"
            | "build"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".next"
            | "vendor"
    ) || name.starts_with('.')
}

fn file_lang(lang: Lang, path: &Path) -> Lang {
    if lang == Lang::TypeScript && path.extension().and_then(|ext| ext.to_str()) == Some("tsx") {
        Lang::Tsx
    } else {
        lang
    }
}

fn matches_lang(path: &Path, lang: Lang) -> bool {
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    match lang {
        Lang::Rust => ext == "rs",
        Lang::Python => ext == "py",
        Lang::JavaScript => matches!(ext, "js" | "mjs" | "cjs" | "jsx"),
        Lang::TypeScript => matches!(ext, "ts" | "tsx"),
        Lang::Tsx => ext == "tsx",
        Lang::Go => ext == "go",
        Lang::Java => ext == "java",
        Lang::C => matches!(ext, "c" | "h"),
    }
}

fn git_head(dir: &Path) -> String {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn display_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}
