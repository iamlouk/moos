-- RUN: %dhall --check %lang/tests/type-inference/success/simple/access/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(Foo : Text\) -> <Bar : Natural \| Foo : Text>}}
