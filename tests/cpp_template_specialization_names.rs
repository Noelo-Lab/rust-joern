use rust_joern::{analyze, graph::Options};

fn parse(source: &str) -> rust_joern::graph::Analysis {
    analyze(
        source,
        "names.cpp",
        &Options {
            preprocessed: true,
            strict: true,
            ..Options::default()
        },
    )
    .unwrap()
}

#[test]
fn comparison_in_a_template_head_stays_accepted() {
    // CDT has no method for `bare` either; the following definition survives.
    let analysis = parse(
        "template<bool B, class T> struct pick { typedef T type; };
template<int N, typename pick<N < 3, int>::type *> int bare(int n) { return n; }
int after(int n) { return n; }",
    );
    assert!(analysis.functions.iter().any(|f| f.name == "after"));
}

#[test]
fn return_type_follows_every_template_head() {
    let analysis = parse(
        "struct Foo { int v; };
template<class T> struct Box { template<class U> Foo make(int); };
template<class T> template<class U> Foo Box<T>::make(int n) { if (n) return Foo(); return Foo(); }",
    );
    let make = analysis
        .functions
        .iter()
        .find(|f| f.name == "make" && f.start_line == 3)
        .unwrap();
    assert_eq!(make.return_type, "Foo");
}

#[test]
fn data_member_hides_a_function_template() {
    // A METHOD_REF here would add a second entry node to the CFG.
    let analysis = parse(
        "int tick(int);
namespace d { template<bool B = false> constexpr auto count() -> int { return B ? 1 : 0; }
template<bool A, bool... T> constexpr auto count() -> int { return A; }
struct Writer { int count; int put(int n) { if (n) tick(n); return count += n; } }; }",
    );
    let put = analysis.functions.iter().find(|f| f.name == "put").unwrap();
    assert!(put.cpg.nodes.iter().all(|n| n.kind != "METHOD_REF"));
    assert_eq!(put.cfg.nodes.iter().filter(|n| n.is_entrypoint).count(), 1);
}

#[test]
fn unresolved_types_keep_a_specialization_apart_from_its_primary() {
    // Full names from original Joern 4.0.150. One shared name would let the
    // specialization replace the primary template's larger body.
    let analysis = parse(
        "int tick(int);
struct C { template<class T> T to(uint64_t) const; };
template<class T> int f(uint64_t x) { if (x) return 1; return 0; }
template<> int f<int>(uint64_t x) { return 4; }
template<class T> int g(int x) { if (x) return 1; return 0; }
template<> int g<std::string>(int x) { return 4; }
template<class T> int h(int x) { if (x) return 1; return 0; }
template<> int h<C>(int x) { return 4; }
template<> double C::to<double>(uint64_t n) const { return tick(n); }",
    );
    let names: Vec<_> = analysis
        .functions
        .iter()
        .filter(|f| f.start_line > 2)
        .map(|f| (f.start_line, f.fullname.as_str()))
        .collect();
    for expected in [
        (3, "f:int(ANY)"),
        (4, "f<int>:<unresolvedSignature>"),
        (5, "g:int(int)"),
        (6, "g<std.string>:<unresolvedSignature>"),
        (7, "h:int(int)"),
        (8, "h:int(int)"),
        (9, "C.to<double>:<unresolvedSignature>"),
    ] {
        assert!(names.contains(&expected), "{expected:?} in {names:?}");
    }
}

#[test]
fn forward_declaration_gives_one_scoped_parameter_type() {
    // Joern pairs the member declaration with its definition because both
    // signatures name demo.Widget.
    let analysis = parse(
        "int tick(int);
namespace demo { class Widget;
class Rule { public: int apply(Widget *w); };
class Widget { int x; };
int Rule::apply(Widget *w) { if (w) tick(1); return 1; } }",
    );
    let applies: Vec<_> = analysis
        .functions
        .iter()
        .filter(|f| f.name == "apply")
        .map(|f| (f.start_line, f.fullname.as_str()))
        .collect();
    assert_eq!(applies, [(5, "demo.Rule.apply:int(demo.Widget*)")]);
}

#[test]
fn out_of_line_parameters_resolve_in_the_owner() {
    // One method each, as in Joern: the declaration and definition agree.
    let analysis = parse(
        "class Outer { public: struct In { int v; }; int f(In *i, int n); In *g(In *i); };
namespace ns { struct Q { int q; }; int h(Q *q); }
int Outer::f(In *i, int n) { if (i) return n; return 2; }
Outer::In *Outer::g(In *i) { if (i) return i; return 0; }
int ns::h(Q *q) { if (q) return 1; return 2; }",
    );
    let mut names: Vec<_> = analysis
        .functions
        .iter()
        .map(|f| (f.start_line, f.fullname.as_str()))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            (3, "Outer.f:int(Outer.In*,int)"),
            (4, "Outer.g:Outer.In*(Outer.In*)"),
            (5, "ns.h:int(ns.Q*)"),
        ]
    );
}
