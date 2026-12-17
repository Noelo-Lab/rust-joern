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
