//! The C/C++ syntax used by the CDT-to-CPG conversion, without a parser runtime.
//! Unsupported executable syntax is reported, rather than silently dropping its CFG.
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::graph::Options;
use crate::lexer::{
    RetainedMacroInvocation, Token, TokenKind, lex_preprocessed,
    lex_preprocessed_with_macros_for_language,
};
use crate::syntax::*;

mod cdt_recovery;
mod cpp;
mod declarations;
mod expressions;
mod helpers;
mod macros;
mod statements;
mod tokens;
mod types;
use helpers::*;

#[cfg(test)]
pub fn parse(source: &str, cpp: bool) -> TranslationUnit {
    parse_preprocessed(source, cpp, false)
}

#[cfg(test)]
pub fn parse_preprocessed(source: &str, cpp: bool, preprocessed: bool) -> TranslationUnit {
    parse_with(source, cpp, preprocessed, &Options::default())
}

pub fn parse_with(
    source: &str,
    cpp: bool,
    preprocessed: bool,
    options: &Options,
) -> TranslationUnit {
    let (unit, later) = parse_unit(source, cpp, preprocessed, options, HashSet::new());
    if later.is_empty() {
        return unit;
    }
    // C binds a function before its declaration as well (`CScope`). A
    // `T *x;` that names a later one is parsed again with those bindings.
    parse_unit(source, cpp, preprocessed, options, later).0
}

/// Index only balanced groups. A mismatched closer invalidates all open
/// groups, but balanced groups before or after it keep their own matches.
fn delimiter_ends(source: &str, tokens: &[Token]) -> Vec<usize> {
    let mut ends = vec![usize::MAX; tokens.len()];
    let mut openings = Vec::new();
    let source = source.as_bytes();
    for (i, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Punctuation {
            continue;
        }
        let text = &source[token.span.start..token.span.end];
        let closing = match text {
            b"(" => {
                openings.push((i, b')'));
                continue;
            }
            b"[" | b"<:" => {
                openings.push((i, b']'));
                continue;
            }
            b"{" | b"<%" => {
                openings.push((i, b'}'));
                continue;
            }
            b")" => b')',
            b"]" | b":>" => b']',
            b"}" | b"%>" => b'}',
            _ => continue,
        };
        if let Some((open, expected)) = openings.pop()
            && expected == closing
        {
            ends[open] = i;
        } else {
            openings.clear();
        }
    }
    ends
}

/// Decompiled C++ calls `operator new[](n)` in C output, where `operator` is
/// no keyword and CDT fails. By default such a name followed by `(` becomes
/// one identifier, so the call is an ordinary named call.
fn fuse_c_operator_function_names(source: &str, tokens: Vec<Token>) -> Vec<Token> {
    let text = |token: Option<&Token>| token.map_or("", |t| &source[t.span.start..t.span.end]);
    let mut fused = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let mut last = i + 1;
        if text(tokens.get(i)) == "operator"
            && matches!(text(tokens.get(last)), "new" | "delete")
            && !tokens[i..=last]
                .iter()
                .any(|t| t.macro_expansion || t.macro_recovery)
        {
            if text(tokens.get(last + 1)) == "[" && text(tokens.get(last + 2)) == "]" {
                last += 2;
            }
            if text(tokens.get(last + 1)) == "(" {
                let mut token = tokens[i].clone();
                token.kind = TokenKind::Identifier;
                token.span.end = tokens[last].span.end;
                token.span.end_line = tokens[last].span.end_line;
                fused.push(token);
                i = last + 1;
                continue;
            }
        }
        fused.push(tokens[i].clone());
        i += 1;
    }
    fused
}

