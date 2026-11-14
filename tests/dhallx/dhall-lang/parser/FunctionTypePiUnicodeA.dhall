-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionTypePiUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : T\) -> U}}
