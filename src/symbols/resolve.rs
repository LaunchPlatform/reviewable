//! Name resolution: which definition a clicked or hovered name opens.

use std::path::Path;

use reviewable_model::KIND_FIELD;
use reviewable_model::KIND_FN;
use reviewable_model::KIND_VAR;
use reviewable_model::PackedSym;
use reviewable_model::ResolvedId;
use reviewable_model::TreeDef;
use reviewable_model::resolve_kept;

use super::FIELD;
use super::FUNCTION;
use super::NameRole;
use super::Resolved;
use super::Symbol;
use super::SymbolIndex;
use super::call_targets_symbol;
use super::modules::is_path_keyword;
use super::packed::byte_for;
use super::packed::byte_on_line;
use super::packed::line_limit;
use super::packed::line_start;
use super::packed::span_hit;
use super::packed::string_id;

impl SymbolIndex {
    pub(crate) fn resolve<'a>(&'a self, name: &str, from_file: &str) -> Option<Resolved<'a>> {
        self.resolve_at(name, from_file, None)
    }

    /// Nearest enclosing binding, then the same file, then another file.
    ///
    /// Value uses ignore field definitions. A field name uses [`Self::resolve_role`]
    /// with [`NameRole::Field`].
    pub(crate) fn resolve_at<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
    ) -> Option<Resolved<'a>> {
        self.resolve_role(name, from_file, line, NameRole::Value)
    }

    /// Resolve `name` as a value, a field access, or a method call.
    ///
    /// Field access prefers the earliest field in `from_file` and lists the
    /// other fields. Bindings are not candidates. No indexed field means no
    /// match. A same-file field is the jump even when another file repeats
    /// the name. One field in another file is the jump. Several remaining
    /// definitions stay a candidate list.
    pub(crate) fn resolve_role<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        role: NameRole,
    ) -> Option<Resolved<'a>> {
        self.resolve_at_column(name, from_file, line, None, role)
    }

    /// Whether the parser found a navigable name at this position.
    pub(crate) fn identifier_at(&self, path: &str, line: u32, column: u32) -> bool {
        self.packed(path).is_some_and(|file| {
            super::packed::identifier_at(file, byte_on_line(file, line, column))
        })
    }

    /// Grammar role of the name that starts at `byte_col` on `line`.
    pub(crate) fn role_at(&self, path: &str, line: u32, byte_col: u32) -> NameRole {
        let Some(file) = self.packed(path) else {
            return NameRole::Value;
        };
        let byte = byte_on_line(file, line, byte_col);
        if span_hit(&file.method_spans, byte) {
            NameRole::Method
        } else if span_hit(&file.field_spans, byte) {
            NameRole::Field
        } else {
            NameRole::Value
        }
    }

    /// Resolve the occurrence of `name` at this column.
    pub(crate) fn resolve_at_byte<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: u32,
        byte_col: u32,
    ) -> Option<Resolved<'a>> {
        let role = self.role_at(from_file, line, byte_col);
        self.resolve_at_column(name, from_file, Some(line), Some(byte_col), role)
    }

    /// Hover toolbar names: functions. A call path answers who calls this function.
    ///
    /// A type, constant, module, field, or local binding is not a call, so it
    /// does not offer the toolbar. A highlight-only file is not a call either:
    /// its keys are colored, and a shared display name stays in the code files.
    /// `column` is the name byte on `line`, the same occurrence Ctrl/Cmd-click
    /// resolves. A definition's scope covers that byte, so the definition stays
    /// the hit when another file reuses the display name. Several remaining
    /// in-scope candidates do not offer a jump. Without a column, the line's
    /// last byte is the occurrence.
    #[cfg(test)]
    pub(crate) fn shows_toolbar(
        &self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> bool {
        self.resolve_at_column(name, from_file, line, column, role)
            .is_some_and(|resolved| toolbar_symbol(name, resolved.best) && resolved.unique)
    }

    /// A unique toolbar symbol, ignoring a column that belongs to another revision.
    ///
    /// A removed diff line is numbered in the base file. That number is not a
    /// byte in the review file, so scope lookup at that column is the wrong file.
    pub(crate) fn shows_toolbar_named(&self, name: &str, from_file: &str) -> bool {
        if is_path_keyword(name) || highlight_only(from_file) {
            return false;
        }
        let Some(hits) = self.by_name.get(name) else {
            return false;
        };
        let symbols: Vec<&Symbol> = hits
            .iter()
            .map(|index| &self.symbols[*index])
            .filter(|symbol| toolbar_symbol(name, symbol))
            .collect();
        let same: Vec<&Symbol> = symbols
            .iter()
            .copied()
            .filter(|symbol| symbol.path == from_file)
            .collect();
        if same.len() == 1 {
            return true;
        }
        same.is_empty() && symbols.len() == 1
    }

    /// The definition that sits on this line, with the other matches listed.
    pub(crate) fn pin<'a>(&'a self, name: &str, path: &str, line: u32) -> Option<Resolved<'a>> {
        let hits = self.by_name.get(name)?;
        let symbols: Vec<&Symbol> = hits.iter().map(|index| &self.symbols[*index]).collect();
        let position = symbols
            .iter()
            .position(|symbol| {
                symbol.path == path && symbol.start_line == line && symbol.is_field()
            })
            .or_else(|| {
                symbols
                    .iter()
                    .position(|symbol| symbol.path == path && symbol.start_line == line)
            })?;
        let best = symbols[position];
        let role = if best.is_field() {
            NameRole::Field
        } else {
            NameRole::Value
        };
        let alternatives = symbols
            .into_iter()
            .enumerate()
            .filter(|(index, symbol)| {
                *index != position && display_keeps(symbol.kind.as_str(), role)
            })
            .map(|(_, symbol)| symbol)
            .take(8)
            .collect();
        Some(Resolved {
            best,
            alternatives,
            unique: true,
        })
    }

    /// Resolve `name` at `column` on `line` using the same scope rule as a click.
    ///
    /// `column` is the name byte. None uses the last byte of the line.
    pub(crate) fn resolve_at_column<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> Option<Resolved<'a>> {
        if highlight_only(from_file) {
            return None;
        }
        if let (Some(line), Some(column)) = (line, column)
            && !self.identifier_at(from_file, line, column)
        {
            return None;
        }
        if let Some(best) = self.linked_symbol(from_file, line, column) {
            // A typed receiver determines the jump. Keep other fields with
            // this spelling available in Context.
            let alternatives = if role == NameRole::Field && best.is_field() {
                self.by_name
                    .get(name)
                    .into_iter()
                    .flatten()
                    .filter_map(|&index| self.symbols.get(index))
                    .filter(|symbol| symbol.is_field() && symbol.address != best.address)
                    .take(8)
                    .collect()
            } else {
                Vec::new()
            };
            return Some(Resolved {
                best,
                alternatives,
                unique: true,
            });
        }
        // `crate`, `self`, and `super` are keywords. A click on one is a module
        // path or it is nothing. It must not fall through to a symbol of that name.
        if is_path_keyword(name) {
            return None;
        }
        if let (Some(column), Some(&file_index)) = (column, self.file_at.get(from_file)) {
            let byte = byte_for(&self.files[file_index].model, line, Some(column));
            if let Some(site) = self.type_site_at(file_index, byte, name)
                && site.constrained
            {
                if site.overloaded && site.target.is_none() {
                    let packed = &self.files[file_index].model;
                    let mut choices = packed
                        .overloads
                        .iter()
                        .filter(|(start, _)| *start == site.start)
                        .filter_map(|&(_, id)| self.symbol_in(file_index, id));
                    return Some(Resolved {
                        best: choices.next()?,
                        alternatives: choices.collect(),
                        unique: false,
                    });
                }
                return self.resolve_type(name, Some(site.target?));
            }
        }
        if role == NameRole::Field {
            return self.resolve_fields(name, from_file);
        }
        if role == NameRole::Method {
            return self.resolve_method_call(name, from_file, line, column);
        }
        if let Some(file_index) = self.file_at.get(from_file).copied() {
            let packed = &self.files[file_index].model;
            let byte = byte_for(packed, line, column);
            // A semantic or module link above may supersede this rejection.
            // Without one, falling back to a bare name would resurrect it.
            if column.is_some() && self.rejected_call(from_file, byte) {
                return None;
            }
            if column.is_some()
                && let Some(site) = self.type_site_at(file_index, byte, name)
            {
                return self.resolve_type(name, site.target);
            }
            if let Some(name_id) = string_id(packed, name) {
                let kept = resolve_kept(packed, name_id, byte, |symbol| {
                    kept_kind(symbol, role)
                        && (symbol.role != reviewable_model::model::ROLE_TYPE_PARAM
                            || (symbol.name_byte..symbol.span_end).contains(&byte))
                });
                // An inherent impl is indexed as a container for its methods.
                // Its header uses the type declared in the enclosing module.
                if self.files[file_index].grammar == "rust"
                    && let ResolvedId::Unique(id) = kept
                    && let Some(container) = packed.symbols.get(crate::idx(id))
                    && container.kind == reviewable_model::model::KIND_IMPL
                    && container.name_byte == byte
                {
                    use reviewable_model::model::{KIND_ENUM, KIND_STRUCT, KIND_TYPE, KIND_UNION};
                    let declaration = resolve_kept(packed, name_id, byte, |s| {
                        s.parent == container.parent
                            && matches!(s.kind, KIND_STRUCT | KIND_ENUM | KIND_UNION | KIND_TYPE)
                    });
                    return self.finish_same_file(name, role, file_index, declaration);
                }
                if let Some(resolved) = self.finish_same_file(name, role, file_index, kept) {
                    return Some(resolved);
                }
            }
        }
        self.resolve_tree(name, role)
    }

    /// The function a method or call expression resolved to.
    ///
    /// An unknown receiver and a dynamic callee stay unresolved. They do not
    /// fall through to another function with the same display name.
    fn resolve_method_call<'a>(
        &'a self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
    ) -> Option<Resolved<'a>> {
        let file_index = self.file_at.get(from_file).copied()?;
        let packed = &self.files.get(file_index)?.model;
        let site_index = if column.is_some() {
            let byte = byte_for(packed, line, column);
            packed.sites.iter().position(|site| {
                site.ref_kind == reviewable_model::model::REF_CALL
                    && site.start <= byte
                    && byte < site.end
            })?
        } else {
            // A click records the line, not the column. One call of this name
            // on that line is the site. Two calls stay unresolved.
            let line_no = line?;
            let start = line_start(packed, line_no);
            let end = line_limit(packed, line_no);
            let name_id = string_id(packed, name)?;
            let mut hits = packed.sites.iter().enumerate().filter(|(_, site)| {
                site.ref_kind == reviewable_model::model::REF_CALL
                    && site.name == name_id
                    && site.start >= start
                    && site.start < end
            });
            let site_index = hits.next()?.0;
            if hits.next().is_some() {
                return None;
            }
            site_index
        };
        let resolved = reviewable_model::model::resolve_call_site(packed, site_index);
        if matches!(&resolved, reviewable_model::ResolvedId::Candidates(ids) if ids.is_empty()) {
            let site = &packed.sites[site_index];
            if let Some(call) = self.cross_file_call(from_file, site.start) {
                return Some(call);
            }
            // Java static imports and Type.method() previously used textual
            // lookup. Keep unique method matches without accepting an
            // unrelated method on an unknown receiver.
            if self.files[file_index].grammar != "java" {
                return None;
            }
            let hit = self.resolve_tree(name, NameRole::Method)?;
            if site.form == reviewable_model::model::CALL_BARE {
                return Some(hit);
            }
            let qualifier = packed.strings.get(crate::idx(site.qualifier))?;
            return (site.form == reviewable_model::model::CALL_METHOD
                && hit.unique
                && hit.best.enclosing.as_ref() == Some(qualifier))
            .then_some(hit);
        }
        self.finish_same_file(name, NameRole::Method, file_index, resolved)
    }

    fn cross_file_call<'a>(&'a self, from_file: &str, start: u32) -> Option<Resolved<'a>> {
        for call in &self.tree.calls {
            if call.start != start || call.target.is_empty() {
                continue;
            }
            let path = self.tree.paths.get(crate::idx(call.path_index))?;
            if path != from_file {
                continue;
            }
            let symbol = self
                .symbols
                .iter()
                .find(|symbol| call_targets_symbol(&call.target, symbol))?;
            return Some(Resolved {
                best: symbol,
                alternatives: Vec::new(),
                unique: true,
            });
        }
        None
    }

    fn finish_same_file<'a>(
        &'a self,
        name: &str,
        role: NameRole,
        file_index: usize,
        kept: ResolvedId,
    ) -> Option<Resolved<'a>> {
        let unique = match &kept {
            ResolvedId::Unique(_) => true,
            ResolvedId::Candidates(ids) => ids.len() == 1,
            _ => false,
        };
        let ids = match kept {
            ResolvedId::Unique(id) => vec![id],
            ResolvedId::Candidates(ids) if !ids.is_empty() => ids,
            _ => return None,
        };
        let best = self.symbol_in(file_index, ids[0])?;
        let mut alternatives: Vec<&Symbol> = ids
            .iter()
            .skip(1)
            .filter_map(|id| self.symbol_in(file_index, *id))
            .collect();
        alternatives.extend(self.other_defs(name, role, best));
        alternatives.truncate(8);
        Some(Resolved {
            best,
            alternatives,
            unique,
        })
    }

    fn resolve_type<'a>(&'a self, name: &str, target: Option<usize>) -> Option<Resolved<'a>> {
        if let Some(index) = target {
            return Some(Resolved {
                best: self.symbols.get(index)?,
                alternatives: Vec::new(),
                unique: true,
            });
        }
        // An unresolved annotation can still offer type candidates in Context.
        let mut candidates = self
            .by_name
            .get(name)?
            .iter()
            .filter_map(|&index| self.symbols.get(index))
            .filter(|symbol| super::references::is_type_symbol(symbol));
        Some(Resolved {
            best: candidates.next()?,
            alternatives: candidates.take(8).collect(),
            unique: false,
        })
    }

    fn resolve_fields<'a>(&'a self, name: &str, from_file: &str) -> Option<Resolved<'a>> {
        let mut same = Vec::new();
        let mut other = Vec::new();
        for (index, symbol) in self.symbols.iter().enumerate() {
            if symbol.name != name || !symbol.is_field() {
                continue;
            }
            if symbol.path == from_file {
                same.push(index);
            } else {
                other.push(index);
            }
        }
        if same.is_empty() && other.is_empty() {
            return None;
        }
        same.sort_by_key(|index| self.name_byte(*index));
        other.sort_by(|left, right| self.symbols[*left].path.cmp(&self.symbols[*right].path));
        if let Some(best_index) = same.first().copied() {
            let best = &self.symbols[best_index];
            let alternatives = same
                .into_iter()
                .skip(1)
                .chain(other)
                .take(8)
                .map(|index| &self.symbols[index])
                .collect();
            return Some(Resolved {
                best,
                alternatives,
                unique: true,
            });
        }
        let best = &self.symbols[other[0]];
        let alternatives = other
            .iter()
            .skip(1)
            .take(8)
            .map(|index| &self.symbols[*index])
            .collect();
        Some(Resolved {
            best,
            alternatives,
            // One field in another file is a click. Two stay a candidate list.
            unique: other.len() == 1,
        })
    }

    fn resolve_tree<'a>(&'a self, name: &str, role: NameRole) -> Option<Resolved<'a>> {
        let defs = self.tree_defs(name, role);
        if defs.is_empty() {
            return None;
        }
        let mut symbols = Vec::new();
        for def in defs {
            if let Some(symbol) = self.symbol_for_def(def) {
                symbols.push(symbol);
            }
        }
        let best = *symbols.first()?;
        let unique = symbols.len() == 1;
        let alternatives = symbols.into_iter().skip(1).take(8).collect();
        Some(Resolved {
            best,
            alternatives,
            unique,
        })
    }

    fn tree_defs(&self, name: &str, role: NameRole) -> Vec<&TreeDef> {
        self.tree
            .defs
            .iter()
            .filter(|def| def.name == name && tree_keeps(def.kind, role))
            .collect()
    }

    fn symbol_for_def(&self, def: &TreeDef) -> Option<&Symbol> {
        let path = self.tree.paths.get(crate::idx(def.path_index))?;
        self.symbols
            .iter()
            .find(|symbol| symbol.path == *path && symbol.address.ends_with(def.symbol.as_str()))
    }

    fn other_defs<'a>(&'a self, name: &str, role: NameRole, best: &Symbol) -> Vec<&'a Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| {
                symbol.name == name
                    && symbol.address != best.address
                    && display_keeps(symbol.kind.as_str(), role)
            })
            .take(8)
            .collect()
    }
}

pub(crate) fn toolbar_symbol(name: &str, symbol: &Symbol) -> bool {
    symbol.is_function() && !is_path_keyword(name)
}

/// Markdown and config files are colored. A word in one is not a symbol.
fn highlight_only(path: &str) -> bool {
    reviewable_model::is_highlight_only(Path::new(path))
}

fn kept_kind(symbol: &PackedSym, role: NameRole) -> bool {
    match role {
        NameRole::Value => symbol.kind != KIND_FIELD,
        NameRole::Method => symbol.kind == KIND_FN,
        NameRole::Field => symbol.kind == KIND_FIELD,
    }
}

fn tree_keeps(kind: u8, role: NameRole) -> bool {
    match role {
        NameRole::Field => kind == KIND_FIELD,
        NameRole::Method => kind == KIND_FN,
        NameRole::Value => kind != KIND_VAR && kind != KIND_FIELD,
    }
}

fn display_keeps(kind: &str, role: NameRole) -> bool {
    match role {
        NameRole::Field => kind == FIELD,
        NameRole::Method => kind == FUNCTION || kind == FIELD,
        NameRole::Value => kind != FIELD,
    }
}
