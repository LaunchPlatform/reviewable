//! Call paths: the callers of one function address, one more hop, and its callees.

use reviewable_model::PackedFile;

use super::CallEdgeKind;
use super::CallPath;
use super::CallSite;
use super::Symbol;
use super::SymbolIndex;
use super::call_sites::caller_symbol;
use super::call_targets_symbol;
use super::origin_is;
use super::same_symbol;

const MAX_DIRECT: usize = 8;
const MAX_GRAND: usize = 3;
const MAX_CHAINS: usize = 16;

impl SymbolIndex {
    /// Callers and callees of the one function named `name`.
    ///
    /// Production graphs call [`Self::call_path_for`]. This entry stays for
    /// tests that a shared display name does not merge two addresses.
    ///
    /// Two functions that share the display name do not share this path. The
    /// chains stay empty until the caller picks one address with
    /// [`Self::call_path_for`]. A caller is a function that contains a call
    /// resolved to that address, or that passes the function by value
    /// (`any(name)`, `module::name`) when that use resolves to the same
    /// address. A different function with the same display name does not.
    #[cfg(test)]
    pub(crate) fn textual_call_path(&self, name: &str) -> CallPath {
        let functions = self.functions_named(name);
        if let [only] = functions.as_slice() {
            return self.call_path_for(&self.symbols[*only].address);
        }
        CallPath {
            target: name.to_owned(),
            address: String::new(),
            chains: Vec::new(),
            callees: Vec::new(),
            truncated: false,
            definitions: functions.len(),
        }
    }

    /// Callers of the symbol at `address`, plus one more hop, and its direct
    /// callees. Edges are the calls that resolved to that address.
    pub(crate) fn call_path_for(&self, address: &str) -> CallPath {
        let Some(target_index) = self
            .symbols
            .iter()
            .position(|symbol| symbol.address == address && symbol.is_function())
        else {
            return CallPath {
                target: String::new(),
                address: address.to_owned(),
                chains: Vec::new(),
                callees: Vec::new(),
                truncated: false,
                definitions: 0,
            };
        };
        let name = self.symbols[target_index].name.clone();
        let definitions = self.functions_named(&name).len();
        let mut chains = Vec::new();
        let mut truncated = false;
        'callers: for (direct_count, caller_index) in
            self.caller_indexes(target_index).into_iter().enumerate()
        {
            if direct_count >= MAX_DIRECT {
                truncated = true;
                break;
            }
            if chains.len() >= MAX_CHAINS {
                truncated = true;
                break;
            }
            let grand_indexes = self.caller_indexes(caller_index);
            let kept_grands: Vec<usize> = {
                let caller = &self.symbols[caller_index];
                grand_indexes
                    .iter()
                    .copied()
                    .filter(|&index| {
                        self.symbols
                            .get(index)
                            .is_some_and(|grand| !same_symbol(grand, caller))
                    })
                    .take(MAX_GRAND)
                    .collect()
            };
            if kept_grands.is_empty() {
                chains.push(self.chain(caller_index, &[], Some(target_index)));
                continue;
            }
            for grand in kept_grands {
                if chains.len() >= MAX_CHAINS {
                    truncated = true;
                    break 'callers;
                }
                chains.push(self.chain(caller_index, &[grand], Some(target_index)));
            }
        }
        let callees = self.callee_sites(target_index);
        CallPath {
            target: name,
            address: address.to_owned(),
            chains,
            callees,
            truncated,
            definitions,
        }
    }

