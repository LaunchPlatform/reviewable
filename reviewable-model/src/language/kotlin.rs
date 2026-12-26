//! Kotlin parameters and variable declarations have positional identifiers.
use tree_sitter::Node;

use super::{Definition, Language, NameUse, Scope, binding, named_container, syntax};
use crate::model::{
    KIND_CLASS, KIND_FIELD, KIND_FN, KIND_IFACE, KIND_TYPE, KIND_VAR, ROLE_ITEM, ROLE_LOCAL,
    ROLE_PARAM,
};

pub(super) struct Kotlin;
pub(super) static LANGUAGE: Kotlin = Kotlin;

// tree-sitter-kotlin-ng ships node types but no bundled highlight query.
const QUERY: &str = r#"
(identifier) @variable
(function_declaration name: (identifier) @function)
(call_expression . (identifier) @function)
(class_declaration name: (identifier) @type)
(user_type (identifier) @type)
[(number_literal) (float_literal)] @number
[(string_literal) (multiline_string_literal) (character_literal)] @string
[(line_comment) (block_comment)] @comment
["class" "interface" "fun" "val" "var" "typealias" "return" "if" "else" "when"
 "object" "import" "package" "private" "public" "override" "for" "while" "try"
 "catch" "throw" "as" "this" "super"] @keyword
"#;

impl Language for Kotlin {
    fn id(&self) -> &'static str {
        "kotlin"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["kt", "kts"]
    }
    fn grammar(&self) -> tree_sitter::Language {
        tree_sitter_kotlin_ng::LANGUAGE.into()
    }
    fn highlight_query(&self) -> Option<&'static str> {
        Some(QUERY)
    }
    fn call_callee<'a>(&self, call: Node<'a>) -> Option<Node<'a>> {
        call.named_child(0)
    }
    fn is_import_node(&self, kind: &str) -> bool {
        kind == "import"
    }

    fn name_use(&self, node: Node<'_>) -> Option<NameUse> {
        let parent = node.parent()?;
        if parent.kind() != "navigation_expression" || parent.named_child(0) == Some(node) {
            return None;
        }
        Some(
            if parent.parent().is_some_and(|call| {
                call.kind() == "call_expression" && self.call_callee(call) == Some(parent)
            }) {
                NameUse::Method
            } else {
                NameUse::Field
            },
        )
    }

    fn define<'a>(&self, node: Node<'a>, scope: &Scope<'_>) -> Option<Definition<'a>> {
        let (kind, role) = match node.kind() {
            "class_declaration" if syntax::keyword_is(node, scope.src, "interface") => {
                return named_container(KIND_IFACE, ROLE_ITEM, node);
            }
            "class_declaration" | "object_declaration" => {
                return named_container(KIND_CLASS, ROLE_ITEM, node);
            }
            "function_declaration" => return named_container(KIND_FN, ROLE_ITEM, node),
            "type_alias" => {
                return Some(binding(
                    KIND_TYPE,
                    ROLE_ITEM,
                    node.child_by_field_name("type")?,
                ));
            }
            "class_parameter"
                if syntax::keyword_is(node, scope.src, "val")
                    || syntax::keyword_is(node, scope.src, "var") =>
            {
                (KIND_FIELD, ROLE_ITEM)
            }
            "parameter" | "class_parameter" => (KIND_VAR, ROLE_PARAM),
            "variable_declaration"
                if !scope.in_function() && scope.container != crate::model::NONE =>
            {
                (KIND_FIELD, ROLE_ITEM)
            }
            "variable_declaration" => (KIND_VAR, ROLE_LOCAL),
            _ => return None,
        };
        let mut cursor = node.walk();
        let name = node
            .named_children(&mut cursor)
            .find(|child| child.kind() == "identifier")?;
        if node.kind() == "variable_declaration" {
            let mut parent = node.parent()?;
            if parent.kind() == "multi_variable_declaration" {
                parent = parent.parent()?;
            }
            if parent.kind() == "for_statement" {
                // Kotlin has no body field. The statement follows the closing
                // parenthesis and can be a single expression or a block.
                let mut cursor = parent.walk();
                let body = parent
                    .children(&mut cursor)
                    .skip_while(|child| child.kind() != ")")
                    .find(|child| child.is_named() && !child.is_extra())?;
                return syntax::loop_bindings([name], body, body);
            }
        }
        Some(binding(kind, role, name))
    }
}
