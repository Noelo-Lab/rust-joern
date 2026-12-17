use rust_joern::{analyze, graph::Options};

#[test]
fn conversion_operators_are_not_fields() {
    for source in [
        "struct Foo { int v; }; void g(Foo *); struct S { void f() { Foo *p; g(p); } operator Foo *() const; int x; };",
        "struct Foo { int v; }; void g(Foo *); struct S { operator Foo *() const; void f() { Foo *p; g(p); } int x; };",
    ] {
        let options = Options {
            language: Some("c++".into()),
            preprocessed: true,
            strict: true,
            ..Options::default()
        };
        let analysis = analyze(source, "input.cpp", &options).unwrap();
        let f = analysis.functions.iter().find(|f| f.name == "f").unwrap();
        assert!(
            f.cpg
                .nodes
                .iter()
                .any(|n| n.kind == "LOCAL" && n.name.as_deref() == Some("p")),
            "{source}"
        );
    }
}

fn functions(source: &str) -> Vec<(String, String, Vec<String>)> {
    let options = Options {
        language: Some("c++".into()),
        preprocessed: true,
        strict: true,
        ..Options::default()
    };
    analyze(source, "input.cpp", &options)
        .unwrap_or_else(|error| panic!("{source}: {error}"))
        .functions
        .into_iter()
        .map(|f| {
            let calls = f
                .cpg
                .nodes
                .iter()
                .filter(|n| n.kind == "CALL")
                .filter_map(|n| n.name.clone())
                .filter(|n| !n.starts_with('<'))
                .collect();
            (f.name, f.fullname, calls)
        })
        .collect()
}

#[test]
fn defaulted_members_are_definitions_in_source_order() {
    // Joern 4.0.150 visits `= default` and `= delete` with the other
    // definitions. Only pure and plain declarations follow them.
    let source = "struct A { A(const A &) = delete; A() = default; int early() { return 1; }
         virtual ~A() = default; virtual int pure(int y) = 0; int decl(int); };
         struct D { D(const D &) = delete; D(); }; int tick(); D::D() { tick(); }
         struct H { H(); H(int); ~H(); }; H::H() = default; H::~H() = default; H::H(int v) { }";
    let names: Vec<_> = functions(source).into_iter().map(|f| f.1).collect();
    assert_eq!(
        names[..9],
        [
            "A.A:ANY(A &)",
            "A.A:ANY()",
            "A.early:int()",
            "A.~A:ANY()",
            "D.D:ANY(D &)",
            "D.D:ANY()",
            "H.H:ANY()",
            "H.~H:ANY()",
            "H.H:ANY(int)",
        ]
    );
    assert_eq!(names.len(), 12);
    let options = Options {
        language: Some("c++".into()),
        preprocessed: true,
        strict: true,
        ..Options::default()
    };
    let analysis = analyze(source, "input.cpp", &options).unwrap();
    let defaulted = &analysis.functions[6];
    assert_eq!(defaulted.start_line, 4);
    assert!(
        defaulted
            .cpg
            .nodes
            .iter()
            .any(|n| n.kind == "METHOD_PARAMETER_IN" && n.name.as_deref() == Some("this"))
    );
}

fn calls(source: &str, name: &str) -> Vec<String> {
    functions(source)
        .into_iter()
        .find(|(n, _, _)| n == name)
        .unwrap_or_else(|| panic!("{source}: no {name}"))
        .2
}

#[test]
fn braced_initializers_never_replace_the_constructor_body() {
    // Each result was checked against original Joern 4.0.150.
    let base =
        "void body(); int mk(); template <class T, bool B = true> struct B1 { B1(int = 0) {} };
         namespace n { struct B2 { B2(int = 0) {} }; }";
    for source in [
        "struct A { int x; A(); }; A::A() : x{} { body(); }",
        "struct A : B1<int> { int x; A(); }; A::A() : B1<int>{}, x{1} { body(); }",
        "struct A : B1<int, (3 > 2)> { A() : B1<int, (3 > 2)>{1} { body(); } };",
        "struct A : n::B2 { A() : ::n::B2{mk()} { body(); } };",
        "template <class... T> struct A : T... { A(int v) : T{v}... { body(); } };",
        "N::A::A() : x{} { body(); }",
        "template <class F> int call(F f) { return f(); }
         struct A { int x; int y; A(int v) : x(call([v] { return v; })), y{call([] { return 1; })} { body(); } };",
    ] {
        let source = format!("{base} {source}");
        assert_eq!(calls(&source, "A"), ["body"], "{source}");
    }
}