    fn functions_named(&self, name: &str) -> Vec<usize> {
        self.symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| symbol.name == name && symbol.is_function())
            .map(|(index, _)| index)
            .collect()
    }

    /// Functions that call the symbol at `target_index`.
    ///
    /// Same-file edges come from that file's caller slice. Cross-file edges
    /// come from the tree model, typed Rust receiver resolution, and (when
    /// trusted) rust-analyzer semantic links.
    fn caller_indexes(&self, target_index: usize) -> Vec<usize> {
        let mut found = self.same_file_caller_indexes(target_index);
        for caller in self.cross_file_caller_indexes(target_index) {
            if !found.contains(&caller) {
                found.push(caller);
            }
        }
        for call in self.extra_calls() {
            if call.target_index == target_index && !found.contains(&call.caller_index) {
                found.push(call.caller_index);
            }
        }
        found
    }

    fn same_file_caller_indexes(&self, target_index: usize) -> Vec<usize> {
        let Some((file_index, packed_id)) = self.origin.get(target_index).copied() else {
            return Vec::new();
        };
        let Some(file) = self.files.get(crate::idx(file_index)) else {
            return Vec::new();
        };
        let Some(range) = caller_range(&file.model, packed_id) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for packed in file.model.caller_ids[range].iter().copied() {
            let Some(index) = self.symbol_position(file_index, packed) else {
                continue;
            };
            if self.symbols.get(index).is_some_and(Symbol::is_function) {
                found.push(index);
            }
        }
        found
    }

    fn cross_file_caller_indexes(&self, target_index: usize) -> Vec<usize> {
        let Some(target) = self.symbols.get(target_index) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for call in &self.tree.calls {
            if !call_targets_symbol(&call.target, target) {
                continue;
            }
            let Some(path) = self.tree.paths.get(crate::idx(call.path_index)) else {
                continue;
            };
            if path == &target.path {
                continue;
            }
            let Some(index) = self.symbols.iter().position(|symbol| {
                symbol.is_function() && symbol.path == *path && origin_is(&call.origin, symbol)
            }) else {
                continue;
            };
            if !found.contains(&index) {
                found.push(index);
            }
        }
        found
    }

    /// Kind of the edge from `from_id` to `to_id`.
    ///
    /// Both ids are symbol addresses (or the legacy `path:line:name` label).
    /// A value pass is [`CallEdgeKind::Value`] only when every recorded site
    /// between those two functions is a value pass. One direct call keeps the
    /// edge direct. A missing site stays direct.
    pub(crate) fn call_edge_kind(&self, from_id: &str, to_id: &str) -> CallEdgeKind {
        let Some(caller) = caller_symbol(self, from_id) else {
            return CallEdgeKind::Direct;
        };
        let Some(target) = caller_symbol(self, to_id) else {
            return CallEdgeKind::Direct;
        };
        let mut saw_value = false;
        for call in &self.tree.calls {
            if !call_targets_symbol(&call.target, target) {
                continue;
            }
            let Some(path) = self.tree.paths.get(crate::idx(call.path_index)) else {
                continue;
            };
            if path != &caller.path || !origin_is(&call.origin, caller) {
                continue;
            }
            if !call.value {
                return CallEdgeKind::Direct;
            }
            saw_value = true;
        }
        for call in self.extra_calls() {
            let Some(call_caller) = self.symbols.get(call.caller_index) else {
                continue;
            };
            let Some(call_target) = self.symbols.get(call.target_index) else {
                continue;
            };
            if !same_symbol(call_caller, caller) || !same_symbol(call_target, target) {
                continue;
            }
            if !call.value {
                return CallEdgeKind::Direct;
            }
            saw_value = true;
        }
        if saw_value {
            CallEdgeKind::Value
        } else {
            CallEdgeKind::Direct
        }
    }

    fn callee_sites(&self, origin_index: usize) -> Vec<CallSite> {
        let mut found = self.same_file_callee_indexes(origin_index);
        for callee in self.cross_file_callee_indexes(origin_index) {
            if !found.contains(&callee) {
                found.push(callee);
            }
        }
        for call in self.extra_calls() {
            if call.caller_index == origin_index
                && call.target_index != origin_index
                && !found.contains(&call.target_index)
            {
                found.push(call.target_index);
            }
        }
        found
            .into_iter()
            .filter(|index| self.symbols.get(*index).is_some())
            .map(|index| self.site_of(index))
            .collect()
    }

    fn same_file_callee_indexes(&self, origin_index: usize) -> Vec<usize> {
        let Some((file_index, packed_id)) = self.origin.get(origin_index).copied() else {
            return Vec::new();
        };
        let Some(file) = self.files.get(crate::idx(file_index)) else {
            return Vec::new();
        };
        let Some(range) = callee_range(&file.model, packed_id) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for packed in file.model.callee_ids[range].iter().copied() {
            let Some(index) = self.symbol_position(file_index, packed) else {
                continue;
            };
            if self.symbols.get(index).is_some_and(Symbol::is_function) {
                found.push(index);
            }
        }
        found
    }

    fn cross_file_callee_indexes(&self, origin_index: usize) -> Vec<usize> {
        let Some(origin) = self.symbols.get(origin_index) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for call in &self.tree.calls {
            if call.target.is_empty() || !origin_is(&call.origin, origin) {
                continue;
            }
            let Some(path) = self.tree.paths.get(crate::idx(call.path_index)) else {
                continue;
            };
            if path != &origin.path {
                continue;
            }
            let Some(index) = self.symbols.iter().position(|symbol| {
                symbol.is_function() && call_targets_symbol(&call.target, symbol)
            }) else {
                continue;
            };
            if index != origin_index && !found.contains(&index) {
                found.push(index);
            }
        }
        found
    }
}

impl SymbolIndex {
    fn chain(&self, caller: usize, grands: &[usize], target: Option<usize>) -> Vec<CallSite> {
        let mut sites = Vec::new();
        for &grand in grands {
            sites.push(self.site_of(grand));
        }
        sites.push(self.site_of(caller));
        if let Some(target) = target {
            sites.push(self.site_of(target));
        }
        sites
    }

    fn site_of(&self, symbol_index: usize) -> CallSite {
        let symbol = &self.symbols[symbol_index];
        CallSite {
            name: symbol.name.clone(),
            path: symbol.path.clone(),
            line: symbol.start_line,
            address: symbol.address.clone(),
            test: self.name_byte_is_test(symbol_index),
        }
    }
}

fn caller_range(file: &PackedFile, packed_id: u32) -> Option<std::ops::Range<usize>> {
    packed_range(&file.caller_range, &file.caller_ids, packed_id)
}

fn callee_range(file: &PackedFile, packed_id: u32) -> Option<std::ops::Range<usize>> {
    packed_range(&file.callee_range, &file.callee_ids, packed_id)
}

fn packed_range(ranges: &[u32], ids: &[u32], packed_id: u32) -> Option<std::ops::Range<usize>> {
    let slot = usize::try_from(packed_id).ok()?.checked_mul(2)?;
    let start = usize::try_from(*ranges.get(slot)?).ok()?;
    let end = usize::try_from(*ranges.get(slot + 1)?).ok()?;
    if start <= end && end <= ids.len() {
        Some(start..end)
    } else {
        None
    }
}
