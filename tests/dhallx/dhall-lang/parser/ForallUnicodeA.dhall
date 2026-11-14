-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : T\) -> y}}