fn parse_unit(
    source: &str,
    cpp: bool,
    preprocessed: bool,
    options: &Options,
    later_functions: HashSet<String>,
) -> (TranslationUnit, HashSet<String>) {
    let (mut tokens, diagnostics, retained_macro_invocations) =
        lex_preprocessed_with_macros_for_language(source, preprocessed, cpp);
    if !cpp && !options.joern_cdt_failures && retained_macro_invocations.is_empty() {
        tokens = fuse_c_operator_function_names(source, tokens);
    }
    let limit = tokens.len();
    let mut parser = Parser {
        source,
        delimiter_ends: delimiter_ends(source, &tokens),
        tokens,
        pos: 0,
        limit,
        cpp,
        cdt_failures: options.joern_cdt_failures,
        joern_cpp_control_flow: options.joern_cpp_control_flow,
        consteval_alias_undo: Vec::new(),
        diagnostics,
        types: options.cpp_type_names.iter().cloned().collect(),
        explicit_types: options.cpp_type_names.iter().cloned().collect(),
        supplied_type_names: options.cpp_type_names.iter().cloned().collect(),
        type_aliases: HashMap::new(),
        class_alias_undo: Vec::new(),
        extern_c: false,
        extern_c_names: HashSet::new(),
        class_scopes: HashSet::new(),
        primary_class_templates: HashMap::new(),
        declared_classes: HashSet::new(),
        template_classes: HashSet::new(),
        specialized_class: None,
        distinct_dependent_types: Cell::new(false),
        class_fields: HashMap::new(),
        scalar_constructor_classes: HashMap::new(),
        constructor_initializers: options.cpp_constructor_initializers,
        function_fields: Vec::new(),
        function_member_cv: false,
        variables: VariableNames::default(),
        variable_types: Rc::new(HashMap::new()),
        variable_closures: Rc::new(HashMap::new()),
        function_returns: HashMap::new(),
        object_bindings: HashSet::new(),
        global_pointers: HashSet::new(),
        external_functions: HashSet::new(),
        later_functions,
        record_depth: 0,
        function_full_name: String::new(),
        imports: HashMap::new(),
        using_namespaces: Vec::new(),
        lexical_scope: String::new(),
        asm_problem_recovery: false,
        compound_item: false,
        in_function_body: false,
        function_declarations: Vec::new(),
        global_expressions: Vec::new(),
        macro_expansion: false,
        current_method: String::new(),
        lambda_counter: 0,
        defined_cpp_methods: HashSet::new(),
        class_specialization: None,
        lambda_ast_parent: String::new(),
        retained_macro_invocations,
        retained_macro_call_ends: HashSet::new(),
    };
    let mut functions = Vec::new();
    parser.translation_scope("", &mut functions, false);
    functions.append(&mut parser.function_declarations);
    let later = parser.later_function_names(&functions);
    let declaration_count = functions
        .iter()
        .filter(|function| function.is_declaration())
        .map(|function| function.full_name.as_str())
        .collect::<HashSet<_>>()
        .len();
    // Joern collects declarations separately, and emits only those without a
    // matching definition after visiting every translation-unit declaration.
    let definitions: HashSet<_> = functions
        .iter()
        .filter(|f| !f.is_declaration())
        .map(|f| f.full_name.clone())
        .collect();
    // registerMethodDeclaration keeps the first declaration it visits, which
    // may be a block-scope one inside an earlier function body.
    let mut first_declaration: HashMap<String, usize> = HashMap::new();
    for function in &functions {
        if function.is_declaration() {
            first_declaration
                .entry(function.full_name.clone())
                .and_modify(|start| *start = (*start).min(function.span.start))
                .or_insert(function.span.start);
        }
    }
    let mut declarations = HashSet::new();
    functions.retain(|f| {
        !f.is_declaration()
            || !definitions.contains(&f.full_name)
                && first_declaration[&f.full_name] == f.span.start
                && declarations.insert(f.full_name.clone())
    });
    let declaration_names: Vec<_> = functions
        .iter()
        .filter(|function| function.is_declaration())
        .map(|function| function.full_name.clone())
        .collect();
    let ranks = joern_declaration_order(&declaration_names, declaration_count);
    functions.sort_by_key(|f| {
        if f.is_declaration() {
            (true, ranks[&f.full_name])
        } else {
            (false, 0)
        }
    });
    let retained_macro_calls = parser
        .retained_macro_invocations
        .into_iter()
        .filter(|event| parser.retained_macro_call_ends.contains(&event.callee_end))
        .map(|event| event.descriptor)
        .collect();
    let unit = TranslationUnit {
        known_type_names: parser
            .explicit_types
            .union(&parser.class_scopes)
            .cloned()
            .collect(),
        functions,
        global_expressions: parser.global_expressions,
        retained_macro_calls,
        diagnostics: parser.diagnostics,
    };
    (unit, later)
}

fn joern_declaration_order(names: &[String], registered_count: usize) -> HashMap<String, usize> {
    // AstCreationPass copies its ConcurrentHashMap into Scala's immutable Map,
    // then removes definitions. Small Maps retain Java's bucket order; larger
    // Maps iterate the hash trie, visiting inline data before child nodes.
    fn java_hash(name: &str) -> u32 {
        name.encode_utf16().fold(0u32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(unit as u32)
        })
    }
    fn improved_hash(name: &str) -> u32 {
        let hash = java_hash(name);
        let hash = hash.wrapping_add(!(hash << 9));
        let hash = hash ^ (hash >> 14);
        let hash = hash.wrapping_add(hash << 4);
        hash ^ (hash >> 10)
    }
    fn trie_order<'a>(names: Vec<&'a String>, shift: u32, output: &mut Vec<&'a String>) {
        if shift >= 32 {
            output.extend(names);
            return;
        }
        let mut slots: [Vec<&String>; 32] = std::array::from_fn(|_| Vec::new());
        for name in names {
            slots[((improved_hash(name) >> shift) & 31) as usize].push(name);
        }
        output.extend(
            slots
                .iter()
                .filter(|slot| slot.len() == 1)
                .map(|slot| slot[0]),
        );
        for slot in slots.into_iter().filter(|slot| slot.len() > 1) {
            trie_order(slot, shift + 5, output);
        }
    }
    let mut order: Vec<_> = names.iter().collect();
    if registered_count <= 4 {
        order.sort_by_key(|name| {
            let hash = java_hash(name);
            (hash ^ (hash >> 16)) & 15
        });
    } else {
        let mut sorted = Vec::with_capacity(order.len());
        trie_order(order, 0, &mut sorted);
        order = sorted;
    }
    order
        .into_iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), index))
        .collect()
}

