-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordOneTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type [}]}}
