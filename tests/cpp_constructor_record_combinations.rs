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