#[test]
fn an_unrecognized_braced_initializer_fails_closed() {
    let options = Options {
        language: Some("c++".into()),
        preprocessed: true,
        strict: true,
        ..Options::default()
    };
    let source = "void body(); struct A { int x; A(); }; A::A() : MACRO x{} { body(); }";
    let error = analyze(source, "input.cpp", &options).unwrap_err();
    assert!(
        error.to_string().contains("braced member initializer"),
        "{error}"
    );
}

#[test]
fn explicit_specializations_keep_their_injected_class_name() {
    let names: Vec<_> = functions(
        "template <class T> struct V { V(const V &o) { } V(int) { } };
         template <> struct V<int> { V(const V &o) { } V(V &&o) { } V *me() { return this; } };
         template <class T> struct V<T *> { V(const V &o) { } V(V &&o) { } };
         template <class T> struct W { W(const W &o) { } };",
    )
    .into_iter()
    .map(|(_, fullname, _)| fullname)
    .collect();
    assert_eq!(
        names,
        [
            "V.V:ANY(ANY)",
            "V.V:ANY(int)",
            "V.V:ANY(V<int> &)",
            "V.V:ANY(V<int> &&)",
            "V.me:V<int>*()",
            "V.V:ANY(ANY)",
            "V.V:ANY(ANY)",
            "W.W:ANY(ANY)",
        ]
    );
}

#[test]
fn qualified_class_specializations_are_records() {
    let source =
        "namespace std { template <class T> struct hash; } struct K { int v; }; int tick();
         template <> struct std::hash<K> { int go(const K &k) const { return tick(); } };";
    assert!(functions(source).iter().any(|(_, fullname, calls)| {
        fullname == "std.hash.go:int(K &)" && calls == &["tick".to_string()]
    }));
}

#[test]
fn an_alias_may_name_an_outer_type_of_the_same_name() {
    // The inner `A` is `V<int>`. Expanding it must not recurse forever.
    let names = functions(
        "template <class T> struct V { T t; }; typedef int A;
         namespace n { typedef V<A> A; int f(A a) { return 1; } }",
    );
    assert_eq!(names.len(), 1);
    // Joern prints `n.f:int(V<int>)`; the outer alias is not resolved.
    assert_eq!(names[0].1, "n.f:int(V<A>)");
}

#[test]
fn declarations_and_definitions_share_one_binding() {
    // Each spelling is the one original Joern 4.0.150 exports.
    for (source, expected) in [
        (
            "namespace p { class It; template <class T> class R { };
             class N { R<It> kids() const; void take(It *i); };
             class It { int z; }; R<It> N::kids() const { return R<It>(); } void N::take(It *i) { } }",
            vec!["p.N.kids:p.R<p.It>()", "p.N.take:void(p.It*)"],
        ),
        (
            "struct S { struct I { int z; }; struct J; void f(I *i); I *g(I i); void k(J *j); };
             void S::f(I *i) { } S::I *S::g(I i) { return 0; } void S::k(J *j) { }",
            vec!["S.f:void(S.I*)", "S.g:S.I*(S.I)", "S.k:void(S.J*)"],
        ),
        (
            "struct Z; namespace p { void f(Z *z); struct Z; void f(Z *z) { } }",
            vec!["p.f:void(p.Z*)", "p.f:void(Z*)"],
        ),
        (
            "struct S { struct I { int z; }; auto i() const -> int; auto k() -> I *; };
             auto S::i() const -> int { return 1; } auto S::k() -> I * { return 0; }",
            vec!["S.i:int()", "S.k:S.I*()"],
        ),
    ] {
        let names: Vec<_> = functions(source).into_iter().map(|f| f.1).collect();
        assert_eq!(names, expected, "{source}");
    }
}
