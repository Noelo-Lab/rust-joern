//! C++ names, templates, classes, lambdas and scopes.

use super::*;

impl Parser<'_> {
    pub(super) fn collect_class_fields(
        &self,
        scope: &str,
        start: usize,
        end: usize,
    ) -> Vec<(String, String)> {
        let mut fields = Vec::new();
        let mut at = start;
        while at < end {
            if matches!(self.text(at), "public" | "private" | "protected")
                && self.text(at + 1) == ":"
            {
                at += 2;
                continue;
            }
            let from = at;
            while at < end && !matches!(self.text(at), ";" | "{") {
                if matches!(self.text(at), "(" | "[") {
                    at = self.matching(at, end).map_or(end, |close| close + 1);
                } else {
                    at += 1;
                }
            }
            if at >= end {
                break;
            }
            let header = self.function_header(from, at);
            if let Some(body) = header
                .as_ref()
                .and_then(|header| self.constructor_body_after_initializers(header, scope, at, end))
            {
                at = body;
            }
            let method = header.is_some();
            if self.text(at) == "{" {
                at = self.matching(at, end).map_or(end, |close| close + 1);
                if method {
                    continue;
                }
                while at < end && self.text(at) != ";" {
                    at += 1;
                }
            }
            if !method
                && !self.operator_declarator(from, at)
                && !(from..at).any(|i| {
                    matches!(
                        self.text(i),
                        "static" | "typedef" | "using" | "struct" | "class" | "union" | "enum"
                    )
                })
            {
                let base = self.specifier_end(from, at);
                for (a, b) in self.split_ranges(base, at, ",") {
                    if let (Some(name), _) = self.declarator_name(a, b) {
                        fields.push((
                            self.text(name).into(),
                            self.declarator_type(from, base, Some(name), b),
                        ));
                    }
                }
            }
            at += 1;
        }
        fields
    }

    /// `operator Foo *() const` declares no object named `Foo`.
    pub(super) fn operator_declarator(&self, start: usize, end: usize) -> bool {
        self.cpp
            && (start..end)
                .take_while(|&i| self.text(i) != "=")
                .any(|i| self.text(i) == "operator")
    }

    /// The type tokens after `->` in a function declarator's suffix.
    pub(super) fn trailing_return(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let mut cursor = start;
        while cursor < end && self.text(cursor) != "->" {
            cursor = match self.text(cursor) {
                "(" | "[" => self.matching(cursor, end)? + 1,
                _ => cursor + 1,
            };
        }
        let first = cursor + 1;
        let last = (first..end)
            .find(|&i| matches!(self.text(i), "override" | "final" | "requires" | "=" | "{"))
            .unwrap_or(end);
        (first < last).then_some((first, last))
    }

    pub(super) fn scalar_constructor_class(
        &self,
        scope: &str,
        start: usize,
        open: usize,
        end: usize,
        fields: &[(String, String)],
    ) -> Option<HashMap<String, String>> {
        if (start..open).any(|i| matches!(self.text(i), ":" | "union" | "template")) {
            return None;
        }
        let mut collected = Vec::new();
        let mut pointer_types = HashMap::new();
        let mut class_type_alias = false;
        let mut at = open + 1;
        while at < end {
            if matches!(self.text(at), "public" | "private" | "protected")
                && self.text(at + 1) == ":"
            {
                at += 2;
                continue;
            }
            if self.text(at) == ";" {
                at += 1;
                continue;
            }
            let from = at;
            while at < end && !matches!(self.text(at), ";" | "{") {
                if matches!(self.text(at), "(" | "[") {
                    let close = self.matching(at, end)?;
                    at = close + 1;
                } else {
                    at += 1;
                }
            }
            if at == end || (from..at).any(|i| self.text(i) == "virtual") {
                return None;
            }
            if (from..at).any(|i| self.text(i) == "(" && self.text(i + 1) == "*") {
                return None;
            }
            if let Some(header) = self.function_header(from, at) {
                if self.text(at) == "{" {
                    if let Some(body) =
                        self.constructor_body_after_initializers(&header, scope, at, end)
                    {
                        at = body;
                    }
                    let close = self.matching(at, end)?;
                    at = close;
                }
                at += 1;
                continue;
            }
            let type_alias = (from..at).any(|i| matches!(self.text(i), "typedef" | "using"));
            class_type_alias |= type_alias;
            if type_alias || (from..at).any(|i| self.text(i) == "static") {
                if self.text(at) != ";" {
                    return None;
                }
                at += 1;
                continue;
            }
            if self.text(at) != ";"
                || (from..at).any(|i| {
                    matches!(
                        self.text(i),
                        "[" | "]"
                            | "&"
                            | "&&"
                            | ":"
                            | "="
                            | "("
                            | "struct"
                            | "class"
                            | "union"
                            | "enum"
                            | "auto"
                    )
                })
            {
                return None;
            }
            let base = self.specifier_end(from, at);
            for (a, b) in self.split_ranges(base, at, ",") {
                let (Some(name), suffix) = self.declarator_name(a, b) else {
                    return None;
                };
                let ty = self.declarator_type(from, base, Some(name), b);
                let scalar = ty.split_whitespace().all(|word| {
                    matches!(
                        word,
                        "bool"
                            | "char"
                            | "signed"
                            | "unsigned"
                            | "short"
                            | "int"
                            | "long"
                            | "float"
                            | "double"
                            | "const"
                            | "volatile"
                    )
                });
                // Only plain pointer declarators are admitted for nominal pointees.
                if !scalar && !(a..name).any(|i| self.text(i) == "*") {
                    return None;
                }
                if suffix == b
                    && let Some(spelling) = self.plain_pointer_spelling(from, base, a, name)
                {
                    pointer_types.insert(self.text(name).to_string(), spelling);
                }
                collected.push((self.text(name).to_string(), ty));
            }
            at += 1;
        }
        let field_names: HashSet<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
        if collected != fields || field_names.len() != fields.len() {
            return None;
        }
        // The field and parameter spellings must resolve in the same class
        // scope. Leave class-local aliases and shadowed type names unproved.
        if class_type_alias {
            pointer_types.clear();
        } else {
            pointer_types.retain(|_, spelling| {
                !spelling
                    .split_ascii_whitespace()
                    .any(|word| field_names.contains(word))
            });
        }
        Some(pointer_types)
    }

    pub(super) fn plain_pointer_spelling(
        &self,
        start: usize,
        base: usize,
        declarator: usize,
        name: usize,
    ) -> Option<String> {
        // Keep pointee cv qualifiers exactly. A single plain '*' cannot
        // involve array adjustment, pointer-to-member types or a volatile
        // pointer read. Check the complete token ranges before comparing.
        if self.text(declarator) != "*"
            || name != declarator + 1
            || (start..base)
                .chain(declarator..=name)
                .any(|i| self.tokens[i].macro_recovery || self.tokens[i].macro_expansion)
        {
            return None;
        }
        let words: Vec<_> = (start..base).map(|i| self.text(i)).collect();
        let mut pointee = words
            .iter()
            .copied()
            .filter(|word| !matches!(*word, "const" | "volatile"));
        let first = pointee.next()?;
        if pointee.next().is_some()
            || (!self.type_word(first)
                && (!self.explicit_types.contains(first)
                    || self.supplied_type_names.contains(first)))
            || matches!(first, "auto" | "__auto_type")
        {
            return None;
        }
        Some(words.join(" "))
    }

    pub(super) fn plain_pointer_parameters(
        &self,
        start: usize,
        end: usize,
    ) -> HashMap<String, String> {
        let mut spellings = HashMap::new();
        let mut names = HashSet::new();
        for (start, end) in self.split_ranges(start, end, ",") {
            let base = self.specifier_end(start, end);
            if let (Some(name), after) = self.declarator_name(base, end) {
                let name_text = self.text(name);
                if !names.insert(name_text) {
                    return HashMap::new();
                }
                if after == end
                    && let Some(spelling) = self.plain_pointer_spelling(start, base, base, name)
                    && !spelling
                        .split_ascii_whitespace()
                        .any(|word| names.contains(word))
                {
                    spellings.insert(name_text.to_string(), spelling);
                }
            }
        }
        spellings
    }

    pub(super) fn remember_class_alias(&mut self, name: &str) {
        if let Some(undo) = self
            .consteval_alias_undo
            .last_mut()
            .or_else(|| self.class_alias_undo.last_mut())
        {
            undo.entry(name.to_string()).or_insert_with(|| AliasUndo {
                alias: self.type_aliases.get(name).cloned(),
                was_type: self.types.contains(name),
                was_explicit: self.explicit_types.contains(name),
            });
        }
    }

    pub(super) fn restore_aliases(&mut self, aliases: HashMap<String, AliasUndo>) {
        for (name, undo) in aliases {
            if let Some(alias) = undo.alias {
                self.type_aliases.insert(name.clone(), alias);
            } else {
                self.type_aliases.remove(&name);
            }
            if !undo.was_type {
                self.types.remove(&name);
            }
            if !undo.was_explicit {
                self.explicit_types.remove(&name);
            }
        }
    }

    pub(super) fn resolve_class_name(&self, name: &str) -> Option<String> {
        self.resolve_class(name, &|candidate| self.class_scopes.contains(candidate))
    }

    /// Resolve a type name, which may name a class that is only declared.
    pub(super) fn resolve_class_type(&self, name: &str) -> Option<String> {
        self.resolve_class(name, &|candidate| {
            self.class_scopes.contains(candidate) || self.declared_classes.contains(candidate)
        })
    }

    pub(super) fn resolve_class(&self, name: &str, known: &dyn Fn(&str) -> bool) -> Option<String> {
        let raw = name.trim_start_matches("::");
        if name.starts_with("::") {
            return known(raw).then(|| raw.to_string());
        }
        let mut scope = self.lexical_scope.as_str();
        while !scope.is_empty() {
            let candidate = format!("{scope}::{raw}");
            if known(&candidate) {
                return Some(candidate);
            }
            scope = scope.rsplit_once("::").map_or("", |(owner, _)| owner);
        }
        if known(raw) {
            return Some(raw.to_string());
        }
        let (head, suffix) = raw
            .split_once("::")
            .map_or((raw, ""), |(head, tail)| (head, tail));
        if let Some(imported) = self.imports.get(head) {
            let candidate = if suffix.is_empty() {
                imported.clone()
            } else {
                format!("{imported}::{suffix}")
            };
            if known(&candidate) {
                return Some(candidate);
            }
        }
        let candidates: HashSet<_> = self
            .using_namespaces
            .iter()
            .map(|namespace| format!("{namespace}::{raw}"))
            .filter(|candidate| known(candidate))
            .collect();
        (candidates.len() == 1).then(|| candidates.into_iter().next().unwrap())
    }

    pub(super) fn template_id_end(&self, start: usize, end: usize) -> bool {
        let mut depth = 0usize;
        for i in (start..end).rev() {
            match self.text(i) {
                ">" => depth += 1,
                ">>" => depth += 2,
                "<" if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        return i > start && self.tokens[i - 1].kind == TokenKind::Identifier;
                    }
                }
                ";" | "=" => return false,
                _ => {}
            }
        }
        false
    }

    pub(super) fn lambda_end(&self, start: usize, end: usize) -> Option<usize> {
        if !self.cpp || self.text(start) != "[" {
            return None;
        }
        let mut i = self.matching(start, end)? + 1;
        if self.text(i) == "(" {
            i = self.matching(i, end)? + 1;
        }
        while matches!(
            self.text(i),
            "mutable" | "constexpr" | "consteval" | "noexcept"
        ) {
            let noexcept = self.text(i) == "noexcept";
            i += 1;
            if noexcept && self.text(i) == "(" {
                i = self.matching(i, end)? + 1;
            }
        }
        while let Some(after) = self.skip_attribute(i, end) {
            i = after;
        }
        if self.text(i) == "->" {
            i += 1;
            while i < end && self.text(i) != "{" {
                i = if self.text(i) == "(" {
                    self.matching(i, end)? + 1
                } else {
                    i + 1
                };
            }
        }
        (self.text(i) == "{")
            .then(|| self.matching(i, end).map(|close| close + 1))
            .flatten()
    }

    pub(super) fn cpp_qualified_pointer_template_argument(
        &self,
        start: usize,
        star: usize,
        end: usize,
    ) -> bool {
        if !self.cpp || self.text(star) != "*" || self.text(star + 1) != "," {
            return false;
        }
        // A trailing star before a comma can end a type-id in a qualified
        // template owner. The expression parser must also recognize the
        // complete qualified callee within the same expression range.
        for open in (start + 1..star).rev() {
            if self.text(open) != "<" || self.tokens[open - 1].kind != TokenKind::Identifier {
                continue;
            }
            let Some(close) = self.angle_close(open, end) else {
                continue;
            };
            if close <= star + 1 || self.text(close + 1) != "::" {
                continue;
            }
            let owner = open - 1 - usize::from(open >= start + 2 && self.text(open - 2) == "::");
            if !self
                .cpp_expression_name_end(owner, end, false)
                .is_some_and(|after| after > close + 2 && after < end && self.text(after) == "(")
            {
                continue;
            }
            return self
                .split_ranges(open + 1, close, ",")
                .into_iter()
                .any(|(a, b)| {
                    b == star + 1
                        && !self.variables.contains(self.text(a))
                        && self.is_type_range(a, b)
                });
        }
        false
    }

    /// Consume a C++ expression name as components, including template-ids
    /// between scope separators, operator-function-ids and member destructor-ids.
    /// Template arguments are not executable comparison nodes.
    pub(super) fn cpp_expression_name_end(
        &self,
        start: usize,
        end: usize,
        member: bool,
    ) -> Option<usize> {
        self.cpp_expression_name(start, end, member)
            .map(|name| name.end)
    }

    pub(super) fn expression_template_close(&self, start: usize, end: usize) -> Option<usize> {
        // A speculative template-id cannot reach a '>' beyond the current
        // expression. Balanced groups can contain their own operators.
        let mut depth = 1;
        let mut cursor = start + 1;
        while cursor < end {
            match self.text(cursor) {
                "(" | "[" | "<:" | "{" | "<%" => {
                    cursor = self.matching(cursor, end)? + 1;
                    continue;
                }
                ")" | "]" | ":>" | "}" | "%>" | ";" => return None,
                "<" => depth += 1,
                ">" => depth -= 1,
                ">>" if depth >= 2 => depth -= 2,
                ">>" => return None,
                _ => {}
            }
            if depth == 0 {
                return Some(cursor);
            }
            cursor += 1;
        }
        None
    }

    pub(super) fn braced_type_spelling(&self, name: &str) -> bool {
        self.explicit_types.contains(name)
            && !self.variable_types.contains_key(name)
            && (!self.supplied_type_names.contains(name) || !self.variables.contains(name))
    }

    pub(super) fn template_subscript_follows(&self, open: usize, close: usize, end: usize) -> bool {
        let bracket = close + 1;
        if bracket >= end || self.text(bracket) != "[" {
            return false;
        }
        let Some(index_end) = self.matching(bracket, end).filter(|&i| i > bracket + 1) else {
            return false;
        };
        let next = alternative_operator(self.text(index_end + 1));
        // A lambda capture can follow the comparison operator '>'. Only
        // accept continuations that rule out a lambda declarator or body.
        if !(matches!(
            next,
            "" | ")" | "]" | ":>" | "," | ";" | "." | "++" | "--" | "?" | ":"
        ) || next == "[" && self.text(index_end + 2) != "["
            || next != "<" && binary_precedence(next).is_some())
        {
            return false;
        }
        let mut cursor = open + 1;
        while cursor < close {
            match self.text(cursor) {
                "(" | "[" | "<:" | "{" | "<%" => {
                    let Some(end) = self.matching(cursor, close) else {
                        return false;
                    };
                    cursor = end + 1;
                }
                ")" | "]" | ":>" | "}" | "%>" | ";" => return false,
                _ => cursor += 1,
            }
        }
        true
    }

    pub(super) fn terminal_template_arguments(
        &self,
        open: usize,
        close: usize,
        end: usize,
    ) -> bool {
        // A terminal '>' has no right operand. Use this evidence only within
        // a complete expression range and keep nested groups inside it.
        if close + 1 != end || !matches!(self.text(end), ";" | ")" | "]" | "," | "}") {
            return false;
        }
        let mut cursor = open + 1;
        let mut depth = 1;
        while cursor <= close {
            match self.text(cursor) {
                "(" | "[" | "<:" | "{" | "<%" => {
                    let Some(group_end) = self.matching(cursor, close) else {
                        return false;
                    };
                    cursor = group_end + 1;
                    continue;
                }
                ")" | "]" | ":>" | "}" | "%>" | ";" => return false,
                "<" => depth += 1,
                ">" => depth -= 1,
                ">>" => depth -= 2,
                _ => {}
            }
            if depth <= 0 {
                return cursor == close && depth == 0;
            }
            cursor += 1;
        }
        false
    }

    pub(super) fn cpp_expression_name(
        &self,
        start: usize,
        end: usize,
        member: bool,
    ) -> Option<CppExpressionName> {
        self.cpp_name(start, end, member, false)
    }

    pub(super) fn cpp_name(
        &self,
        start: usize,
        end: usize,
        member: bool,
        type_context: bool,
    ) -> Option<CppExpressionName> {
        if !self.cpp {
            return None;
        }
        let mut cursor = start + usize::from(self.text(start) == "::");
        loop {
            let destructor_marker = cursor;
            let destructor = member && alternative_operator(self.text(cursor)) == "~";
            if destructor {
                cursor += 1;
            }
            if cursor >= end
                || self.tokens.get(cursor)?.kind != TokenKind::Identifier
                || (destructor && self.text(cursor) == "operator")
            {
                return None;
            }
            let component = cursor;
            if self.text(cursor) == "operator" {
                if type_context {
                    return None;
                }
                cursor += 1;
                match self.text(cursor) {
                    "[" if self.text(cursor + 1) == "]" => cursor += 2,
                    "(" if self.text(cursor + 1) == ")" => cursor += 2,
                    "new" | "delete" => {
                        cursor += 1;
                        if self.text(cursor) == "[" && self.text(cursor + 1) == "]" {
                            cursor += 2;
                        }
                    }
                    "+" | "-" | "*" | "/" | "%" | "^" | "&" | "|" | "~" | "!" | "=" | "<" | ">"
                    | "+=" | "-=" | "*=" | "/=" | "%=" | "^=" | "&=" | "|=" | "<<" | ">>"
                    | "<<=" | ">>=" | "==" | "!=" | "<=" | ">=" | "<=>" | "&&" | "||" | "++"
                    | "--" | "," | "->*" | "->" => cursor += 1,
                    _ => return None,
                }
                if self.text(cursor) == "<"
                    && let Some(close) = self.expression_template_close(cursor, end)
                    && self.text(close + 1) == "("
                {
                    cursor = close + 1;
                }
            } else {
                cursor += 1;
                if self.text(cursor) == "<"
                    && (type_context
                        || member
                        || component > start
                        || !self.variables.contains(self.text(component))
                        || self.function_returns.contains_key(self.text(component)))
                    && let Some(close) = self.expression_template_close(cursor, end)
                    && (type_context
                        || matches!(self.text(close + 1), "::" | "(")
                        || (component > start
                            && self.text(component - 1) == "::"
                            && (self.logical_template_operand(start, cursor, close, end)
                                || self.template_subscript_follows(cursor, close, end)
                                || self.terminal_template_arguments(cursor, close, end))))
                {
                    cursor = close + 1;
                }
            }
            if destructor || self.text(cursor) != "::" {
                return (cursor <= end).then_some(CppExpressionName {
                    end: cursor,
                    destructor: destructor.then_some(destructor_marker),
                });
            }
            cursor += 1;
            if self.text(cursor) == "template" {
                cursor += 1;
            }
        }
    }

    pub(super) fn braced_type_name(&self, name: &str, start: usize) -> bool {
        if self.explicit_types.contains(name) {
            return self.braced_type_spelling(name);
        }
        if self.supplied_type_names.is_empty() || !name.contains("::") {
            return false;
        }
        // Compare the supplied type with its identifier tokens. Keep the
        // original spelling on the expression for graph code and source spans.
        let first = start + usize::from(self.text(start) == "::");
        let components = &self.tokens[first..self.pos];
        if components.iter().enumerate().any(|(index, token)| {
            if index % 2 == 0 {
                token.kind != TokenKind::Identifier
            } else {
                self.text(first + index) != "::"
            }
        }) {
            return false;
        }
        let canonical = (start..self.pos)
            .map(|index| self.text(index))
            .collect::<String>();
        self.supplied_type_names.contains(&canonical) && !self.variables.contains(&canonical)
    }

    pub(super) fn logical_template_operand(
        &self,
        start: usize,
        open: usize,
        close: usize,
        end: usize,
    ) -> bool {
        let next = alternative_operator(self.text(close + 1));
        let left = close + 1 < end && matches!(next, "&&" | "||");
        // A right operand can end at a delimiter inside the parser's
        // current range, for example at the semicolon of a return.
        let right = start > 0
            && matches!(alternative_operator(self.text(start - 1)), "&&" | "||")
            && matches!(next, ";" | ")" | "]" | ":>" | "," | "}");
        if !left && !right {
            return false;
        }
        let mut cursor = open + 1;
        let mut depth = 1;
        while cursor <= close {
            match self.text(cursor) {
                "(" | "[" | "<:" | "{" | "<%" => {
                    let Some(group_end) = self.matching(cursor, close) else {
                        return false;
                    };
                    cursor = group_end;
                }
                ")" | "]" | ":>" | "}" | "%>" | ";" => return false,
                "<" => depth += 1,
                ">" => depth -= 1,
                ">>" => depth -= 2,
                _ => {}
            }
            if depth <= 0 {
                return cursor == close && depth == 0;
            }
            cursor += 1;
        }
        false
    }

    pub(super) fn closure_expression<'a>(&'a self, expression: &'a Expr) -> Option<&'a Closure> {
        closure_expression(expression, &self.variable_closures)
    }

    pub(super) fn lambda_expression(&mut self) -> Expr {
        let start = self.pos;
        let Some(capture_end) = self.matching(start, self.limit) else {
            self.diagnose(start, start + 1, "unterminated lambda capture list");
            self.pos += 1;
            return Expr {
                kind: ExprKind::Unknown("[".into()),
                span: self.span(start, self.pos),
            };
        };
        // Captures are not expression AST children in c2cpg 4.0.150, including
        // init captures. Their body identifiers use the surrounding scope.
        self.pos = capture_end + 1;
        let inherited_bindings = self
            .variable_types
            .iter()
            .map(|(name, ty)| (name.clone(), ty.clone()))
            .collect();
        let inherited_closures = self
            .variable_closures
            .iter()
            .map(|(name, closure)| (name.clone(), closure.clone()))
            .collect();
        let name = format!("<lambda>{}", self.lambda_counter);
        self.lambda_counter += 1;
        let full_name = if self.function_full_name.is_empty() {
            name.clone()
        } else {
            format!("{}.{}", self.function_full_name, name)
        };
        let mut parameter_types = Vec::new();
        let parameters = if self.at("(") {
            let open = self.pos;
            let close = self.matching(open, self.limit).unwrap_or(self.limit);
            parameter_types = self
                .split_ranges(open + 1, close, ",")
                .into_iter()
                .filter(|(a, b)| a < b)
                .map(|(a, b)| self.binding_parameter_type(a, b))
                .filter(|ty| ty != "void" && ty != "...")
                .collect();
            let parameters = self.parameters(open + 1, close);
            self.pos = close.saturating_add(1).min(self.limit);
            parameters
        } else {
            Vec::new()
        };
        let mut declared_return = None;
        let mut callable_return = None;
        while self.pos < self.limit && !self.at("{") {
            if let Some(after) = self.skip_attribute(self.pos, self.limit) {
                self.pos = after;
            } else if self.eat("->") {
                let return_start = self.pos;
                let specifier_end = self.specifier_end(return_start, self.limit);
                self.pos = specifier_end;
                while matches!(self.peek(), "*" | "&" | "&&") || qualifier(self.peek()) {
                    self.pos += 1;
                }
                declared_return = Some(self.clean_type(return_start, specifier_end));
                callable_return = Some(self.binding_type(&self.clean_type(return_start, self.pos)));
            } else if self.at("(") {
                self.pos = self
                    .matching(self.pos, self.limit)
                    .map_or(self.limit, |close| close + 1);
            } else {
                self.pos += 1;
            }
        }
        if !self.at("{") {
            self.diagnose(start, self.pos, "lambda requires a compound body");
            return Expr {
                kind: ExprKind::Unknown(self.raw(start, self.pos)),
                span: self.span(start, self.pos),
            };
        }
        let variable_scope = self.variables.checkpoint();
        for parameter in &parameters {
            self.variables.insert(&parameter.name);
        }
        let parent = self.current_method.clone();
        let old_method = std::mem::replace(&mut self.current_method, full_name.clone());
        let body = self.statement();
        self.current_method = old_method;
        self.variables.restore(variable_scope);
        let return_type = declared_return.unwrap_or_else(|| "ANY".into());
        let signature = format!(
            "{}({})",
            return_type,
            parameters
                .iter()
                .map(|parameter| parameter.type_name.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
        let mut types = self.variable_types.as_ref().clone();
        for (name, ty) in &self.function_fields {
            types.entry(name.clone()).or_insert_with(|| ty.clone());
        }
        for parameter in &parameters {
            types.insert(parameter.name.clone(), parameter.type_name.clone());
        }
        let mut returns = Vec::new();
        infer_return_types(
            &body,
            &mut types,
            &mut self.variable_closures.as_ref().clone(),
            &self.function_returns,
            &mut returns,
        );
        let call_return = callable_return.unwrap_or_else(|| {
            returns
                .into_iter()
                .reduce(common_type)
                .unwrap_or_else(|| "void".into())
        });
        let closure = Closure {
            full_name: full_name.clone(),
            return_type: self.binding_type(&call_return),
            parameter_types,
        };
        self.function_declarations.push(Function {
            name,
            full_name,
            binding_return_type: self.binding_type(&return_type),
            return_type,
            signature,
            extern_c: false,
            lambda_parent: Some(parent),
            class_specialization: self.class_specialization,
            implicit_this: None,
            implicit_fields: self.function_fields.clone(),
            member_cv_qualified: self.function_member_cv,
            lambda: true,
            is_static: false,
            is_virtual: false,
            defaulted: false,
            inherited_bindings,
            inherited_closures,
            parameters,
            constructor_initializers: Vec::new(),
            body,
            span: self.span(start, self.pos),
        });
        Expr {
            kind: ExprKind::Lambda(closure),
            span: self.span(start, self.pos),
        }
    }
}