#[cfg(test)]
mod expression_port_tests;

struct AliasUndo {
    alias: Option<String>,
    was_type: bool,
    was_explicit: bool,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    delimiter_ends: Vec<usize>,
    pos: usize,
    limit: usize,
    cpp: bool,
    /// Whether code that CDT fails to parse is dropped as Joern drops it.
    cdt_failures: bool,
    joern_cpp_control_flow: bool,
    consteval_alias_undo: Vec<HashMap<String, AliasUndo>>,
    diagnostics: Vec<ParseDiagnostic>,
    types: HashSet<String>,
    explicit_types: HashSet<String>,
    supplied_type_names: HashSet<String>,
    type_aliases: HashMap<String, String>,
    class_alias_undo: Vec<HashMap<String, AliasUndo>>,
    extern_c: bool,
    extern_c_names: HashSet<String>,
    class_scopes: HashSet<String>,
    primary_class_templates: HashMap<String, usize>,
    /// Classes declared without a body so far. CDT's binding already has the
    /// qualified name that the later definition uses.
    declared_classes: HashSet<String>,
    /// Class templates. Inside them CDT types the injected class name as
    /// dependent, which Joern exports as `ANY`.
    template_classes: HashSet<String>,
    /// The class whose explicit specialization is being parsed, and the
    /// type CDT prints for its injected name, such as `Buffer<int>`.
    specialized_class: Option<(String, String)>,
    /// Keep dependent type spellings while comparing CDT bindings: Joern
    /// prints `ANY` for each of them, but CDT still tells them apart.
    distinct_dependent_types: Cell<bool>,
    class_fields: HashMap<String, Vec<(String, String)>>,
    scalar_constructor_classes: HashMap<String, HashMap<String, String>>,
    constructor_initializers: bool,
    function_fields: Vec<(String, String)>,
    function_member_cv: bool,
    variables: VariableNames,
    variable_types: Rc<HashMap<String, String>>,
    variable_closures: Rc<HashMap<String, Closure>>,
    function_returns: HashMap<String, String>,
    /// File-scope C names whose first declaration is an object.
    object_bindings: HashSet<String>,
    /// File-scope C objects whose first declarator is a pointer.
    global_pointers: HashSet<String>,
    /// Undeclared C names that CDT bound as external functions while it
    /// resolved a statement ambiguity; the binding lasts for the unit.
    external_functions: HashSet<String>,
    /// C functions that a `T *x;` statement names before their declaration.
    later_functions: HashSet<String>,
    /// Nesting of record bodies, whose members are not file-scope names.
    record_depth: usize,
    function_full_name: String,
    imports: HashMap<String, String>,
    using_namespaces: Vec<String>,
    lexical_scope: String,
    asm_problem_recovery: bool,
    /// The next statement is an item of a compound statement.
    compound_item: bool,
    in_function_body: bool,
    function_declarations: Vec<Function>,
    global_expressions: Vec<Expr>,
    macro_expansion: bool,
    current_method: String,
    lambda_counter: usize,
    defined_cpp_methods: HashSet<(Option<usize>, String)>,
    class_specialization: Option<usize>,
    lambda_ast_parent: String,
    retained_macro_invocations: Vec<RetainedMacroInvocation>,
    retained_macro_call_ends: HashSet<usize>,
}

/// The parser only adds visible names and rolls back additions on scope exit.
/// Sharing the set is reserved for a separate macro-expansion parser.
#[derive(Default)]
struct VariableNames {
    names: Rc<HashSet<Rc<str>>>,
    insertions: Vec<Rc<str>>,
}

impl VariableNames {
    fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    fn insert(&mut self, name: &str) {
        if !self.contains(name) {
            let name: Rc<str> = name.into();
            Rc::make_mut(&mut self.names).insert(Rc::clone(&name));
            self.insertions.push(name);
        }
    }

    fn checkpoint(&self) -> usize {
        self.insertions.len()
    }

    fn restore(&mut self, checkpoint: usize) {
        if checkpoint < self.insertions.len() {
            let names = Rc::make_mut(&mut self.names);
            for name in self.insertions.drain(checkpoint..) {
                names.remove(&name);
            }
        }
    }

    fn fork(&self) -> Self {
        Self {
            names: Rc::clone(&self.names),
            insertions: Vec::new(),
        }
    }
}

struct Header {
    name: String,
    name_start: usize,
    parameters_start: usize,
    parameters_end: usize,
    return_type: Option<String>,
    /// For one declarator of a declaration with several: the end of their
    /// shared specifiers, then the starts of the first declarator and this one.
    shared: Option<(usize, usize, usize)>,
    /// The parameter list after a group that nests this function declarator,
    /// as in `void (*hook(void))(int)`.
    outer_parameters: Option<(usize, usize)>,
}

struct CppExpressionName {
    end: usize,
    destructor: Option<usize>,
}

#[cfg(test)]
mod declaration_tests;

#[cfg(test)]
mod tests;
