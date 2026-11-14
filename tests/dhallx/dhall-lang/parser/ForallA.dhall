-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : T\) -> x}}
